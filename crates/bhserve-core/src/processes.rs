//! Which programs run, and are they ours? The whole list is asked once per snapshot, not once per question.
//! `ps` because it also shows the command line of programs that run as root (macOS hides it from us otherwise).

use crate::files;
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

struct Process {
    age: u64,
    /// When it started, as text (macOS: what `ps` prints, Linux: ticks since the boot).
    birth: String,
    command: String,
}

pub struct Processes(HashMap<u32, Process>);

/// The folder of `engine/tests/commands.sh`, with stand-ins for the packages and for what asks after them. Only a build
/// for development looks for it: a release never does.
pub fn test_folder() -> Option<std::path::PathBuf> {
    if cfg!(debug_assertions) { std::env::var_os("BHSERVE_TEST_PREFIX").map(Into::into) } else { None }
}

/// A system program from its usual place, whatever PATH says; no input, English output.
pub fn system(name: &str) -> Command {
    let dirs = ["/bin", "/usr/bin", "/usr/sbin", "/sbin"];
    let stand_in = test_folder().map(|t| t.join("fake").join(name)).filter(|p| p.is_file());
    let path = stand_in.or_else(|| dirs.iter().map(|d| Path::new(d).join(name)).find(|p| p.is_file()));
    let mut c = Command::new(path.unwrap_or_else(|| name.into()));
    c.stdin(Stdio::null()).env("LC_ALL", "C");
    c
}
/// What it prints, also when it reports a failure (`systemctl is-active` does for a stopped service).
pub fn output_of(name: &str, args: &[&str]) -> String {
    let mut c = system(name);
    c.args(args).stderr(Stdio::null());
    all_output(c).0
}
pub fn succeeds(name: &str, args: &[&str]) -> bool {
    let mut c = system(name);
    c.args(args).stderr(Stdio::null());
    all_output(c).1
}

/// Everything a program prints, and whether it was content. After 10 seconds it is ended: a system service that does not
/// answer must not hold up the app.
pub fn all_output(cmd: Command) -> (String, bool) {
    ask(cmd, Duration::from_secs(10), Listen::ToEnd, everything)
}
pub fn everything(mut r: Box<dyn Read>) -> String {
    let mut v = Vec::new();
    let _ = r.read_to_end(&mut v);
    String::from_utf8_lossy(&v).into_owned()
}

/// How much of a program's words are wanted.
#[derive(Clone, Copy, PartialEq)]
pub enum Listen {
    /// Until the reader has enough; the program is ended then. Errors are read too.
    Enough,
    /// Its output, until it ends by itself.
    ToEnd,
    /// The same, with its errors.
    ToEndWithErrors,
}

