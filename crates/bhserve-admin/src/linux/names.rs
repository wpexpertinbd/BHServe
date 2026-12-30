//! Which names lead to this computer: a block of our own in /etc/hosts, or, for all names with one ending, dnsmasq.

use crate::system::{installed, ok, quiet, read, remove, replace, title, warn, write};
use super::{no, Done};
use std::io::{ErrorKind, Write};
use std::path::Path;

const HOSTS: &str = "/etc/hosts";
const BEGIN: &str = "# BHSERVE-START (managed — do not edit; rewritten on site changes)";
const END: &str = "# BHSERVE-END";

/// Our block says exactly these names. Everything else in the file stays.
pub fn set(names: &[String]) -> Done {
    let Some(old) = read(HOSTS) else { return no("/etc/hosts can't be read — it was left as it is") };
    let new = match with(&old, names) {
        Ok(new) if new == old => return Ok(()),
        Ok(new) => new,
        Err(why) => return no(why),
    };
    // It can be a link, and in a container it is a mount, which can't be replaced, only written to.
    let path = std::fs::canonicalize(HOSTS).unwrap_or_else(|_| HOSTS.into());
    let done = replace(&path, new.as_bytes(), 0o644).or_else(|e| match e.kind() {
        ErrorKind::ResourceBusy | ErrorKind::CrossesDevices | ErrorKind::ReadOnlyFilesystem => write_into(&path, new.as_bytes()),
        _ => Err(e),
    });
    match done {
        Ok(()) => {
            ok(format!("{} {} to this computer (/etc/hosts)", names.len(), if names.len() == 1 { "name leads" } else { "names lead" }));
            Ok(())
        }
        Err(e) => no(format!("/etc/hosts can't be written: {e}")),
    }
}
fn write_into(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(path)?;
    f.write_all(text)?;
    f.sync_all()
}

fn with(old: &str, names: &[String]) -> Result<String, String> {
    let (mut kept, mut inside): (Vec<&str>, bool) = (Vec::new(), false);
    for line in old.lines() {
        match line {
            BEGIN => inside = true,
            END => inside = false,
            _ if !inside => kept.push(line),
            _ => {}
        }
    }
    // Our block has no end: what follows it could be anybody's.
    if inside {
        return Err("BHServe's part of /etc/hosts has no end — it was left as it is".into());
    }
    let itself = |l: &&str| matches!(l.split_whitespace().next(), Some("127.0.0.1" | "::1"));
    if !kept.iter().any(itself) {
        return Err("/etc/hosts has no line for this computer itself — it was left as it is".into());
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    let mut new = kept.join("\n") + "\n";
    let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
    names.sort_unstable();
    names.dedup();
    if !names.is_empty() {
        new += &format!("{BEGIN}\n");
        for n in names {
            new += &format!("127.0.0.1 {n}\n");
        }
        new += &format!("{END}\n");
    }
    Ok(new)
}

const DNSMASQ: &str = "/etc/dnsmasq.d/bhserve.conf";
const RESOLVED: &str = "/etc/systemd/resolved.conf.d/bhserve.conf";

/// dnsmasq answers for `*.tld` on an address of its own (systemd-resolved has 127.0.0.53), and only that is asked there.
pub fn wildcard(tld: &str) -> Done {
    title(format!("DNS: every *.{tld} leads to this computer"));
    if !installed("dnsmasq") {
        return no("dnsmasq is not installed");
    }
    write(DNSMASQ, format!("no-resolv\nlisten-address=127.0.0.54\nbind-interfaces\naddress=/{tld}/127.0.0.1\n").as_bytes(), 0o644)?;
    if !quiet("systemctl", &["restart", "dnsmasq"]) {
        remove(DNSMASQ)?;
        return no("dnsmasq did not start — see: journalctl -u dnsmasq");
    }
    write(RESOLVED, format!("[Resolve]\nDNS=127.0.0.54\nDomains=~{tld}\n").as_bytes(), 0o644)?;
    if !quiet("systemctl", &["restart", "systemd-resolved"]) {
        warn("systemd-resolved did not restart: the names work after a restart of the computer");
    }
    ok(format!("*.{tld} → 127.0.0.1"));
    Ok(())
}

pub fn no_wildcard() -> Done {
    let there = Path::new(DNSMASQ).exists() || Path::new(RESOLVED).exists();
    remove(RESOLVED)?;
    remove(DNSMASQ)?;
    if there {
        quiet("systemctl", &["restart", "systemd-resolved"]);
        quiet("systemctl", &["stop", "dnsmasq"]);
        ok("DNS for all names of one ending is off");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_block_changes() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let plain = "127.0.0.1 localhost\n1.2.3.4 nas # mine\n";
        let block = format!("{BEGIN}\n127.0.0.1 a.test\n127.0.0.1 b.test\n{END}\n");
        let one = with(plain, &names(&["b.test", "a.test", "a.test"])).unwrap();
        assert_eq!(one, format!("{plain}{block}"));
        assert_eq!(with(&one, &names(&["a.test", "b.test"])).unwrap(), one, "the same names: the same file");
        assert_eq!(with(&one, &[]).unwrap(), plain, "no site: no block");
        // Lines somebody wrote after our block stay.
        assert_eq!(with(&format!("{block}::1 localhost\n\n\n"), &names(&["c.test"])).unwrap(), format!("::1 localhost\n{BEGIN}\n127.0.0.1 c.test\n{END}\n"));
        for bad in ["", "1.2.3.4 nas\n", &format!("127.0.0.1 localhost\n{BEGIN}\n127.0.0.1 a.test\n5.6.7.8 printer\n")] {
            assert!(with(bad, &names(&["a.test"])).is_err(), "{bad:?}");
        }
    }
}
