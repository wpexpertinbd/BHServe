//! OpenLiteSpeed. nginx answers the browser and passes its sites on to it; it takes PHP from the user's own pools. Its
//! main process belongs to root, as its package wants it, so everything it reads or writes as root (settings, logs) lies
//! in folders of root. What works on requests runs as the user.

use super::packages::{apt_install, source};
use crate::system::{installed, is_program, ok, os, quiet, read, remove, title, warn, write, Who};
use super::LIBRARY;
use super::{no, Done};
use bhserve_admin::tasks::OlsSite;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

const HOME: &str = "/usr/local/lsws";
const CONTROL: &str = "/usr/local/lsws/bin/lswsctrl";
const SETTINGS: &str = "/usr/local/lsws/conf/httpd_config.conf";
const LOGS: &str = "/var/log/bhserve-ols";
const PORT: u16 = 8088;
const BEGIN: &str = "# BHSERVE-SITES-BEGIN";
const END: &str = "# BHSERVE-SITES-END";
const WATCHER: &str = "bhserve-ols-watch";
const LISTENER: &str = "listener BHServe";

pub fn install(who: &Who) -> Done {
    title("Installing OpenLiteSpeed  (from LiteSpeed's own packages)");
    if !Path::new("/etc/apt/sources.list.d/lst_debian_repo.list").exists() {
        let (key, name) = ("/usr/share/keyrings/bhserve-litespeed.gpg", os("VERSION_CODENAME"));
        let line = format!("deb [signed-by={key}] https://rpms.litespeedtech.com/debian/ {name} main\n");
        source("bhserve-litespeed", "https://rpms.litespeedtech.com/debian/lst_repo.gpg", key, &line)?;
        quiet("apt-get", &["-o", "DPkg::Lock::Timeout=300", "update"]);
    }
    // Its own PHP: without it, the server ends at once (its settings page runs on it). Sites use the user's PHP.
    if !apt_install(&["openlitespeed", "lsphp83", "inotify-tools"]) || !is_program(Path::new(CONTROL)) {
        return no("OpenLiteSpeed was not installed");
    }
    configure(who)?;
    ok("openlitespeed installed");
    Ok(())
}

/// Its settings are ours from now on. The original stays beside them.
pub fn configure(who: &Who) -> Done {
    // Any letters can be in it. One that is there and can't be read is not the same as none.
    let old = match std::fs::read(SETTINGS) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return no(format!("{SETTINGS} can't be read, so it was left as it is: {e}")),
        old => old.unwrap_or_default(),
    };
    if !old.windows(BEGIN.len()).any(|w| w == BEGIN.as_bytes()) {
        // The package has started it with its own settings, beside systemd; it holds the ports.
        end();
        // The first one is the package's own. One that somebody made later is kept too.
        let first = format!("{SETTINGS}.bhserve-orig");
        if !old.is_empty() {
            write(if Path::new(&first).exists() { format!("{SETTINGS}.bhserve-before") } else { first }, &old, 0o640)?;
        }
        write(SETTINGS, settings(who).as_bytes(), 0o640)?;
        ok(format!("OpenLiteSpeed uses BHServe's settings (only this computer reaches it; it works as {})", who.name));
    }
    // Its settings page, for this computer only.
    let page = format!("{HOME}/admin/conf/admin_config.conf");
    if let Some(text) = read(&page).filter(|t| t.contains("*:7080")) {
        write(&page, text.replace("*:7080", "127.0.0.1:7080").as_bytes(), 0o640)?;
    }
    owned_by_its_user();
    std::fs::create_dir_all(LOGS).or_else(|e| no(format!("{LOGS}: {e}")))
}
/// The package gives its settings to a user of its own, whose settings page can change them.
fn owned_by_its_user() {
    for f in [SETTINGS.to_string(), format!("{SETTINGS}.bhserve-orig"), format!("{HOME}/admin/conf/admin_config.conf"), format!("{HOME}/conf/vhosts")] {
        quiet("chown", &["-R", "-h", "lsadm:nogroup", &f]);
    }
}

