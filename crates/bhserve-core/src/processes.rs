//! Which programs run, and are they ours? The whole list is asked once per snapshot, not once per question.
//! `ps` because it also shows the command line of programs that run as root (macOS hides it from us otherwise).

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::SystemTime;

struct Process {
    age: u64,
    /// When it started, as text (macOS: what `ps` prints, Linux: ticks since the boot).
    birth: String,
    command: String,
}

pub struct Processes(HashMap<u32, Process>);

/// A system program from its usual place, whatever PATH says; no input, English output.
pub fn system(name: &str) -> Command {
    let dirs = ["/bin", "/usr/bin", "/usr/sbin", "/sbin"];
    let path = dirs.iter().map(|d| Path::new(d).join(name)).find(|p| p.is_file());
    let mut c = Command::new(path.unwrap_or_else(|| name.into()));
    c.stdin(Stdio::null()).env("LC_ALL", "C");
    c
}
/// What it prints, also when it reports a failure (`systemctl is-active` does for a stopped service).
pub fn output_of(name: &str, args: &[&str]) -> String {
    system(name).args(args).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}
pub fn succeeds(name: &str, args: &[&str]) -> bool {
    system(name).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

impl Processes {
    pub fn now() -> Processes {
        Processes::parse(&output_of("ps", &["axww", "-o", "pid=", "-o", "etime=", "-o", "lstart=", "-o", "command="]))
    }

    fn parse(list: &str) -> Processes {
        Processes(list.lines().filter_map(line).collect())
    }

    fn of_file(&self, pid_file: &Path) -> Option<(u32, &Process)> {
        let pid = std::fs::read_to_string(pid_file).ok()?.trim().parse().ok()?;
        Some((pid, self.0.get(&pid)?))
    }

    /// Is the server of this pid file running, and is it ours? Its command line names `text`. After a restart of the
    /// computer another program can have the number in the file.
    pub fn server(&self, pid_file: &Path, text: &str) -> bool {
        self.of_file(pid_file).is_some_and(|(_, p)| p.command.contains(text))
    }

    /// The same for an app of the user, whose command line can be anything: its start time was written down.
    pub fn app(&self, pid_file: &Path) -> bool {
        let Some((pid, p)) = self.of_file(pid_file) else { return false };
        let mut mark = pid_file.as_os_str().to_owned();
        mark.push(".at");
        if let Ok(mark) = std::fs::read_to_string(&mark) {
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
        assert_eq!(seconds("2-01:00:05"), 2 * 86_400 + 3605);
    }

    #[test]
    fn a_reused_number_is_not_ours() {
        let d = std::env::temp_dir().join(format!("bhserve-pid-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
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
    fn this_very_process_is_in_the_list() {
        assert!(Processes::now().0.contains_key(&std::process::id()));
    }
}
