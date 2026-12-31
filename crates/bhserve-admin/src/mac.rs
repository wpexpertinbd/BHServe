//! The tasks on macOS: ports 80 and 443, and the names of the sites.
//!
//! macOS lets only root listen on 127.0.0.1:80. nginx is the user's program with the user's settings, so it must not be
//! root. Instead macOS' own firewall (pf) hands these ports, on this computer only, to 20000 + the port, where nginx
//! listens as the user. The rules sit in Apple's own "com.apple/*" anchor, so /etc/pf.conf is not touched. A small daemon
//! loads them at every start, and again within a minute if another program (a VPN) threw them out: only Apple's pfctl and
//! grep, on a file only root can write.

use crate::system::{asked, become_user, no, ok, program, quiet, read, remove, title, write, Done, Who};
use bhserve_admin::ports::{dns_file, rules, ANCHOR, DAEMON, PASSED, RULES};
use bhserve_admin::tasks::Task;
use std::ffi::CString;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

pub fn one(who: &Who, task: &Task) -> Done {
    match task {
        Task::PortsOn(Some((http, https))) => ports_on(who, *http, *https),
        Task::PortsOff => {
            ports_away()?;
            root_nginx_away(who)?;
            old_rule_away()?;
            ok("ports 80 and 443 are no longer passed on to nginx");
            Ok(())
        }
        Task::DnsOn(tld) => dns_on(who, tld),
        Task::DnsOff => dns_off(),
        _ => no("not a task of this system"),
    }
}

const LABEL: &str = "com.biswashost.bhserve.ports";
const OLD_RULE: &str = "/etc/sudoers.d/bhserve";

/// Loads them every time: that also repairs a partial loss, and open connections stay. (No `&` or `<` in it: it also goes
/// into the daemon's XML.)
fn load() -> String {
    format!("/sbin/pfctl -q -a {ANCHOR} -f {RULES} 2>/dev/null; /sbin/pfctl -s info 2>/dev/null | /usr/bin/grep -q 'Status: Enabled' || /sbin/pfctl -q -E")
}
fn daemon() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key>\n  <array><string>/bin/sh</string><string>-c</string><string>{}</string></array>\n  <key>RunAtLoad</key><true/>\n  <key>StartInterval</key><integer>60</integer>\n</dict>\n</plist>\n",
        load()
    )
}
/// pf itself stays on: something else may rely on it by now.
fn ports_away() -> Done {
    quiet("launchctl", &["bootout", &format!("system/{LABEL}")]);
    let files = [DAEMON, RULES].map(remove);
    for what in ["nat", "rules"] {
        quiet("pfctl", &["-q", "-a", ANCHOR, "-F", what]);
    }
    files.into_iter().collect::<Result<Vec<_>, _>>()?;
    if in_use() > 0 {
        return no("macOS still passes the ports on: its firewall did not take the change. A restart of the Mac ends it");
    }
    Ok(())
}
/// The ports that were passed on until now, again: a change that failed must not take away what worked.
fn as_before(old: Option<String>) {
    match old.filter(|t| lines(t) > 0) {
        Some(t) if write(RULES, t.as_bytes(), 0o644).is_ok() => {
            quiet("sh", &["-c", &load()]);
            quiet("launchctl", &["bootstrap", "system", DAEMON]);
        }
        _ => {
            let _ = ports_away();
        }
    }
}
fn lines(text: &str) -> usize {
    text.lines().filter(|l| l.starts_with("rdr ") || l.starts_with("block ")).count()
}
fn in_use() -> usize {
    lines(&["nat", "rules"].map(|w| asked("pfctl", &["-a", ANCHOR, "-s", w]).0).concat())
}
fn loaded(want: &str) -> bool {
    in_use() == lines(want)
}

