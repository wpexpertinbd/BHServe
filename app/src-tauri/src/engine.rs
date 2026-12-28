//! Drives the BHServe engine. What has moved to Rust (crates/bhserve-core: the status and the logs) is answered right
//! here; everything else goes to the old engine: macOS + Linux = bash `engine/bhserve`, Windows = `bhserve.exe` (C#).
//! The GUI only ever asks for `api` (JSON snapshot) or runs one engine verb.
//!
//! Security model: the webview loads only bundled code under a strict CSP, but every Tauri command
//! is still callable by any script in it, so the RULES live here, not in the page:
//! - the first argument must be a known engine verb;
//! - only two environment variables may be passed (a DB password via env, never argv; and the
//!   "nginx reload follows" flag);
//! - elevation follows each OS's own rules (macOS: an allow-list of verbs; Linux: the same
//!   privileged-verb set as the GTK app). The page can ask for a prompt, never widen the list.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Engine verbs the GUI may run (the set the macOS SwiftUI app and Linux GTK app use).
const VERBS: &[&str] = &[
    "adminer", "api", "bootstrap", "config", "db", "disable", "dns", "enable", "helper", "init", "install", "loginitem",
    "logs", "mailpit", "node", "nodesite", "php", "pma", "pysite", "restart", "resecure", "secure",
    "site", "start", "status", "stop", "tunnel", "uninstall", "unsecure", "update", "doctor",
];

#[cfg(not(windows))]
const LINUX_ENGINE: &str = "/usr/lib/bhserve/engine/bhserve";
#[cfg(not(windows))]
const LINUX_POLICY: &str = "/usr/share/polkit-1/actions/com.biswashost.bhserve.policy";

/// Env vars the page may set for one run.
const ENV_ALLOW: &[&str] = &["BHSERVE_DB_PASSWORD", "BHSERVE_NGINX_DEFERRED"];

#[derive(Serialize)]
pub struct RunResult {
    pub ok: bool,
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Engine {
    pub path: PathBuf,
    /// Another engine was asked for (BHSERVE_ENGINE): then it answers everything.
    pub foreign: bool,
}

impl Engine {
    /// Find the engine: explicit override, then the copy bundled with the app, then the install
    /// locations the current per-OS apps use, then the dev checkout.
    pub fn locate(resource_dir: Option<PathBuf>) -> Engine {
        if let Ok(e) = std::env::var("BHSERVE_ENGINE") {
            if !e.is_empty() && Path::new(&e).exists() {
                return Engine { path: PathBuf::from(e), foreign: true };
            }
        }
        let exe_name = if cfg!(windows) { "bhserve.exe" } else { "bhserve" };
        let mut cands: Vec<PathBuf> = Vec::new();
        if let Some(r) = resource_dir {
            cands.push(r.join("engine").join(exe_name));
            cands.push(r.join(exe_name));
        }
        if cfg!(target_os = "linux") {
            cands.push("/usr/lib/bhserve/engine/bhserve".into());
            cands.push("/opt/bhserve/engine/bhserve".into());
        }
        if let Some(h) = home() {
            cands.push(h.join(".bhserve/engine/bhserve"));
        }
        // dev: app/src-tauri → ../../engine/bhserve (debug builds only: a release must not carry,
        // or fall back to, the build machine's checkout path)
        #[cfg(debug_assertions)]
        cands.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine").join(exe_name));
        for c in &cands {
            if c.is_file() {
                return Engine { path: c.clone(), foreign: false };
            }
        }
        Engine { path: cands.pop().unwrap_or_else(|| exe_name.into()), foreign: false }
    }

    fn base_cmd(&self, elevate: bool) -> Result<Command, String> {
        #[cfg(windows)]
        {
            // bhserve.exe asks for UAC itself (through bhserve-elevate.exe) for the few steps that
            // need it (hosts file, Defender), so the GUI never elevates. No console window.
            use std::os::windows::process::CommandExt;
            let _ = elevate;
            let mut c = Command::new(&self.path);
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            Ok(c)
        }
        #[cfg(not(windows))]
        self.unix_cmd(elevate)
    }