fn settings(who: &Who) -> String {
    format!(
        "# BHServe's settings for OpenLiteSpeed (the package's own: httpd_config.conf.bhserve-orig).\n\
         # What is between the BHSERVE-SITES lines is written anew with every change of a site. The rest is yours.\n\
         serverName                bhserve\nuser                      {}\ngroup                     {}\n{COMMON}{BEGIN}\n{END}\n",
        who.name, who.group
    )
}
const COMMON: &str = "priority                  0
inMemBufSize              60M
swappingDir               /tmp/lshttpd/swap
autoFix503                1
gracefulRestartTimeout    15
mime                      conf/mime.properties
showVersionNumber         0
adminEmails

errorlog logs/error.log {
  logLevel                WARN
  debugLevel              0
  rollingSize             10M
  enableStderrLog         1
}
accesslog logs/access.log {
  rollingSize             10M
  keepDays                7
  compressArchive         0
}
indexFiles                index.php, index.html

expires  {
  enableExpires           1
}
tuning  {
  maxConnections          2000
  maxSSLConnections       200
  connTimeout             300
  maxKeepAliveReq         1000
  keepAliveTimeout        5
  maxReqURLLen            32768
  maxReqHeaderSize        65536
  maxReqBodySize          2047M
  maxDynRespHeaderSize    32768
  maxDynRespSize          2047M
  maxCachedFileSize       4096
  totalInMemCacheSize     20M
  maxMMapFileSize         256K
  totalMMapCacheSize      40M
  useSendfile             1
  fileETag                28
  enableGzipCompress      1
  compressibleTypes       default
  enableDynGzipCompress   1
  gzipCompressLevel       6
}
fileAccessControl  {
  followSymbolLink        1
  checkSymbolLink         0
  requiredPermissionMask  000
  restrictedPermissionMask 000
}
perClientConnLimit  {
  staticReqPerSec         0
  dynReqPerSec            0
  outBandwidth            0
  inBandwidth             0
}
accessDenyDir  {
  dir                     /etc/*
  dir                     /dev/*
  dir                     conf/*
  dir                     admin/conf/*
}
accessControl  {
  allow                   ALL
}
";

/// All its sites, instead of the ones it had. It then runs when there is one, and reads its settings again.
pub fn sites(who: &Who, sites: &[OlsSite]) -> Done {
    if !is_program(Path::new(CONTROL)) {
        return if sites.is_empty() { Ok(()) } else { no("OpenLiteSpeed is not installed") };
    }
    configure(who)?;
    // Read before anything changes: it names the files of the sites.
    let Some(old) = read(SETTINGS) else { return no(format!("{SETTINGS} can't be read, so nothing was changed")) };
    let folder = format!("{HOME}/conf/vhosts");
    for s in sites {
        write(format!("{folder}/bhserve-{}/vhconf.conf", s.name), site(who, s).as_bytes(), 0o640)?;
    }
    let new = with_sites(&old, sites);
    if new != old {
        write(SETTINGS, new.as_bytes(), 0o640)?;
    }
    for f in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.strip_prefix("bhserve-").is_some_and(|n| !sites.iter().any(|s| s.name == n)) {
            // Only our one file and then the folder, if nothing else is in it.
            remove(f.path().join("vhconf.conf"))?;
            let _ = std::fs::remove_dir(f.path());
        }
    }
    owned_by_its_user();
    watch(who, sites)?;
    // The user may not start it without a password, so with sites it comes up with the computer.
    quiet("systemctl", &[if sites.is_empty() { "disable" } else { "enable" }, "lshttpd"]);
    match (runs(), sites.is_empty()) {
        (true, _) => control("reload"),
        (false, false) => control("start"),
        (false, true) => Ok(()),
    }
}

fn with_sites(old: &str, sites: &[OlsSite]) -> String {
    let mut block = format!("{BEGIN}\n");
    for s in sites {
        block += &format!(
            "virtualhost bhserve-{0} {{\n  vhRoot                  {1}\n  configFile              conf/vhosts/bhserve-{0}/vhconf.conf\n  allowSymbolLink         1\n  enableScript            1\n  restrained              0\n}}\n",
            s.name, s.root
        );
    }
    if !sites.is_empty() {
        block += &format!("{LISTENER} {{\n  address                 127.0.0.1:{PORT}\n  secure                  0\n");
        for s in sites {
            block += &format!("  map                     bhserve-{} {}\n", s.name, s.domains.join(", "));
        }
        block += "}\n";
    }
    block += &format!("{END}\n");
    match old.split_once(BEGIN).and_then(|(before, rest)| Some((before, rest.split_once(END)?.1))) {
        Some((before, after)) => format!("{before}{block}{}", after.strip_prefix('\n').unwrap_or(after)),
        None => format!("{}\n{block}", old.trim_end()),
    }
}

fn site(who: &Who, s: &OlsSite) -> String {
    let (name, root, php) = (&s.name, &s.root, &s.php);
    format!(
        "# BHServe: {name} (PHP {php}) - written anew with every change of the site
docRoot                   {root}
vhDomain                  {}
enableGzip                1

errorlog {LOGS}/{name}-error.log {{
  useServer               0
  logLevel                WARN
  rollingSize             10M
}}
accesslog {LOGS}/{name}-access.log {{
  useServer               0
  rollingSize             10M
  keepDays                7
}}

index  {{
  useServer               0
  indexFiles              index.php, index.html, index.htm
}}

scripthandler  {{
  add                     fcgi:bhphp{php} php
}}

extprocessor bhphp{php} {{
  type                    fcgi
  address                 UDS:/{}/run/php-{php}.sock
  maxConns                20
  initTimeout             60
  retryTimeout            0
  persistConn             1
  respBuffer              0
  autoStart               0
}}

rewrite  {{
  enable                  1
  autoLoadHtaccess        1
  logLevel                0
  rules                   <<<END_rewrite
RewriteCond %{{HTTP:X-Forwarded-Proto}} https
RewriteRule .* - [E=HTTPS:on]
END_rewrite
}}
",
        s.domains.first().map(String::as_str).unwrap_or_default(),
        who.bhserve().display()
    )
}

// ── start and stop ──────────────────────────────────────────────────────────
/// Its number files can be old, and systemd does not always know. Somebody who answers is there.
fn runs() -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_millis(500)).is_ok() || !processes().is_empty()
}
/// By the program itself, not by its name: anybody can call a program `litespeed`.
fn processes() -> Vec<i32> {
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    all.filter_map(|p| p.file_name().to_str()?.parse().ok())
        .filter(|pid: &i32| std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|e| e.starts_with(format!("{HOME}/bin"))))
        .collect()
}
/// Does it work with its settings? Without a site it has no port of ours; then it is enough that it stays.
fn up() -> bool {
    if read(SETTINGS).is_some_and(|t| t.lines().any(|l| l.starts_with(LISTENER))) {
        return TcpStream::connect(("127.0.0.1", PORT)).is_ok();
    }
    std::thread::sleep(Duration::from_secs(1));
    !processes().is_empty()
}
fn until(good: impl Fn() -> bool, seconds: u64) -> bool {
    let begin = Instant::now();
    while !good() {
        if begin.elapsed() > Duration::from_secs(seconds) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

pub fn control(action: &str) -> Done {
    if !is_program(Path::new(CONTROL)) {
        return no("OpenLiteSpeed is not installed");
    }
    match action {
        "stop" => {
            end();
            if !processes().is_empty() {
                return no("OpenLiteSpeed does not stop");
            }
            ok("OpenLiteSpeed stopped");
            return Ok(());
        }
        "restart" => end(),
        "reload" if runs() => {
            if !(quiet("systemctl", &["is-active", "--quiet", "lshttpd"]) && quiet("systemctl", &["reload", "lshttpd"])) {
                quiet_control("restart");
            }
            return if until(up, 10) { Ok(()) } else { no(format!("OpenLiteSpeed did not come back with its new settings — see {HOME}/logs/error.log")) };
        }
        "reload" => return Ok(()),
        _ if runs() => {
            ok(format!("OpenLiteSpeed runs already (:{PORT})"));
            return Ok(());
        }
        _ => {}
    }
    if !quiet("systemctl", &["start", "lshttpd"]) {
        quiet_control("start");
    }
    if until(up, 10) {
        ok(format!("OpenLiteSpeed started (:{PORT})"));
        Ok(())
    } else {
        no(format!("OpenLiteSpeed did not start — see {HOME}/logs/error.log"))
    }
}
fn quiet_control(word: &str) {
    let _ = crate::system::program("env").args([CONTROL, word]).output();
}
/// Its package starts it beside systemd, and tells systemd to leave its processes alone: a stop needs more than one word.
fn end() {
    quiet("systemctl", &["stop", "lshttpd"]);
    quiet_control("stop");
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        if until(|| processes().is_empty(), 6) {
            break;
        }
        for pid in processes() {
            // SAFETY: two numbers; the list was made a moment ago.
            unsafe { libc::kill(pid, signal) };
        }
    }
}

// ── .htaccess ───────────────────────────────────────────────────────────────
/// It reads a changed `.htaccess` by itself, but not always all of it. So something looks (as the user) for changes in
/// the sites' folders and tells the server.
fn watch(who: &Who, sites: &[OlsSite]) -> Done {
    let (script, unit) = (format!("{LIBRARY}/ols-htaccess-watch.sh"), format!("/etc/systemd/system/{WATCHER}.service"));
    if sites.is_empty() {
        quiet("systemctl", &["disable", "--now", WATCHER]);
        remove(&unit)?;
        remove(&script)?;
        quiet("systemctl", &["daemon-reload"]);
        return Ok(());
    }
    if !installed("inotify-tools") {
        warn("without inotify-tools a changed .htaccess can need a restart of OpenLiteSpeed");
        return Ok(());
    }
    let mut roots: Vec<&str> = sites.iter().map(|s| s.root.as_str()).collect();
    roots.sort_unstable();
    roots.dedup();
    let text = format!(
        "[Unit]\nDescription=BHServe: a changed .htaccess for OpenLiteSpeed\nAfter=network.target\n\n[Service]\nType=simple\nExecStart=/bin/bash {script} {} {}\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=multi-user.target\n",
        who.name,
        roots.join(" ")
    );
    let same = read(&script).as_deref() == Some(WATCH) && read(&unit).as_deref() == Some(text.as_str());
    if same && quiet("systemctl", &["is-active", "--quiet", WATCHER]) {
        return Ok(());
    }
    write(&script, WATCH.as_bytes(), 0o755)?;
    write(&unit, text.as_bytes(), 0o644)?;
    quiet("systemctl", &["daemon-reload"]);
    quiet("systemctl", &["enable", WATCHER]);
    if !quiet("systemctl", &["restart", WATCHER]) {
        warn("a changed .htaccess can need a restart of OpenLiteSpeed: what looks for changes did not start");
    }
    Ok(())
}
/// `-m`: without it, folders made later are not looked at; `--include` has the same fault.
const WATCH: &str = r#"#!/bin/bash
# BHServe: OpenLiteSpeed reads its settings again when a site's .htaccess changes. Usage: USER FOLDER...
user="$1"; shift
runuser -u "$user" -- inotifywait -m -q -r -e close_write -e create -e delete -e moved_to --format '%w%f' -- "$@" 2>/dev/null |
while IFS= read -r f; do
  case "$f" in */.htaccess) ;; *) continue ;; esac
  sleep 2                                    # an editor saves in several steps
  while IFS= read -r -t 0.3 f; do :; done
  systemctl reload lshttpd >/dev/null 2>&1 || /usr/local/lsws/bin/lswsctrl restart >/dev/null 2>&1 || true
