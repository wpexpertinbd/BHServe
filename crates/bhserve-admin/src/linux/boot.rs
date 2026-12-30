//! Start with the computer: a unit of the system that starts everything as the user.

use crate::system::{is_program, ok, quiet, read, remove, title, warn, write, Who};
use super::{no, ports, Done};
use std::path::{Path, PathBuf};

const ENGINE: &str = "/usr/lib/bhserve/engine/bhserve";
const UNIT: &str = "/etc/systemd/system/bhserve.service";
const ADMIN: &str = "/usr/lib/bhserve/bhserve-admin";

/// The folder a unit of an older version was made for, when it is not the usual one. Only root writes that file.
pub fn home() -> Option<PathBuf> {
    let text = read(UNIT).filter(|t| t.contains(ENGINE) || t.contains(ADMIN))?;
    let home = text.lines().find_map(|l| l.strip_prefix("Environment=BHSERVE_HOME="))?;
    let plain = home.starts_with('/') && !home.chars().any(|c| c.is_control() || c.is_whitespace() || "\"'\\%$".contains(c));
    plain.then(|| home.into())
}

fn unit(who: &Who, alone: bool, home: Option<&Path>) -> String {
    let home = home.filter(|h| *h != who.bhserve()).map(|h| format!("Environment=BHSERVE_HOME={}\n", h.display())).unwrap_or_default();
    // Without the ports or the rule for the databases somebody has to be there who may: `as-user`, only while it starts.
    let (user, program) = if who.is_root() {
        (String::new(), format!("/bin/bash {ENGINE}"))
    } else if alone {
        (format!("User={}\n", who.name), format!("/bin/bash {ENGINE}"))
    } else {
        (String::new(), format!("{ADMIN} as-user"))
    };
    format!(
        "[Unit]\nDescription=BHServe — start local web services at boot\nAfter=network.target\nWants=network.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\n{user}Environment=BHSERVE_GUI=1\nEnvironment=BHSERVE_OWNER_UID={}\n{home}ExecStart={program} start all\nExecStop={program} stop all\n\n[Install]\nWantedBy=multi-user.target\n",
        who.uid
    )
}

pub fn on(who: &Who) -> Done {
    title("Start with the computer");
    if !is_program(Path::new(ENGINE)) {
        return no(format!("{ENGINE} is not there — install BHServe's package again"));
    }
    write_unit(who)?;
    if !quiet("systemctl", &["enable", "bhserve.service"]) {
        return no("systemd did not switch it on — see: systemctl status bhserve");
    }
    ok("BHServe starts with the computer");
    Ok(())
}
fn write_unit(who: &Who) -> Done {
    let new = unit(who, ports::are_on(who), home().as_deref());
    if read(UNIT).as_deref() != Some(new.as_str()) {
        write(UNIT, new.as_bytes(), 0o644)?;
        if !quiet("systemctl", &["daemon-reload"]) {
            warn("systemd did not read its files again: this counts after a restart of the computer");
        }
    }
    Ok(())
}
/// Who does what at the start can have changed. Only when it is there, and this user's.
pub fn renew(who: &Who) -> Done {
    let mine = read(UNIT).is_some_and(|t| t.lines().any(|l| l == format!("Environment=BHSERVE_OWNER_UID={}", who.uid)));
    if mine { write_unit(who) } else { Ok(()) }
}

pub fn off() -> Done {
    // Not `--now`: that would stop everything that runs.
    quiet("systemctl", &["disable", "bhserve.service"]);
    remove(UNIT)?;
    quiet("systemctl", &["daemon-reload"]);
    ok("BHServe no longer starts with the computer");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_starts_as_root() {
        let u = Who { uid: 1000, gid: 1000, name: "u".into(), group: "u".into(), home: "/home/u".into() };
        let normal = unit(&u, true, None);
        assert!(normal.contains("\nUser=u\n") && normal.contains("\nExecStart=/bin/bash /usr/lib/bhserve/engine/bhserve start all\n") && !normal.contains("BHSERVE_HOME"));
        let refused = unit(&u, false, Some(Path::new("/home/u/.bhserve")));
        assert!(refused.contains("\nExecStart=/usr/lib/bhserve/bhserve-admin as-user start all\n") && !refused.contains("/bin/bash") && !refused.contains("BHSERVE_HOME"));
        assert!(unit(&u, true, Some(Path::new("/srv/bh"))).contains("\nEnvironment=BHSERVE_HOME=/srv/bh\n"));
    }
}
