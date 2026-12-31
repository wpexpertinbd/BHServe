//! What a program said, once it has ended.

use std::io::{self, ErrorKind, Read};
use std::process::{Child, Output};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Its last words are in the pipe by then. More can only come from a program it left behind.
const AFTER_ITS_END: Duration = Duration::from_secs(2);

/// Taken: nobody wants more.
type Words = Arc<Mutex<Option<Vec<u8>>>>;

/// As `wait_with_output`, which goes on until nobody has the pipes any more: a script of npm can leave a program behind that
/// keeps them for as long as it runs, and the page would wait with it.
pub fn to_its_end(mut child: Child) -> io::Result<Output> {
    let (out, err) = (collect(child.stdout.take()), collect(child.stderr.take()));
    let status = child.wait()?;
    let end = Instant::now();
    while [&out.1, &err.1].iter().any(|t| t.as_ref().is_some_and(|t| !t.is_finished())) && end.elapsed() < AFTER_ITS_END {
        std::thread::sleep(Duration::from_millis(5));
    }
    let taken = |words: Words| words.lock().ok().and_then(|mut w| w.take()).unwrap_or_default();
    Ok(Output { status, stdout: taken(out.0), stderr: taken(err.0) })
}

/// It reads on after that, or the program left behind would stop at a full pipe.
fn collect(from: Option<impl Read + Send + 'static>) -> (Words, Option<JoinHandle<()>>) {
    let words: Words = Arc::new(Mutex::new(Some(Vec::new())));
    let to = words.clone();
    let thread = from.map(|mut from| {
        std::thread::spawn(move || {
            let mut part = [0u8; 8192];
            loop {
                match from.read(&mut part) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        if let Some(all) = to.lock().ok().as_mut().and_then(|w| w.as_mut()) {
                            all.extend_from_slice(part.get(..n).unwrap_or_default());
                        }
                    }
                }
            }
        })
    });
    (words, thread)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn said(script: &str) -> Output {
        let child = Command::new("/bin/sh").args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        to_its_end(child.unwrap()).unwrap()
    }

    #[test]
    fn all_of_it() {
        let out = said("i=0; while [ $i -lt 20000 ]; do echo 0123456789; i=$((i+1)); done; echo bad >&2; exit 3");
        assert_eq!((out.stdout.len(), out.stderr.as_slice(), out.status.code()), (220_000, &b"bad\n"[..], Some(3)));
    }

    #[test]
    fn a_program_left_behind_is_not_waited_for() {
        let start = Instant::now();
        let out = said("echo first; sleep 20 & echo $! >&2");
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
        assert_eq!(out.stdout, b"first\n");
        let left = String::from_utf8_lossy(&out.stderr).trim().to_string();
        assert!(Command::new("kill").arg(left).status().unwrap().success(), "it still ran");
    }
}
