//! `bhserve-admin`: the only program of BHServe that runs as administrator. It does the tasks of a fixed list
//! (`tasks.rs`) and nothing else, whoever calls it: docs/PHASE2-RUST-ENGINE.md.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::panic))]
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(unix)]
mod as_user;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(unix)]
mod system;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as this;
#[cfg(target_os = "macos")]
use mac as this;

fn main() {
    let args: Vec<String> = match std::env::args_os().skip(1).map(|a| a.into_string()).collect() {
        Ok(a) => a,
        Err(_) => std::process::exit(bhserve_admin::tasks::UNKNOWN),
    };
    if args == ["--version"] {
        // On Windows nobody may be there to read it.
        let _ = std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("bhserve-admin {}\n", env!("CARGO_PKG_VERSION")));
        std::process::exit(0);
    }
    std::process::exit(run(&args));
}

#[cfg(windows)]
fn run(args: &[String]) -> i32 {
    use bhserve_admin::tasks::{parse, System, UNKNOWN};
    parse(System::this(), args).map_or(UNKNOWN, |tasks| windows::run(&tasks))
}

#[cfg(unix)]
fn run(args: &[String]) -> i32 {
    use bhserve_admin::tasks::{parse, System, PORTS_REFUSED, UNKNOWN};
    use system::{error, lock, Failed, Who};
    let refuse = |why: &str| {
        error(why);
        1
    };
    // SAFETY: they take numbers and can't fail. Files are for all to read, for root to write.
    let root = unsafe {
        libc::umask(0o022);
        libc::signal(libc::SIGCHLD, libc::SIG_DFL);
        libc::geteuid() == 0
    };
    if let Some((word @ ("as-user" | "_as-user"), rest)) = args.split_first().map(|(w, r)| (w.as_str(), r)) {
        return if root { as_user::run(word, rest) } else { refuse("as-user needs the administrator") };
    }
    let tasks = match parse(System::this(), args) {
        Ok(t) => t,
        Err(why) => {
            error(&why);
            return UNKNOWN;
        }
    };
    if !root {
        return refuse("this needs the administrator — BHServe asks for it by itself");
    }
    let who = match Who::find() {
        Ok(w) => w,
        Err(why) => return refuse(&why),
    };
    // One at a time: two of them would write the same files.
    let _one = match lock() {
        Ok(f) => f,
        Err(why) => return refuse(&why),
    };
    let several = tasks.len() > 1;
    let mut code = 0;
    for (i, task) in tasks.iter().enumerate() {
        if several {
            println!("@@task {} run", i + 1);
        }
        let done = this::one(&who, task);
        if several {
            println!("@@task {} {}", i + 1, if done.is_ok() { "ok" } else { "fail" });
        }
        // The first reason counts.
        code = match done {
            Err(Failed::PortsRefused) if code == 0 => PORTS_REFUSED,
            Err(_) if code == 0 => 1,
            _ => code,
        };
    }
    code
}