/// Start a program and give its output to `reader`. It is ended, with everything it started itself, when the time is up.
/// Its input is empty. (output, it ended by itself without an error)
pub fn ask(mut cmd: Command, limit: Duration, listen: Listen, reader: impl FnOnce(Box<dyn Read>) -> String + Send + 'static) -> (String, bool) {
    const MOST: u64 = 16 * 1024 * 1024;
    let to_end = listen != Listen::Enough;
    let until = Instant::now() + limit;
    let run = || -> std::io::Result<(String, bool)> {
        let (from, to) = std::io::pipe()?;
        // Its own group: then ending it reaches the programs it started, which would keep the pipe open.
        if listen != Listen::ToEnd {
            cmd.stderr(to.try_clone()?);
        }
        cmd.stdin(Stdio::null()).stdout(to).process_group(0);
        let mut child = cmd.spawn()?;
        drop(cmd); // it holds the other end of the pipe: reading would never end
        let (tx, rx) = mpsc::channel();
        let reading = std::thread::Builder::new().spawn(move || {
            let _ = tx.send(reader(Box::new(from.take(MOST))));
        });
        let text = reading.ok().and_then(|_| rx.recv_timeout(limit).ok());
        let mut state = None;
        while to_end && text.is_some() && state.is_none() && Instant::now() < until {
            state = child.try_wait()?;
            if state.is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        if state.is_none() {
            // SAFETY: plain numbers. The child has not been waited for, so the number is still its own.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.wait();
        }
        Ok((text.unwrap_or_default(), state.is_some_and(|s| s.success())))
    };
    run().unwrap_or_default()
}

impl Processes {
    pub fn now() -> Processes {
        Processes::parse(&output_of("ps", &["axww", "-o", "pid=", "-o", "etime=", "-o", "lstart=", "-o", "command="]))
    }

    fn parse(list: &str) -> Processes {
        Processes(list.lines().filter_map(line).collect())
    }

    fn of_file(&self, pid_file: &Path) -> Option<(u32, &Process)> {
        let pid = files::text(pid_file)?.trim().parse().ok()?;
        Some((pid, self.0.get(&pid)?))
    }

    /// Is the server of this pid file running, and is it ours? Its command line names `text`. After a restart of the
    /// computer another program can have the number in the file.
    pub fn server(&self, pid_file: &Path, text: &str) -> bool {
        self.of_file(pid_file).is_some_and(|(_, p)| p.command.contains(text))
    }

    /// Every process whose command line begins like this and has this file in it, whole (not `nginx.conf.old`).
    pub fn all_with(&self, start: &str, file: &str) -> Vec<u32> {
        let named = |c: &str| c.match_indices(&format!(" {file}")).any(|(i, f)| c.get(i + f.len()..).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')));
        self.0.iter().filter(|(_, p)| p.command.starts_with(start) && named(&p.command)).map(|(pid, _)| *pid).collect()
    }

    /// The same for an app of the user, whose command line can be anything: its start time was written down.
    pub fn app(&self, pid_file: &Path) -> bool {
        let Some((pid, p)) = self.of_file(pid_file) else { return false };
        let mut mark = pid_file.as_os_str().to_owned();
        mark.push(".at");
        if let Some(mark) = files::text(&mark) {
            let birth = ticks(pid).unwrap_or_else(|| p.birth.clone());
            return words(&mark) == words(&birth);
        }
        // Started by 2.0.2 or older. It began before its pid file was written, so a process younger than the file
        // only got the same number.
        let written = std::fs::metadata(pid_file).and_then(|m| m.modified()).ok();
        let file_age = written.and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or_default().as_secs();
        p.age + 2 >= file_age
    }
}

/// "  720 01-02:03:04 Mon Dec 28 19:49:04 2026     /opt/x --flag"
fn line(l: &str) -> Option<(u32, Process)> {
    let mut rest = l;
    let mut next = || {
        let (word, tail) = rest.trim_start().split_once(' ')?;
        rest = tail;
        Some(word)
    };
    let pid = next()?.parse().ok()?;
    let age = seconds(next()?);
    let birth = [next()?, next()?, next()?, next()?, next()?].join(" ");
    Some((pid, Process { age, birth, command: rest.trim_start().to_string() }))
}

/// "[[days-]hours:]minutes:seconds"
fn seconds(t: &str) -> u64 {
    let (days, time) = t.split_once('-').unwrap_or(("0", t));
    let time = time.split(':').fold(0, |s: u64, p| s.saturating_mul(60).saturating_add(p.parse().unwrap_or(0)));
    days.parse::<u64>().unwrap_or(0).saturating_mul(86_400).saturating_add(time)
}

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

/// Linux: the exact start, field 22 of /proc/<pid>/stat. The name in field 2 can hold spaces and brackets.
fn ticks(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.split(' ').nth(19).map(str::to_string)
}

/// When a process started, exactly as the old engine writes it down (`proc_birth`). Empty: it is not there.
pub fn birth_text(pid: u32) -> String {
    ticks(pid).map_or_else(|| output_of("ps", &["-o", "lstart=", "-p", &pid.to_string()]), |t| t + "\n")
}
/// A process and everything it started, and what that started.
pub fn children(pid: u32) -> Vec<u32> {
    let list = output_of("ps", &["ax", "-o", "pid=", "-o", "ppid="]);
    let pairs: Vec<(u32, u32)> = list.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?))
    }).collect();
    let mut all = vec![pid];
    let mut at = 0;
    while let Some(parent) = all.get(at).copied() {
        all.extend(pairs.iter().filter(|(c, p)| *p == parent && c != p).map(|(c, _)| *c).filter(|c| !all.contains(c)).collect::<Vec<_>>());
        at += 1;
    }
    all
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const LIST: &str = "    1 01:41:22 Mon Dec 28 19:49:04 2026     /sbin/launchd\n  720    05:09 Mon Dec  8 21:00:00 2026     nginx: master process /x/nginx -c /h/.bhserve/nginx/nginx.conf\nbroken\n";

    #[test]
    fn the_list_is_read() {
        let p = Processes::parse(LIST);
        assert_eq!(p.0.len(), 2);
        let n = p.0.get(&720).unwrap();
        assert_eq!((n.age, n.birth.as_str()), (309, "Mon Dec 8 21:00:00 2026"));
        assert!(n.command.starts_with("nginx: master"));
        assert_eq!(p.all_with("nginx: master", "/h/.bhserve/nginx/nginx.conf"), [720]);
        assert!(p.all_with("nginx: master", "/h/.bhserve/nginx/nginx").is_empty() && p.all_with("httpd", "/h/.bhserve/nginx/nginx.conf").is_empty());
        assert_eq!(seconds("2-01:00:05"), 2 * 86_400 + 3605);
    }

    #[test]
    fn a_reused_number_is_not_ours() {
        let d = std::env::temp_dir().join(format!("bhserve-pid-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        let f = d.join("a.pid");
        let p = Processes::parse(LIST);
        std::fs::write(&f, "720\n").unwrap();
        assert!(p.server(&f, "/h/.bhserve/"));
        assert!(!p.server(&f, "/other/.bhserve/"));
        assert!(p.app(&f), "older than its file");
        std::fs::write(d.join("a.pid.at"), "Mon Dec  8 21:00:00 2026    \n").unwrap();
        assert_eq!(p.app(&f), ticks(720).is_none(), "macOS: the time fits; Linux compares ticks");
        std::fs::write(d.join("a.pid.at"), "Mon Dec  8 21:00:01 2026\n").unwrap();
        assert!(!p.app(&f));
        for bad in ["", "abc", "999999", "-1"] {
            std::fs::write(&f, bad).unwrap();
            assert!(!p.server(&f, "") && !p.app(&f), "{bad}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_program_is_ended_with_its_children() {
        let start = Instant::now();
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "sleep 47 & echo hi >&2; wait"]);
        assert_eq!(ask(c, Duration::from_millis(500), Listen::Enough, |mut r| { let mut b = [0; 2]; let _ = r.read_exact(&mut b); String::from_utf8_lossy(&b).into() }), ("hi".into(), false));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!Processes::now().0.values().any(|p| p.command == "sleep 47"));
        assert!(succeeds("sh", &["-c", "exit 0"]) && !succeeds("sh", &["-c", "exit 3"]) && !succeeds("no-such-program", &[]));
        assert_eq!(output_of("sh", &["-c", "echo a; exit 3"]), "a\n");
    }

    #[test]
    fn this_very_process_is_in_the_list() {
        assert!(Processes::now().0.contains_key(&std::process::id()));
    }
}