    #[cfg(not(windows))]
    fn unix_cmd(&self, elevate: bool) -> Result<Command, String> {
        if !elevate {
            let mut c = Command::new("/bin/bash");
            c.arg(&self.path);
            return Ok(c);
        }
        if cfg!(target_os = "linux") {
            // Same order as the GTK app: passwordless sudo (WSL / configured sudoers), else pkexec.
            if Command::new("sudo").args(["-n", "true"]).output().map(|o| o.status.success()).unwrap_or(false) {
                let mut c = Command::new("sudo");
                c.args(["-E", "bash"]).arg(&self.path);
                return Ok(c);
            }
            // The .deb ships a polkit action for exactly this engine path: a clear prompt text, and the
            // approval is remembered for a few minutes for THIS app process only.
            if self.path == Path::new(LINUX_ENGINE) && Path::new(LINUX_POLICY).is_file() && std::env::var_os("BHSERVE_HOME").is_none() {
                let mut c = Command::new("pkexec");
                c.arg(LINUX_ENGINE);
                return Ok(c);
            }
            let bh_home = std::env::var("BHSERVE_HOME")
                .ok()
                .or_else(|| home().map(|h| h.join(".bhserve").to_string_lossy().into_owned()))
                .unwrap_or_default();
            let mut c = Command::new("pkexec");
            c.arg("env").arg(format!("BHSERVE_HOME={bh_home}")).arg("BHSERVE_GUI=1").arg("bash").arg(&self.path);
            return Ok(c);
        }
        Err("internal: macOS elevation goes through osascript".into())
    }

    /// Run one engine verb. `want_admin` = the page asks for the admin prompt (macOS) / root (Linux).
    pub fn run(&self, args: &[String], env: &[(String, String)], want_admin: bool) -> Result<RunResult, String> {
        let verb = args.first().ok_or("no engine verb given")?;
        if !VERBS.contains(&verb.as_str()) {
            return Err(format!("unknown engine verb: {verb}"));
        }
        for (k, _) in env {
            if !ENV_ALLOW.contains(&k.as_str()) {
                return Err(format!("environment variable not allowed: {k}"));
            }
        }
        if args.iter().any(|a| a.contains('\0')) {
            return Err("invalid argument".into());
        }
        if !self.foreign && !want_admin {
            if let Some(o) = bhserve_core::Ctx::detect().and_then(|ctx| bhserve_core::read(&ctx, args)) {
                let text = |b: &[u8]| strip_ansi(&String::from_utf8_lossy(b));
                return Ok(RunResult { ok: o.code == 0, code: o.code, stdout: text(&o.stdout), stderr: text(&o.stderr) });
            }
        }
        let elevate = if cfg!(target_os = "linux") {
            // The page cannot ask for root on Linux: the GTK app never forces it, and a forced
            // `nodesite start` would run a stored command as root. Only the verb rules decide.
            let _ = want_admin;
            linux_needs_root(args, ols_site_change(args)) && !is_root() && !linux_rootless_ok(args)
        } else if cfg!(target_os = "macos") {
            if want_admin && !mac_admin_allowed(args) {
                return Err(format!("an admin prompt is not allowed for: {}", args.join(" ")));
            }
            want_admin
        } else {
            // Windows: the engine elevates itself; the page's wish is not needed.
            let _ = want_admin;
            false
        };

        if cfg!(target_os = "macos") && elevate {
            return self.run_mac_admin(args, env);
        }
        let mut cmd = self.base_cmd(elevate)?;
        cmd.args(args);
        cmd.env("BHSERVE_GUI", "1");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().map_err(|e| format!("could not start the engine ({}): {e}", self.path.display()))?;
        let code = out.status.code().unwrap_or(-1);
        let stderr = strip_ansi(&String::from_utf8_lossy(&out.stderr));
        // pkexec: 126 = dialog dismissed, 127 = not authorized.
        if cfg!(target_os = "linux") && elevate && (code == 126 || code == 127) {
            return Ok(RunResult {
                ok: false,
                code,
                stdout: String::new(),
                stderr: "Cancelled — administrator approval is required for this action.".into(),
            });
        }
        Ok(RunResult { ok: out.status.success(), code, stdout: strip_ansi(&String::from_utf8_lossy(&out.stdout)), stderr })
    }

