//! `sudo bhserve …`, a boot unit of an older version, an app that was open during an update: they start the engine as root,
//! for somebody else. This starts it again as that user, and does the tasks it asks for meanwhile.
//!
//! macOS: programs of a user belong to the user's session, which only root can enter. So there it goes through
//! `launchctl asuser`, which starts this program once more (`_as-user`), and that one becomes the user.

use crate::system::{error, Who};
use bhserve_admin::{ask, tasks};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn run(word: &str, words: &[String]) -> i32 {
    // A boot unit says it in a third way. Root wrote it.
    let named = ["SUDO_UID", "PKEXEC_UID"].iter().any(|n| std::env::var_os(n).is_some());
    let who = match std::env::var("BHSERVE_OWNER_UID").ok().filter(|_| !named && cfg!(target_os = "linux")).map(|u| u.parse::<u32>()) {
        Some(Ok(uid)) => Who::of(uid),
        Some(Err(_)) => Err("it is not clear for whom this is".into()),
        None => Who::find(),
    };
    let done = who.and_then(|who| {
        if who.uid == 0 {
            return Err("as-user: there is no other user".into());
        }
        let engine = engine()?;
        if word == "_as-user" { Err(become_it(&who, &engine, words)) } else { start(&who, &engine, words) }
    });
    done.unwrap_or_else(|why| {
        error(&why);
        1
    })
}

/// The script beside this program: `engine/bhserve`. From here on it is the user's own business which one runs. The Mac's
/// installer says where it is: it uses its own copy of this program, which nobody else could have changed.
fn engine() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("BHSERVE_ENGINE").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file()) {
        return Ok(p);
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = me.parent().unwrap_or(Path::new("/"));
    let found = [folder.join("engine/bhserve"), folder.join("bhserve")].into_iter().find(|p| p.is_file());
    found.ok_or_else(|| format!("BHServe's engine is not in {}", folder.display()))
}

fn for_the_user(c: &mut Command, who: &Who) {
    for gone in ["SUDO_UID", "SUDO_GID", "SUDO_USER", "SUDO_COMMAND", "SUDO_HOME", "PKEXEC_UID", "BASH_ENV", "ENV", "MAIL"] {
        c.env_remove(gone);
    }
    c.env("HOME", &who.home).env("USER", &who.name).env("LOGNAME", &who.name).current_dir(if who.home.is_dir() { who.home.as_path() } else { Path::new("/") });
    if cfg!(target_os = "linux") {
        let session = format!("/run/user/{}", who.uid);
        if Path::new(&session).is_dir() {
            c.env("XDG_RUNTIME_DIR", session);
        } else {
            c.env_remove("XDG_RUNTIME_DIR");
        }
    }
}

#[cfg(target_os = "linux")]
fn command(who: &Who, engine: &Path, words: &[String]) -> Result<Command, String> {
    let mut c = Command::new("/bin/bash");
    c.arg(engine).args(words);
    for_the_user(&mut c, who);
    crate::system::become_user(&mut c, who, &[]);
    Ok(c)
}
#[cfg(target_os = "linux")]
fn become_it(_: &Who, _: &Path, _: &[String]) -> String {
    "not a word of this system".into()
}

#[cfg(target_os = "macos")]
fn command(who: &Who, _: &Path, words: &[String]) -> Result<Command, String> {
    let mut c = Command::new("/bin/launchctl");
    c.args(["asuser", &who.uid.to_string()]).arg(std::env::current_exe().map_err(|e| e.to_string())?).arg("_as-user").args(words);
    // The next one asks again who it is; sudo's word is still there, or the same person still sits at the screen.
    Ok(c)
}
#[cfg(target_os = "macos")]
fn become_it(who: &Who, engine: &Path, words: &[String]) -> String {
    use std::os::unix::process::CommandExt;
    if let Err(e) = crate::system::become_now(who) {
        return format!("can't become {}: {e}", who.name);
    }
    let mut c = Command::new("/bin/bash");
    c.arg(engine).args(words);
    for_the_user(&mut c, who);
    format!("the engine can't be started: {}", c.exec())
}

fn start(who: &Who, engine: &Path, words: &[String]) -> Result<i32, String> {
    let mut c = command(who, engine, words)?;
    let ours = ask::give(&mut c).map_err(|e| format!("as-user: {e}"))?;
    let mut child = c.spawn().map_err(|e| format!("the engine can't be started: {e}"))?;
    drop(c);
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let uid = who.uid.to_string();
    let code = std::thread::scope(|t| {
        t.spawn(|| {
            ask::serve(&ours, &mut |words| {
                tasks::parse(tasks::System::this(), words)?;
                // A new one for every question, that knows only this.
                let mut c = Command::new(&me);
                c.args(words).env_clear().env("SUDO_UID", &uid).current_dir("/");
                Ok(c)
            });
        });
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        // Servers it started can live on; nobody answers them any more.
        let _ = ours.shutdown(std::net::Shutdown::Both);
        code
    });
    Ok(code)
}
