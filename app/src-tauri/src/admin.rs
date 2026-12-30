//! Asks the user for the administrator. Only one program of ours runs as administrator, `bhserve-admin`, and only for the
//! tasks of its fixed list (docs/PHASE2-RUST-ENGINE.md). The engine runs as the user, gets a connection to us, and asks
//! through it. The page has no way to ask.

use bhserve_admin::{ask, tasks};
use std::io::Read;
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Run the engine. While it runs, its questions are answered.
pub fn run(engine: &Path, c: &mut Command) -> std::io::Result<Output> {
    let ours = ask::give(c)?;
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (to, engine) = (ours.try_clone()?, engine.to_path_buf());
    std::thread::spawn(move || ask::serve(&to, &mut |words| command(&engine, words)));
    let mut out = Output { status: Default::default(), stdout: Vec::new(), stderr: Vec::new() };
    std::thread::scope(|t| {
        if let Some(mut from) = child.stderr.take() {
            let to = &mut out.stderr;
            t.spawn(move || from.read_to_end(to));
        }
        if let Some(mut from) = child.stdout.take() {
            let _ = from.read_to_end(&mut out.stdout);
        }
    });
    out.status = child.wait()?;
    // Nobody is left who could ask.
    let _ = ours.shutdown(Shutdown::Both);
    Ok(out)
}

/// On Linux it lies one folder up (/usr/lib/bhserve), on macOS beside the engine in the app.
fn program(engine: &Path) -> Result<PathBuf, String> {
    let beside = engine.parent().ok_or("the engine has no folder")?;
    let folder = if cfg!(target_os = "linux") { beside.parent().unwrap_or(beside) } else { beside };
    let program = folder.join("bhserve-admin");
    if !program.is_file() {
        return Err(format!("BHServe's program for administrator tasks is missing: {} — reinstall BHServe", program.display()));
    }
    ask::may_be_run_as_root(&program)?;
    Ok(program)
}

/// The program for these tasks, and the way this system asks for the password.
pub fn command(engine: &Path, words: &[String]) -> Result<Command, String> {
    // Nobody types a password for something that would be refused.
    tasks::parse(tasks::System::this(), words)?;
    let program = program(engine)?;
    if cfg!(target_os = "macos") {
        return Ok(mac_window(&program, words));
    }
    let mut c = if is_root() {
        Command::new(program)
    } else if Command::new("sudo").args(["-n", "true"]).output().is_ok_and(|o| o.status.success()) {
        // Where sudo needs no password (WSL, or a rule of the user) no window is needed, and WSL has none.
        let mut c = Command::new("sudo");
        c.arg("-n").arg(program);
        c
    } else {
        // Our package has a rule for exactly this program: its own text, and one password is enough for some minutes.
        let mut c = Command::new("pkexec");
        c.arg(program);
        c
    };
    c.args(words);
    Ok(c)
}

/// macOS gives back what was printed only at the end, and no exit code: that is on the last line. Closing the window is
/// 126, as with pkexec.
const WINDOW: &str = r#"
said="$(/usr/bin/osascript -e "$1" 2>&1)" || case "$said" in *"(-128)"*) exit 126 ;; *) printf '%s\n' "$said" >&2; exit 1 ;; esac
code="${said##*@@code }"
printf '%s' "${said%@@code *}"
exit "$code"
"#;

fn mac_window(program: &Path, words: &[String]) -> Command {
    let line: Vec<String> = std::iter::once(program.to_string_lossy().into_owned()).chain(words.iter().cloned()).map(|w| crate::engine::sh_quote(&w)).collect();
    let script = format!(
        "do shell script \"{}\" with prompt \"BHServe needs your permission.\" with administrator privileges without altering line endings",
        crate::engine::as_escape(&format!("{} 2>&1; echo \"@@code $?\"", line.join(" ")))
    );
    let mut c = Command::new("/bin/sh");
    c.args(["-c", WINDOW, "sh", &script]);
    c
}

/// A BHServe that belongs to root itself. /proc/self is owned by who we are (std has no other way to ask).
fn is_root() -> bool {
    std::fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tasks_of_the_list_get_a_window() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for bad in [&["sh", "-c", "id"][..], &[], &["as-user", "start"], &["ports", "on", "80; id", "443"], &["ports", "off", "+", "rm"]] {
            assert!(command(Path::new("/nonexistent/engine/bhserve"), &words(bad)).is_err_and(|e| !e.contains("missing")), "{bad:?}");
        }
        assert!(command(Path::new("/nonexistent/engine/bhserve"), &words(&["ports", "off"])).is_err_and(|e| e.contains("missing")));
    }

    /// What the window gives back becomes output and exit code again.
    #[test]
    fn the_answer_of_the_window() {
        let folder = std::env::temp_dir().join(format!("bhserve-window-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let stand_in = folder.join("osascript");
        std::fs::write(&stand_in, "#!/bin/sh\ncase \"$2\" in no) echo 'execution error: User canceled. (-128)' >&2; exit 1 ;; bad) echo 'syntax' >&2; exit 1 ;; esac\nprintf 'one\\ntwo @@code 9\\n@@code 7\\n'\n").unwrap();
        let window = WINDOW.replace("/usr/bin/osascript", &format!("/bin/sh '{}'", stand_in.display()));
        let ask = |script: &str| {
            let o = Command::new("/bin/sh").args(["-c", &window, "sh", script]).output().unwrap();
            (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
        };
        assert_eq!(ask("yes"), (7, "one\ntwo @@code 9\n".into(), String::new()));
        assert_eq!(ask("no"), (126, String::new(), String::new()));
        assert_eq!(ask("bad"), (1, String::new(), "syntax\n".into()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quotes_reach_the_program() {
        // Without the administrator the same line runs as the user: that is enough to see the quoting.
        let c = mac_window(Path::new("/usr/bin/printf"), &["%s|".into(), "a'b".into(), "\"$HOME\\".into()]);
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().replace(" with administrator privileges", "")).collect();
        let o = Command::new("/bin/sh").args(&args).output().unwrap();
        assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), "a'b|\"$HOME\\|"));
    }
}