    /// macOS GUI admin prompt. Arguments are single-quoted for the shell, then escaped for the
    /// AppleScript string literal — never interpolated raw (same as the SwiftUI app's Engine.swift).
    fn run_mac_admin(&self, args: &[String], env: &[(String, String)]) -> Result<RunResult, String> {
        let mut parts: Vec<String> = Vec::new();
        for (k, v) in env {
            parts.push(format!("{k}={}", sh_quote(v)));
        }
        parts.push("/bin/bash".into());
        parts.push(sh_quote(&self.path.to_string_lossy()));
        parts.extend(args.iter().map(|a| sh_quote(a)));
        let script = format!("do shell script \"{}\" with administrator privileges", as_escape(&parts.join(" ")));
        let out = Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
            .map_err(|e| format!("could not show the admin prompt: {e}"))?;
        let code = out.status.code().unwrap_or(-1);
        let mut stderr = strip_ansi(&String::from_utf8_lossy(&out.stderr));
        if stderr.contains("User canceled") || stderr.contains("(-128)") {
            stderr = "Cancelled — administrator approval is required for this action.".into();
        }
        Ok(RunResult { ok: out.status.success(), code, stdout: strip_ansi(&String::from_utf8_lossy(&out.stdout)), stderr })
    }
}

/// macOS: the verbs the SwiftUI app ever elevates (AppState.control / installHelper).
fn mac_admin_allowed(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    matches!(
        a.as_slice(),
        ["start" | "stop" | "restart", "nginx" | "all" | "dnsmasq" | "dns"] | ["helper", "install" | "uninstall"]
    )
}

/// Linux: same rule as linux/app/bhserve/engine.py `_needs_root` (keep them in step).
fn linux_needs_root(args: &[String], force: bool) -> bool {
    if force {
        return true;
    }
    let v = args.first().map(|s| s.as_str()).unwrap_or("");
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
    const PRIV: &[&str] = &[
        "install", "update", "uninstall", "start", "stop", "restart", "secure", "unsecure", "resecure", "dns",
        "helper", "pma", "adminer", "mailpit", "loginitem", "bootstrap",
    ];
    PRIV.contains(&v)
        || (v == "site" && matches!(sub, "add" | "rm" | "remove" | "server"))
        // new addresses go to /etc/hosts
        || (v == "site" && sub == "subdomain" && matches!(args.get(2).map(|s| s.as_str()), Some("add" | "rm" | "remove")))
        || (v == "config" && sub == "set" && args.get(2).is_some_and(|k| k == "tld"))
        || (matches!(v, "pysite" | "nodesite") && matches!(sub, "add" | "rm" | "remove"))
}

/// Changing an OpenLiteSpeed site, or the ports while there is one, also changes that server's own config, which
/// only root can write (the GTK app's `force_root`). The site's own file decides, not the page.
fn ols_site_change(args: &[String]) -> bool {
    let home = std::env::var_os("BHSERVE_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".bhserve"))).unwrap_or_default();
    let sites = home.join("nginx/sites");
    if let Some(name) = ols_site_name(args) {
        return ["conf", "conf.disabled"].iter().any(|ext| is_ols_file(&sites.join(format!("{name}.{ext}"))));
    }
    let ports = matches!(args, [v, s, k, ..] if v == "config" && s == "set" && (k == "http_port" || k == "https_port"));
    ports && std::fs::read_dir(sites).is_ok_and(|d| d.flatten().any(|f| is_ols_file(&f.path())))
}
fn is_ols_file(f: &Path) -> bool {
    std::fs::read_to_string(f)
        .is_ok_and(|t| t.lines().any(|l| l.starts_with('#') && l.split_whitespace().any(|w| w == "server=ols")))
}
fn ols_site_name(args: &[String]) -> Option<&str> {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let name = match a.as_slice() {
        ["site", "php" | "root" | "enable" | "disable", name, ..] | ["site", "subdomain", "add" | "rm" | "remove", name, ..] => *name,
        _ => return None,
    };
    name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.').then_some(name)
}

/// Password-less control is on (engine `helper install`): start/stop then runs as the user.
/// OpenLiteSpeed is a root-only service, so targets that may touch it still ask.
fn linux_rootless_ok(args: &[String]) -> bool {
    let v = args.first().map(|s| s.as_str()).unwrap_or("");
    let target = args.get(1).map(|s| s.as_str()).unwrap_or("all");
    rootless_verb(v, target, Path::new("/usr/local/lsws/bin/lswsctrl").exists())
        && my_uid().is_some_and(|uid| {
            let conf = std::fs::read_to_string("/etc/sysctl.d/60-bhserve.conf").unwrap_or_default();
            let floor = std::fs::read_to_string("/proc/sys/net/ipv4/ip_unprivileged_port_start").unwrap_or_default();
            rootless_conf(&conf, &floor, uid)
        })
}
fn rootless_verb(verb: &str, target: &str, ols: bool) -> bool {
    matches!(verb, "start" | "stop" | "restart")
        && !matches!(target, "ols" | "openlitespeed" | "dnsmasq")
        && !(target == "all" && ols)
}
fn rootless_conf(conf: &str, floor: &str, uid: u32) -> bool {
    conf.lines().any(|l| l == format!("# bhserve-user-uid={uid}")) && floor.trim().parse::<u32>().is_ok_and(|p| p <= 80)
}
#[cfg(unix)]
fn my_uid() -> Option<u32> {
    std::fs::metadata("/proc/self").ok().map(|m| std::os::unix::fs::MetadataExt::uid(&m))
}
#[cfg(not(unix))]
fn my_uid() -> Option<u32> {
    None
}

#[cfg(unix)]
fn is_root() -> bool {
    // Only used on Linux: /proc/self is owned by our effective uid (std has no getuid, no libc dep).
    std::fs::metadata("/proc/self").map(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0).unwrap_or(false)
}
#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn as_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Drop terminal colour/escape sequences (the engine prints ANSI for its ✓/✗/headers).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' && it.peek() == Some(&'[') {
            it.next();
            while let Some(&n) = it.peek() {
                it.next();
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mac_admin_list_is_narrow() {
        assert!(mac_admin_allowed(&v(&["start", "nginx"])));
        assert!(mac_admin_allowed(&v(&["helper", "install"])));
        assert!(!mac_admin_allowed(&v(&["site", "add", "x"])));
        assert!(!mac_admin_allowed(&v(&["start", "nginx", "extra"])));
        assert!(!mac_admin_allowed(&v(&["db", "drop", "x"])));
    }

    #[test]
    fn linux_rules_match_gtk_app() {
        assert!(linux_needs_root(&v(&["site", "add", "x"]), false));
        assert!(!linux_needs_root(&v(&["site", "php", "x", "8.4"]), false));
        assert!(linux_needs_root(&v(&["site", "php", "x", "8.4"]), true));
        assert!(!linux_needs_root(&v(&["db", "list"]), false));
        assert!(linux_needs_root(&v(&["site", "subdomain", "add", "x", "api"]), false));
        assert!(!linux_needs_root(&v(&["site", "subdomain", "list", "x"]), false));
        assert!(linux_needs_root(&v(&["config", "set", "tld", "dev"]), false));
        assert!(!linux_needs_root(&v(&["config", "set", "http_port", "8080"]), false));
        assert!(linux_needs_root(&v(&["loginitem", "enable"]), false));
        assert!(linux_needs_root(&v(&["site", "rm", "x", "--purge", "--expect-path", "", "--expect-db", "x"]), false));
    }

    #[test]
    fn a_removal_plan_never_asks_for_a_password() {
        let plan = v(&["site", "plan", "x", "--json"]);
        assert!(VERBS.contains(&"site"));
        assert!(!linux_needs_root(&plan, ols_site_change(&plan)) && !mac_admin_allowed(&plan));
    }

    #[test]
    fn only_changes_to_a_site_look_for_openlitespeed() {
        assert_eq!(ols_site_name(&v(&["site", "php", "my.shop", "8.4"])), Some("my.shop"));
        assert_eq!(ols_site_name(&v(&["site", "subdomain", "add", "shop", "api"])), Some("shop"));
        assert_eq!(ols_site_name(&v(&["site", "disable", "shop"])), Some("shop"));
        assert_eq!(ols_site_name(&v(&["site", "subdomain", "list", "shop"])), None);
        assert_eq!(ols_site_name(&v(&["site", "plan", "shop"])), None);
        assert_eq!(ols_site_name(&v(&["site", "root", "../../etc", "/x"])), None);
    }

    #[test]
    fn rootless_only_for_the_right_user_and_verbs() {
        let c = "# x\n# bhserve-user-uid=1000\nnet.ipv4.ip_unprivileged_port_start = 80\n";
        assert!(rootless_conf(c, "80\n", 1000));
        assert!(!rootless_conf(c, "80\n", 100));
        assert!(!rootless_conf(c, "1024\n", 1000));
        assert!(!rootless_conf("", "80\n", 1000));
        assert!(rootless_verb("start", "all", false) && rootless_verb("restart", "php@8.5", true));
        assert!(!rootless_verb("start", "all", true));
        assert!(!rootless_verb("install", "nginx", false) && !rootless_verb("start", "dnsmasq", false));
        assert!(linux_needs_root(&v(&["bootstrap"]), false));
    }

    #[test]
    fn quoting_defuses_shell_and_applescript() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(as_escape("x\"y\\z"), "x\\\"y\\\\z");
    }

    #[test]
    fn unknown_verb_and_env_refused() {
        let e = Engine { path: "/nonexistent".into(), foreign: true };
        assert!(e.run(&v(&["rm", "-rf"]), &[], false).is_err());
        assert!(e.run(&v(&["api"]), &[("PATH".into(), "/tmp".into())], false).is_err());
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(strip_ansi("\x1b[32m✓\x1b[0m ok"), "✓ ok");
    }
}