fn ports_on(who: &Who, http: u16, https: u16) -> Done {
    let want = rules(http, https, who.uid);
    if lines(&want) == 0 {
        // Ports the user may open anyway.
        if Path::new(RULES).exists() {
            ports_away()?;
        }
    } else if !(read(RULES).as_deref() == Some(want.as_str()) && Path::new(DAEMON).is_file() && loaded(&want)) {
        title(format!("Letting nginx run as {} instead of root", who.name));
        let before = read(RULES);
        write(RULES, want.as_bytes(), 0o644)?;
        if let Err(e) = write(DAEMON, daemon().as_bytes(), 0o644) {
            as_before(before);
            return Err(e);
        }
        quiet("launchctl", &["bootout", &format!("system/{LABEL}")]);
        quiet("sh", &["-c", &load()]);
        quiet("launchctl", &["bootstrap", "system", DAEMON]);
        for port in [http, https].into_iter().filter(|p| *p < 1024) {
            if !arrives(who, port) {
                as_before(before);
                return no(format!("port {port} can't be passed on here: another program uses port {}, or a VPN or firewall app blocks it. Close that program and try again, or choose other ports in the settings (8080 and 8443, say)", PASSED + port));
            }
        }
        if !quiet("launchctl", &["print", &format!("system/{LABEL}")]) {
            as_before(before);
            return no("macOS did not take the port service");
        }
        ok(format!("ports are passed on to nginx, which runs as {}", who.name));
    }
    root_nginx_away(who)?;
    old_rule_away()
}

/// Does a connection to the public port really arrive at ours? The listener runs as the user: macOS keeps a port that root
/// has just used from other users for a while.
fn arrives(who: &Who, port: u16) -> bool {
    let behind = (PASSED + port).to_string();
    let listener = asked("lsof", &["-nP", &format!("-iTCP:{behind}"), "-sTCP:LISTEN", "-Fcu"]).0;
    match only_nginx(&listener, who.uid) {
        Some(true) => return connect(port).is_some(),
        Some(false) => return false,
        None => {}
    }
    let mut nc = program("nc");
    nc.args(["-l", "127.0.0.1", &behind]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    become_user(&mut nc, who, &[]);
    let Ok(mut child) = nc.spawn() else { return false };
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(b"bhserve-ok\n");
    }
    let (begin, mut got) = (Instant::now(), [0; 11]);
    let mut good = false;
    while !good && begin.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(100));
        good = connect(port).is_some_and(|mut s| s.read_exact(&mut got).is_ok()) && got == *b"bhserve-ok\n";
    }
    let _ = child.kill();
    let _ = child.wait();
    good
}
/// Who has the port, in lsof's words. None: nobody. The user's nginx may be there already, or an old one of root, which ends
/// after this; another account must not get the sites, and with another program of the user on it nginx could not start.
fn only_nginx(listener: &str, uid: u32) -> Option<bool> {
    let mut owners = listener.lines().filter_map(|l| l.strip_prefix('u')).peekable();
    owners.peek()?;
    Some(owners.all(|u| u == "0" || u == uid.to_string()) && listener.lines().filter_map(|l| l.strip_prefix('c')).all(|c| c == "nginx"))
}
fn connect(port: u16) -> Option<TcpStream> {
    let s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    Some(s)
}

