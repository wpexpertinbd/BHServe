//! The versions of the installed programs. Asking a program starts it, so the answer is kept until its file changes;
//! before, every status call started 20 programs (and Mailpit asked GitHub for its newest release each time).

use crate::files;
use crate::processes::{ask, Listen};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// The real file, its size, when its content and when anything about it changed. A copy that keeps the old date still
/// gets a new last time.
type Stamp = (PathBuf, u64, Option<SystemTime>, i64, i64);
static KNOWN: Mutex<Option<HashMap<Stamp, String>>> = Mutex::new(None);

fn stamp(bin: &Path) -> Option<Stamp> {
    let real = bin.canonicalize().ok()?;
    let m = real.metadata().ok()?;
    Some((real, m.len(), m.modified().ok(), m.ctime(), m.ctime_nsec()))
}
fn known<T>(f: impl FnOnce(&mut HashMap<Stamp, String>) -> T) -> T {
    f(KNOWN.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new))
}

/// The version text of each program, all asked at the same time.
pub fn of(bins: &[PathBuf]) -> Vec<String> {
    std::thread::scope(|s| {
        let asked: Vec<_> = bins.iter().map(|b| (b, std::thread::Builder::new().spawn_scoped(s, move || of_one(b)))).collect();
        asked.into_iter().map(|(b, t)| t.map_or_else(|_| of_one(b), |t| t.join().unwrap_or_default())).collect()
    })
}

fn of_one(bin: &Path) -> String {
    if bin.ends_with("lswsctrl") {
        // OpenLiteSpeed: that is only its control script.
        let v = files::text("/usr/local/lsws/VERSION").unwrap_or_default();
        return match v.lines().next().unwrap_or_default() {
            "" => of_one(Path::new("/usr/local/lsws/bin/lshttpd")),
            v => format!("OpenLiteSpeed {v}"),
        };
    }
    let Some(stamp) = stamp(bin) else { return String::new() };
    if let Some(v) = known(|k| k.get(&stamp).cloned()) {
        return v;
    }
    let v = if other_processor(bin) { String::new() } else { version(bin) };
    // Not kept: a program that can't start because a library is missing. Repairing that does not change its file.
    let missing = ["dyld", "Library not loaded", "shared librar"].iter().any(|m| v.contains(m));
    if !missing && !bad(&v) && v.contains(|c: char| c.is_ascii_digit()) {
        known(|k| {
            k.retain(|old, _| old.0 != stamp.0);
            k.insert(stamp, v.clone())
        });
    }
    v
}

/// A Linux program for another processor. The system would give it to a shell, whose complaint is no version.
fn other_processor(bin: &Path) -> bool {
    // the mark of such a file, and at 18 the processor
    let head = |p: &Path| {
        let mut b = [0; 20];
        files::open(p).and_then(|mut f| f.read_exact(&mut b)).ok().filter(|()| b.starts_with(b"\x7fELF"))?;
        b.get(18..).map(<[u8]>::to_vec)
    };
    head(bin).is_some_and(|its| std::env::current_exe().ok().and_then(|me| head(&me)) != Some(its))
}

fn version(bin: &Path) -> String {
    let path = bin.to_string_lossy();
    let name = bin.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Only what is known to print the version: Apache takes `--version` as "start the server", and `-v` starts Mailpit,
    // MongoDB and Memcached.
    let mut out = match name.as_str() {
        "httpd" | "nginx" => first_line(bin, &["-v"], useful),
        "apache2" => first_line(bin, &["-v"], |l| l.to_lowercase().contains("apache/")),
        "lshttpd" => first_line(bin, &["-v"], |l| l.contains("LiteSpeed/")),
        "mailpit" => {
            // It asks GitHub for its newest release otherwise. Before 1.27.6 it did not know the option.
            let v = first_line(bin, &["version", "--no-release-check"], useful);
            if v.contains("unknown flag") { first_line(bin, &["version"], useful) } else { v }
        }
        _ => first_line(bin, &["--version"], useful),
    };
    // MariaDB 13 starts its line with the full path of the program, which would fill the whole text.
    if let Some(rest) = out.strip_prefix(&*path) {
        out = format!("{name}{rest}");
    }
    out.chars().take(46).collect()
}

/// PHP prints warnings about its settings before the version.
fn useful(l: &str) -> bool {
    let l2 = l.strip_prefix("PHP ").unwrap_or(l);
    !l.trim().is_empty() && !["Deprecated:", "Warning:", "Notice:"].iter().any(|w| l2.starts_with(w))
}

