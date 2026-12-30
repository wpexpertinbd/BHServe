//! BHServe's own update. The package comes through the input; what is checked is the copy nobody else can change.

use super::download::sha256;
use crate::system::{asked, ok, program, quiet, title, Private};
use super::{no, Done};
use bhserve_admin::{signature::signature_ok, tasks::deb_version};
use std::fs::File;
use std::io::{copy, stdin, Read};

const MOST: u64 = 500_000_000;

pub fn run(name: &str, signature: &str) -> Done {
    title("Updating BHServe");
    let Some((version, cpu)) = deb_version(name) else { return no("not a package of BHServe") };
    if asked("dpkg", &["--print-architecture"]).0.trim() != cpu {
        return no(format!("{name} is for another processor"));
    }
    let now = || asked("dpkg-query", &["-W", "-f=${Status}|${Version}", "bhserve"]).0;
    let before = now();
    if let Some(old) = before.split_once('|').map(|(_, v)| v.trim()).filter(|v| !v.is_empty()) {
        if quiet("dpkg", &["--compare-versions", version, "lt", old]) {
            return no(format!("{version} is older than what is installed ({old})"));
        }
    }
    let d = Private::new()?;
    let file = d.path(name);
    let got = File::create_new(&file).and_then(|mut f| copy(&mut stdin().lock().take(MOST + 1), &mut f).and_then(|n| f.sync_all().map(|()| n)));
    match got {
        Ok(1..=MOST) => {}
        Ok(_) => return no("the package did not arrive"),
        Err(e) => return no(format!("the package did not arrive: {e}")),
    }
    if !sha256(&file).is_ok_and(|sum| signature_ok(name, &sum, signature)) {
        return no("this package is not signed by BiswasHost — nothing was installed");
    }
    // dpkg leaves a package whose dependencies are missing unfinished; apt gets them and finishes it.
    let (said, _) = crate::system::said(program("dpkg").args(["-i", &file]));
    let (more, _) = asked("apt-get", &["-f", "install", "-y"]);
    if now() == format!("install ok installed|{version}") {
        ok(format!("BHServe {version} is installed"));
        return Ok(());
    }
    print!("{said}{more}");
    no(format!("the update was not installed (dpkg says: {})", now().trim()))
}
