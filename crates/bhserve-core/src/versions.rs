//! The versions of the installed programs. Asking a program starts it, so the answer is kept until its file changes;
//! before, every status call started 20 programs (and Mailpit asked GitHub for its newest release each time).

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// The real file, when it was changed, its size: an update changes at least one of them.
type Stamp = (PathBuf, Option<SystemTime>, u64);
static KNOWN: Mutex<Option<HashMap<Stamp, String>>> = Mutex::new(None);

fn stamp(bin: &Path) -> Option<Stamp> {
    let real = bin.canonicalize().ok()?;
    let m = real.metadata().ok()?;
    Some((real, m.modified().ok(), m.len()))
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
    let Some(stamp) = stamp(bin) else { return String::new() };
    if let Some(v) = known(|k| k.get(&stamp).cloned()) {
        return v;
    }
    let v = ask(bin);
    // Not kept: a program that can't start because a library is missing. Repairing that does not change its file.
    let missing = ["dyld", "Library not loaded", "shared librar"].iter().any(|m| v.contains(m));
    if !missing && v.contains(|c: char| c.is_ascii_digit()) {
        known(|k| k.insert(stamp, v.clone()));
    }
    v
}

fn ask(bin: &Path) -> String {
    let path = bin.to_string_lossy();
    let name = bin.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Apache takes `--version` as "start the server", and Mailpit's `-v` starts it too: these two are only asked in
    // their own way. nginx knows only `-v`.
    let ways: &[&str] = match name.as_str() {
        "httpd" | "apache2" | "nginx" => &["-v"],
        "mailpit" => &["version"],
        "lswsctrl" => return openlitespeed(),
        _ => &["--version", "-v", "version", "-version"],
    };
    let mut out = String::new();
    for way in ways {
        out = first_line(bin, way, if name == "apache2" { |l| l.to_lowercase().contains("apache/") } else { useful });
        if !bad(&out) {
            break;
        }
    }
    // MariaDB 13 starts its line with the full path of the program, which would fill the whole text.
    if let Some(rest) = out.strip_prefix(&*path) {
        out = format!("{name}{rest}");
    }
    out.chars().take(46).collect()
}

fn openlitespeed() -> String {
    let v = std::fs::read_to_string("/usr/local/lsws/VERSION").unwrap_or_default();
    match v.lines().next().unwrap_or_default() {
        "" => first_line(Path::new("/usr/local/lsws/bin/lshttpd"), "-v", |l| l.contains("LiteSpeed/")),
        v => format!("OpenLiteSpeed {v}"),
    }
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
fn first_line(bin: &Path, arg: &str, wanted: fn(&str) -> bool) -> String {
    let run = || -> std::io::Result<String> {
        let (reader, writer) = std::io::pipe()?;
        let mut cmd = Command::new(bin);
        cmd.arg(arg).stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer);
        let mut child = cmd.spawn()?;
        drop(cmd); // it holds the other end of the pipe: reading would never end
        let (tx, rx) = mpsc::channel();
        let reading = std::thread::Builder::new().spawn(move || {
            let mut r = BufReader::new(reader);
            let mut line = Vec::new();
            while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let l = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
                if wanted(&l) {
                    let _ = tx.send(l);
                    return;
                }
                line.clear();
            }
        });
        let line = reading.ok().and_then(|_| rx.recv_timeout(Duration::from_secs(5)).ok()).unwrap_or_default();
        let _ = child.kill();
        let _ = child.wait();
        Ok(line)
    };
    run().unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(dir: &Path, name: &str, script: &str) -> PathBuf {
        let f = dir.join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f
    }

    #[test]
    fn versions_are_found_and_kept() {
        let d = std::env::temp_dir().join(format!("bhserve-ver-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ask1 = |name: &str, script: &str| of(&[program(&d, name, script)]).remove(0);

        assert_eq!(ask1("php", "echo 'PHP Deprecated: x' >&2; echo; echo 'PHP 8.5.1 (cli)'; echo more"), "PHP 8.5.1 (cli)");
        assert_eq!(ask1("fnm", "[ \"$1\" = version ] && echo 'fnm 1.38' || echo 'Error: what?' >&2"), "fnm 1.38");
        assert_eq!(ask1("nginx", "[ \"$1\" = -v ] && echo 'nginx version: nginx/1.31' >&2 || echo wrong 1"), "nginx version: nginx/1.31");
        assert_eq!(ask1("mailpit", "[ \"$1\" = version ] || touch \"$0.started\"; echo v1.35"), "v1.35");
        assert_eq!(ask1("apache2", "echo 'AH00558: apache2: x' >&2; echo 'Server version: Apache/2.4.58'"), "Server version: Apache/2.4.58");
        let maria = program(&d, "mariadb", "echo \"$0 from 13.0.2-MariaDB, client 15.2 for osx10.21 (arm64) using readline\"");
        assert_eq!(of(&[maria]).remove(0), "mariadb from 13.0.2-MariaDB, client 15.2 for o");
        assert_eq!(ask1("silent", "exit 1"), "");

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
        std::fs::create_dir_all(&d).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(first_line(&program(&d, "x", "echo 'v 1'; exec sleep 60"), "-v", useful), "v 1");
        assert!(t.elapsed().as_secs() < 5);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
