//! The BHServe engine in Rust. One area at a time moves here from `engine/bhserve` (bash, macOS and Linux) and
//! `windows/src` (C#); see docs/PHASE2-RUST-ENGINE.md. Moved so far: reading the status and the logs, saving
//! the settings, adding, changing and removing a site, databases, the logins of phpMyAdmin and Adminer, starting and
//! stopping what needs no administrator. The files named `win_…` are the Windows ones.
//!
//! Rules of this crate:
//! - Reading changes nothing: no file is written, no server started.
//! - It runs inside the app, so it must not panic (the lints in Cargo.toml).
//! - What it does not know, it does not guess: [`read`] answers `None` and the old engine does the work.

#[cfg(unix)]
mod admin;
#[cfg(unix)]
mod certs;
mod change;
#[cfg(unix)]
mod commands;
#[cfg(unix)]
mod db;
mod db_rules;
mod fetch;
mod files;
mod logs;
#[cfg(unix)]
mod packages;
#[cfg(unix)]
mod get;
#[cfg(unix)]
mod half;
#[cfg(unix)]
mod linux;
#[cfg(unix)]
mod mac;
mod report;
#[cfg(unix)]
mod servers;
#[cfg(unix)]
mod settings;
#[cfg(unix)]
mod setup;
mod site;
#[cfg(unix)]
mod site_change;
#[cfg(unix)]
mod site_remove;
#[cfg(unix)]
mod sites;
#[cfg(unix)]
mod processes;
#[cfg(unix)]
mod programs;
#[cfg(unix)]
mod tools;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod versions;
#[cfg(unix)]
mod vhost;
#[cfg(windows)]
mod win_db;
#[cfg(windows)]
mod win_get;
#[cfg(windows)]
mod win_all;
#[cfg(windows)]
mod win_php;
#[cfg(any(windows, test))]
mod win_ini;
#[cfg(any(windows, test))]
mod win_plan;
#[cfg(windows)]
mod win_processes;
#[cfg(any(windows, test))]
mod win_rules;
#[cfg(windows)]
mod win_run;
#[cfg(windows)]
mod win_servers;
#[cfg(windows)]
mod win_sites;
#[cfg(any(windows, test))]
mod win_sources;
#[cfg(any(windows, test))]
mod win_text;
#[cfg(windows)]
mod windows;

use serde_json::Value;
use std::path::PathBuf;

pub(crate) const NOT_INITIALIZED: &str = "not initialized — run: bhserve init";

/// Where BHServe's own files are: `~/.bhserve`, on Windows `%LOCALAPPDATA%\BHServe`.
pub struct Ctx {
    pub home: PathBuf,
}

/// What a command printed.
#[derive(Debug, PartialEq)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub(crate) fn text(s: impl Into<String>) -> Output {
        Output { code: 0, stdout: s.into().into_bytes(), stderr: Vec::new() }
    }
    /// As the old engines do it: bash prints errors to stdout, C# to stderr.
    pub(crate) fn error(msg: &str) -> Output {
        if cfg!(windows) {
            Output { code: 1, stdout: Vec::new(), stderr: format!("  ✗ {msg}\n").into_bytes() }
        } else {
            Output { code: 1, stdout: format!("  \x1b[31m✗\x1b[0m {msg}\n").into_bytes(), stderr: Vec::new() }
        }
    }
}

impl Ctx {
    /// From the environment, as the old engines find it. None = there is no home folder to look in.
    pub fn detect() -> Option<Ctx> {
        if let Some(h) = std::env::var_os("BHSERVE_HOME").filter(|h| !h.is_empty()) {
            return Some(Ctx { home: h.into() });
        }
        #[cfg(unix)]
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".bhserve"));
        #[cfg(windows)]
        let home = windows::data_dir();
        home.map(|home| Ctx { home })
    }

    pub(crate) fn initialized(&self) -> bool {
        self.home.join("config").is_dir()
    }
}

