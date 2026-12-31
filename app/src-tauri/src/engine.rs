//! Drives the BHServe engine (crates/bhserve-core). The status and the logs are answered right here, inside the app. All
//! other commands run as a program of their own: macOS + Linux = `engine/bhserve`, Windows = `bhserve.exe`.
//! The GUI only ever asks for `api` (JSON snapshot) or runs one engine verb.
//!
//! Security model: the webview loads only bundled code under a strict CSP, but every Tauri command
//! is still callable by any script in it, so the RULES live here, not in the page:
//! - the first argument must be a known engine verb;
//! - only two environment variables may be passed (a DB password via env, never argv; and the
//!   "nginx reload follows" flag);
//! - the engine runs as the user. What needs the administrator it asks for itself, task by task (admin.rs; Windows:
//!   bhserve-admin.exe); the page has no say in it.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::process::Stdio;

/// Engine verbs the GUI may run.
const VERBS: &[&str] = &[
    "adminer", "api", "bootstrap", "config", "db", "disable", "dns", "enable", "helper", "init", "install", "loginitem",
    "logs", "mailpit", "node", "nodesite", "php", "pma", "pysite", "restart", "resecure", "secure",
    "site", "start", "status", "stop", "tunnel", "uninstall", "unsecure", "update", "doctor",
];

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

    fn base_cmd(&self) -> Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new(&self.path);
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            c
        }
        #[cfg(not(windows))]
        {
            let mut c = Command::new("/bin/bash");
            c.arg(&self.path);
            c
        }
    }

    /// Run one engine verb.
    pub fn run(&self, args: &[String], env: &[(String, String)]) -> Result<RunResult, String> {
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
        if !self.foreign {
            if let Some(o) = bhserve_core::Ctx::detect().and_then(|ctx| bhserve_core::read(&ctx, args)) {
                let text = |b: &[u8]| strip_ansi(&String::from_utf8_lossy(b));
                return Ok(RunResult { ok: o.code == 0, code: o.code, stdout: text(&o.stdout), stderr: text(&o.stderr) });
            }
        }
        let mut cmd = self.base_cmd();
        // Only what the page says counts: "no password" must not become one that was set for a terminal.
        cmd.args(args).env_remove("BHSERVE_DB_PASSWORD").env("BHSERVE_GUI", "1");
        for (k, v) in env {
            cmd.env(k, v);
        }
        #[cfg(unix)]
        let out = crate::admin::run(&self.path, &mut cmd);
        #[cfg(windows)]
        let out = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().and_then(crate::listen::to_its_end);
        let hint = if cfg!(windows) { " — if your antivirus has removed it, allow it there and install BHServe again" } else { "" };
        let out = out.map_err(|e| format!("could not start the engine ({}): {e}{hint}", self.path.display()))?;
        let text = |b: &[u8]| strip_ansi(&String::from_utf8_lossy(b));
        Ok(RunResult { ok: out.status.success(), code: out.status.code().unwrap_or(-1), stdout: text(&out.stdout), stderr: text(&out.stderr) })
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

#[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn quoting_defuses_shell_and_applescript() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(as_escape("x\"y\\z"), "x\\\"y\\\\z");
    }

    #[test]
    fn unknown_verb_and_env_refused() {
        let e = Engine { path: "/nonexistent".into(), foreign: true };
        assert!(e.run(&v(&["rm", "-rf"]), &[]).is_err());
        assert!(e.run(&v(&["api"]), &[("PATH".into(), "/tmp".into())]).is_err());
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(strip_ansi("\x1b[32m✓\x1b[0m ok"), "✓ ok");
    }
}