/// Up to 2.0.2 nginx belonged to root. Only by a signal: root does not run it on settings of the user, nor trust a file of
/// the user that names a process.
fn root_nginx_away(who: &Who) -> Done {
    let settings = format!("{}/nginx/nginx.conf", who.bhserve().display());
    let running = || -> Vec<i32> {
        let all = asked("ps", &["-axo", "pid=,uid=,command="]).0;
        all.lines()
            .filter_map(|l| {
                let (pid, rest) = l.trim_start().split_once(' ')?;
                let (uid, line) = rest.trim_start().split_once(' ')?;
                (uid == "0" && line.trim_start().starts_with("nginx: master") && line.contains(&settings)).then(|| pid.parse().ok())?
            })
            .collect()
    };
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let begin = Instant::now();
        for pid in running() {
            // SAFETY: two numbers; the list was made a moment ago.
            unsafe { libc::kill(pid, signal) };
        }
        while begin.elapsed() < Duration::from_secs(5) {
            if running().is_empty() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    no("the old nginx of root does not stop")
}
/// The rule of 2.0.2 and before: the user could start nginx as root.
fn old_rule_away() -> Done {
    if read(OLD_RULE).is_some_and(|t| t.starts_with("# BHServe")) {
        remove(OLD_RULE)?;
        ok("removed the rule that let nginx run as root without a password");
    }
    Ok(())
}

// ── names ───────────────────────────────────────────────────────────────────
/// The user's own dnsmasq answers on port 5300; this file sends macOS there for one ending.
fn dns_on(who: &Who, tld: &str) -> Done {
    title(format!("DNS: every *.{tld} leads to this computer"));
    write(format!("/etc/resolver/{tld}"), dns_file().as_bytes(), 0o644)?;
    ok(format!("macOS asks BHServe for *.{tld}"));
    old_dns_away()?;
    keg_back(who);
    quiet("dscacheutil", &["-flushcache"]);
    quiet("killall", &["-HUP", "mDNSResponder"]);
    Ok(())
}
fn dns_off() -> Done {
    for f in std::fs::read_dir("/etc/resolver").into_iter().flatten().flatten() {
        if read(f.path()).as_deref() == Some(dns_file()) {
            remove(f.path())?;
        }
    }
    old_dns_away()?;
    ok("macOS no longer asks BHServe for names");
    Ok(())
}
/// Up to 1.7.22 dnsmasq ran as root, on files the user can change.
fn old_dns_away() -> Done {
    for f in ["/Library/LaunchDaemons/com.biswashost.bhserve.dnsmasq.plist", "/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist"] {
        if Path::new(f).exists() {
            quiet("launchctl", &["bootout", "system", f]);
            remove(f)?;
            ok("removed an old DNS service of root");
        }
    }
    quiet("pkill", &["-U", "0", "-x", "dnsmasq"]);
    Ok(())
}
/// `sudo brew services` had made Homebrew's dnsmasq root's, and Homebrew can't update it then.
fn keg_back(who: &Who) {
    for homebrew in ["/opt/homebrew", "/usr/local"] {
        let Some(keg) = keg(Path::new(homebrew)) else { continue };
        if give_back(&keg, who, 0) > 0 {
            ok(format!("Homebrew's dnsmasq belongs to {} again", who.name));
        }
    }
}
/// The link is the user's, and could lead to `/etc`: only a folder of Homebrew's dnsmasq itself counts.
fn keg(homebrew: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(homebrew.join("opt/dnsmasq")).ok()?;
    let version = real.strip_prefix(homebrew.join("Cellar/dnsmasq")).ok()?;
    (version.components().count() == 1).then_some(real)
}
/// The user can change this folder while we look at it. So every file is opened without following any link on the way, and
/// looked at when it is open: one that has a second name somewhere (`/etc/sudoers`, say) is left alone.
fn give_back(path: &Path, who: &Who, deep: u32) -> u32 {
    const NO_LINKS_AT_ALL: libc::c_int = 0x2000_0000; // O_NOFOLLOW_ANY
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else { return 0 };
    // SAFETY: the name ends with a zero; the number is closed below and used only here.
    let changed = unsafe {
        let fd = libc::open(name.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC | NO_LINKS_AT_ALL);
        if fd < 0 {
            return 0;
        }
        let mut s: libc::stat = std::mem::zeroed();
        let folder = libc::fstat(fd, &mut s) == 0 && s.st_mode & libc::S_IFMT == libc::S_IFDIR;
        let file = s.st_mode & libc::S_IFMT == libc::S_IFREG && s.st_nlink == 1;
        let changed = s.st_uid == 0 && (folder || file) && libc::fchown(fd, who.uid, 80) == 0;
        if changed && folder {
            libc::fchmod(fd, s.st_mode & 0o777);
        }
        libc::close(fd);
        u32::from(changed)
    };
    let inside = if deep < 12 { std::fs::read_dir(path).into_iter().flatten().flatten().collect() } else { Vec::new() };
    let real = |t: std::io::Result<std::fs::FileType>| t.is_ok_and(|t| !t.is_symlink());
    changed + inside.iter().filter(|f| real(f.file_type())).map(|f| give_back(&f.path(), who, deep + 1)).sum::<u32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_nginx_may_have_the_port() {
        assert_eq!(only_nginx("", 501), None);
        assert_eq!(only_nginx("p1\ncnginx\nu501\nf6\np2\ncnginx\nu501\nf6\n", 501), Some(true));
        assert_eq!(only_nginx("p1\ncnginx\nu0\nf6\np2\ncnginx\nu501\nf6\n", 501), Some(true));
        assert_eq!(only_nginx("p1\ncnc\nu501\nf6\n", 501), Some(false));
        assert_eq!(only_nginx("p1\ncnc\nu0\nf6\n", 501), Some(false));
        assert_eq!(only_nginx("p1\ncnginx\nu502\nf6\n", 501), Some(false));
        assert_eq!(only_nginx("p1\ncnginx\nu501\nf6\np2\ncnode\nu501\nf6\n", 501), Some(false));
        // What lsof really says.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: a number only.
        let me = unsafe { libc::getuid() };
        let said = asked("lsof", &["-nP", &format!("-iTCP:{}", l.local_addr().unwrap().port()), "-sTCP:LISTEN", "-Fcu"]).0;
        assert_eq!(only_nginx(&said, me), Some(false), "{said}");
        assert!(said.lines().any(|l| l.starts_with('c')) && said.lines().any(|l| l == format!("u{me}")), "{said}");
    }

    #[test]
    fn the_daemon_is_a_list_macos_can_read() {
        let f = std::env::temp_dir().join(format!("bhserve-ports-{}.plist", std::process::id()));
        std::fs::write(&f, daemon()).unwrap();
        let (said, good) = asked("plutil", &["-lint", f.to_str().unwrap()]);
        let command = asked("plutil", &["-extract", "ProgramArguments.2", "raw", f.to_str().unwrap()]).0;
        std::fs::remove_file(&f).unwrap();
        assert!(good, "{said}");
        assert_eq!(command.trim_end(), load());
    }

    #[test]
    fn only_homebrews_own_dnsmasq_goes_back() {
        let d = std::env::temp_dir().canonicalize().unwrap().join(format!("bhserve-keg-link-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Cellar/dnsmasq/2.91/sbin")).unwrap();
        std::fs::create_dir_all(d.join("Cellar/other/1")).unwrap();
        std::fs::create_dir_all(d.join("opt")).unwrap();
        for (to, good) in [("../Cellar/dnsmasq/2.91", true), ("/private/etc", false), ("../Cellar/other/1", false), ("../Cellar/dnsmasq", false), ("../Cellar/dnsmasq/2.91/sbin", false), ("../Cellar/dnsmasq/2.91/../../../..", false)] {
            let _ = std::fs::remove_file(d.join("opt/dnsmasq"));
            std::os::unix::fs::symlink(to, d.join("opt/dnsmasq")).unwrap();
            assert_eq!(keg(&d).is_some(), good, "{to}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_goes_back_without_what_is_linked_there() {
        // Without root nothing can be given away; what must hold is that a link is never followed.
        let d = std::env::temp_dir().canonicalize().unwrap().join(format!("bhserve-keg-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sbin")).unwrap();
        std::os::unix::fs::symlink("/private/etc", d.join("etc")).unwrap();
        let me = Who { uid: 501, gid: 20, name: "u".into(), group: "staff".into(), home: "/Users/u".into() };
        assert_eq!(give_back(&d, &me, 0) + give_back(&d.join("etc/hosts"), &me, 0), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