/// The first call of the engine's own program, before anything is started.
pub fn begin() {
    #[cfg(unix)]
    admin::begin();
}

/// The snapshot the app shows. The error is a text for the user.
pub fn api(ctx: &Ctx) -> Result<Value, String> {
    #[cfg(unix)]
    return unix::api(ctx);
    #[cfg(windows)]
    return windows::api(ctx);
}

/// Can this program answer the command? Only as a normal user: work with administrator rights stays with the old
/// engine until its own step.
fn moved(ctx: &Ctx, args: &[String]) -> bool {
    let verb = args.first().map(String::as_str).unwrap_or_default();
    #[cfg(unix)]
    return !unix::is_foreign_root(&ctx.home) && matches!(verb, "api" | "logs" | "status" | "doctor");
    // On Windows `doctor` also repairs, and `status` is only for the terminal, which still uses bhserve.exe.
    #[cfg(windows)]
    return matches!((ctx, verb), (_, "api" | "logs"));
}

/// The file half of a command that changes something: only the old engine asks for it (see `half.rs`), never the app,
/// and never as root.
pub fn files(ctx: &Ctx, args: &[String]) -> Option<Output> {
    #[cfg(unix)]
    return if unix::is_foreign_root(&ctx.home) { None } else { half::run(ctx, args) };
    #[cfg(windows)]
    return win_sites::run(ctx, args);
}

/// The database commands: only the old engine asks for them (see `db.rs`), and never as root.
pub fn databases(ctx: &Ctx, args: &[String]) -> Option<Output> {
    #[cfg(unix)]
    return if unix::is_foreign_root(&ctx.home) { None } else { db::run(ctx, args) };
    #[cfg(windows)]
    return win_db::run(ctx, args);
}

/// Starting and stopping: only the old engine asks for it (see `programs.rs`), and never as root.
pub fn programs(ctx: &Ctx, args: &[String]) -> Option<Output> {
    #[cfg(unix)]
    return if unix::is_foreign_root(&ctx.home) { None } else { programs::run(ctx, args) };
    #[cfg(windows)]
    return win_run::run(ctx, args);
}

/// Downloads: only the old engine asks for them (see `get.rs`, `win_get.rs`). As root only for root's own BHServe: in the
/// folder of a user, a link he made would lead root somewhere else.
pub fn downloads(ctx: &Ctx, args: &[String]) -> Option<Output> {
    #[cfg(unix)]
    return if unix::is_foreign_root(&ctx.home) { None } else { get::run(ctx, args) };
    #[cfg(windows)]
    return win_get::run(ctx, args);
}

/// Whole commands that change something, done from the first word to the last (see `commands.rs`): its exit code. Only as
/// a program of its own, never inside the app, and never as root. It prints by itself.
pub fn act(ctx: &Ctx, args: &[String]) -> Option<i32> {
    #[cfg(unix)]
    return if unix::is_foreign_root(&ctx.home) { None } else { commands::run(ctx, args) };
    #[cfg(windows)]
    return win_all::run(ctx, args);
}

/// The user signs out or turns the computer off: stop all servers, in the few seconds there are. For the app itself: Windows
/// lets it start no other program then.
#[cfg(windows)]
pub fn session_ends(ctx: &Ctx, ends: &dyn Fn() -> bool) -> Vec<Vec<String>> {
    win_all::session_ends(ctx, ends)
}

/// Answer a reading command, or None: the old engine has to do it.
pub fn read(ctx: &Ctx, args: &[String]) -> Option<Output> {
    if !moved(ctx, args) {
        return None;
    }
    let (verb, rest) = args.split_first()?;
    match verb.as_str() {
        "api" => Some(match api(ctx) {
            Ok(v) => Output::text(format!("{v}\n")),
            Err(e) => Output::error(&e),
        }),
        "logs" => logs::run(ctx, rest),
        #[cfg(unix)]
        "status" => Some(unix::status(ctx)),
        #[cfg(unix)]
        "doctor" => Some(unix::doctor(ctx)),
        _ => None,
    }
}