/// Not a version: nothing, an error, or a log line of a server.
fn bad(l: &str) -> bool {
    const SIGNS: [&str; 9] =
        ["invalid", "unknown", "Error:", "level=", "AH00558", "AH00111", "[core:warn]", "already running", "cannot cre"];
    l.is_empty() || ["time=", "[", "Usage:"].iter().any(|s| l.starts_with(s)) || SIGNS.iter().any(|s| l.contains(s))
}

/// The first line that `wanted` accepts, from both outputs. The program is ended after it, or after 5 seconds.
fn first_line(bin: &Path, args: &[&str], wanted: fn(&str) -> bool) -> String {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let read = move |r: Box<dyn Read>| {
        let mut r = BufReader::new(r.take(256 * 1024));
        let mut line = Vec::new();
        while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let l = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
            if wanted(&l) {
                return l;
            }
            line.clear();
        }
        String::new()
    };
    ask(cmd, Duration::from_secs(5), Listen::Enough, read).0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(dir: &Path, name: &str, script: &str) -> PathBuf {
        // Put there by another program: a test next to this one that starts something would hold a file written here open for
        // a moment, and Linux starts no program that is open for writing.
        let (f, new) = (dir.join(name), dir.join("new"));
        std::fs::write(&new, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Command::new("cp").args([&new, &f]).status().unwrap().success());
        f
    }

    #[test]
    fn versions_are_found_and_kept() {
        let d = std::env::temp_dir().join(format!("bhserve-ver-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        let ask1 = |name: &str, script: &str| of(&[program(&d, name, script)]).remove(0);

        assert_eq!(ask1("php", "echo 'PHP Deprecated: x' >&2; echo; echo 'PHP 8.5.1 (cli)'; echo more"), "PHP 8.5.1 (cli)");
        assert_eq!(ask1("fnm", "[ \"$1\" = --version ] && echo 'fnm 1.38' || touch \"$0.started\""), "fnm 1.38");
        assert_eq!(ask1("nginx", "[ \"$1\" = -v ] && echo 'nginx version: nginx/1.31' >&2 || echo wrong 1"), "nginx version: nginx/1.31");
        assert_eq!(ask1("mailpit", "[ \"$2\" = --no-release-check ] && echo v1.35"), "v1.35");
        assert_eq!(ask1("mailpit", "[ -n \"$2\" ] && echo 'Error: unknown flag: --no-release-check' || echo v1.20"), "v1.20");
        assert_eq!(ask1("apache2", "echo 'AH00558: apache2: x' >&2; echo 'Server version: Apache/2.4.58'"), "Server version: Apache/2.4.58");
        let maria = program(&d, "mariadb", "echo \"$0 from 13.0.2-MariaDB, client 15.2 for osx10.21 (arm64) using readline\"");
        assert_eq!(of(&[maria]).remove(0), "mariadb from 13.0.2-MariaDB, client 15.2 for o");
        assert_eq!(ask1("silent", "exit 1"), "");
        // for another kind of computer: it can't start, and what a shell says about it is no version
        let foreign = program(&d, "foreign", "");
        std::fs::write(&foreign, b"\x7fELF\x02\x01\x01 not for 1 of us").unwrap();
        assert_eq!(of(&[foreign]).remove(0), "");

        // asked once, until the file changes
        let again = |f: &PathBuf| of(std::slice::from_ref(f));
        let count = |f: &Path| std::fs::read_to_string(f.with_extension("n")).unwrap_or_default().len();
        let c = program(&d, "redis", "printf x >> \"$0.n\"; echo 'Redis 8'");
        assert_eq!((again(&c), again(&c), count(&c)), (vec!["Redis 8".into()], vec!["Redis 8".into()], 1));
        program(&d, "redis", "printf x >> \"$0.n\"; echo 'Redis 8.2'");
        assert_eq!((again(&c), count(&c)), (vec!["Redis 8.2".to_string()], 2));
        // a program that can't start is asked again
        let b = program(&d, "jq", "printf x >> \"$0.n\"; echo 'dyld[1]: Library not loaded: /x1'");
        again(&b);
        again(&b);
        assert_eq!(count(&b), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_program_that_never_answers_is_ended() {
        let d = std::env::temp_dir().join(format!("bhserve-slow-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(first_line(&program(&d, "x", "echo 'v 1'; sleep 61"), &["-v"], useful), "v 1");
        assert!(t.elapsed().as_secs() < 5);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