done
"#;

pub fn before_removal() {
    quiet("systemctl", &["disable", "--now", WATCHER]);
    let _ = remove(format!("/etc/systemd/system/{WATCHER}.service"));
    let _ = remove(format!("{LIBRARY}/ols-htaccess-watch.sh"));
    end();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_settings() {
        let u = Who { uid: 1000, gid: 1000, name: "u".into(), group: "g".into(), home: "/home/u".into() };
        let one = OlsSite { name: "shop".into(), domains: vec!["shop.test".into(), "www.shop.test".into()], root: "/home/u/www/shop".into(), php: "8.4".into() };
        let empty = settings(&u);
        assert!(empty.contains("\nuser                      u\ngroup                     g\npriority "));
        let with = with_sites(&(empty.clone() + "# mine\n"), std::slice::from_ref(&one));
        assert!(with.contains("  map                     bhserve-shop shop.test, www.shop.test\n") && with.ends_with("# BHSERVE-SITES-END\n# mine\n"), "{with}");
        assert_eq!(with_sites(&with, std::slice::from_ref(&one)), with, "the same again");
        assert_eq!(with_sites(&with, &[]), empty + "# mine\n", "no site: as before");
        let file = site(&u, &one);
        assert!(file.contains("UDS://home/u/.bhserve/run/php-8.4.sock") && !file.contains("/home/u/.bhserve/logs"));
        assert!(file.contains("RewriteCond %{HTTP:X-Forwarded-Proto} https\n"));
    }
}
