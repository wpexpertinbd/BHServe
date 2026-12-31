//! How the engine, which runs as the user, asks for a task: through a connection that whoever started it has given it. On
//! the other end is the app, or this program itself (`as-user`), which starts the task as administrator.
//!
//! What goes over it:
//!   question: how many words, each as length + letters; then the length of an input and the input
//!   answer:   `o` or `e` + length + text for the two outputs, as often as something comes; `x` + the exit code
//!
//! Only the engine and what it starts can reach the connection, and its other end only knows tasks.

use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// The connection's number.
pub const NAME: &str = "BHSERVE_ASK";

const MAX_WORDS: u32 = 20_000;
const MAX_WORD: u32 = 65_536;
const MAX_ALL: usize = 1_500_000;
const MAX_INPUT: u64 = 1_000_000_000;

fn bad(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why.to_string())
}

/// Linux: the package belongs to root. A program that others can change is never started as administrator, no matter who
/// asks for it. (On macOS it is a part of the app, and belongs to who installed that.)
pub fn may_be_run_as_root(program: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    let real = program.canonicalize().map_err(|e| format!("{}: {e}", program.display()))?;
    for p in real.ancestors() {
        let m = p.symlink_metadata().map_err(|e| format!("{}: {e}", p.display()))?;
        if m.uid() != 0 || (m.mode() & 0o022 != 0 && !(m.is_dir() && m.mode() & 0o1000 != 0)) {
            return Err(format!("{} can be changed by others than the administrator, so it is not started as administrator — reinstall BHServe", p.display()));
        }
    }
    Ok(())
}

/// Give the program that is started next a connection; what comes back is our end of it.
pub fn give(c: &mut Command) -> io::Result<UnixStream> {
    let (ours, theirs) = UnixStream::pair()?;
    // A high number: scripts use the low ones themselves.
    // SAFETY: `theirs` is open; the copy is ours alone.
    let copy = unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 30) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else has it.
    let copy = unsafe { OwnedFd::from_raw_fd(copy) };
    pass_on(c, copy.as_raw_fd());
    // It has to stay open until the program is started. It lives as long as the command does.
    let keep = Mutex::new(Some(copy));
    // SAFETY: nothing is done between fork and exec.
    unsafe {
        c.pre_exec(move || {
            let _ = &keep;
            Ok(())
        });
    }
    Ok(ours)
}

/// Let the next program have connection `fd` as well.
pub fn pass_on(c: &mut Command, fd: RawFd) {
    c.env(NAME, fd.to_string());
    // SAFETY: fcntl may be called between fork and exec.
    unsafe {
        c.pre_exec(move || if libc::fcntl(fd, libc::F_SETFD, 0) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
}

/// The number of the connection this program was given. From now on what it starts does not get it by itself: a server it
/// starts has no business with it.
pub fn given() -> Option<RawFd> {
    let fd: RawFd = std::env::var(NAME).ok()?.parse().ok().filter(|n| *n > 2)?;
    // SAFETY: both only ask about a number; a wrong one is an error.
    let good = unsafe {
        let mut s: libc::stat = std::mem::zeroed();
        libc::fstat(fd, &mut s) == 0 && (s.st_mode & libc::S_IFMT) == libc::S_IFSOCK && libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == 0
    };
    good.then_some(fd)
}

/// Ask for tasks and wait for them. What they print appears here; the answer is the exit code.
pub fn ask(fd: RawFd, words: &[String], mut input: Option<std::fs::File>, out: &mut dyn Write, err: &mut dyn Write) -> io::Result<i32> {
    // SAFETY: `given` said that it is open. A copy, so that it stays open for the next question.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else has it.
    let mut s = unsafe { UnixStream::from_raw_fd(copy) };
    // The other end would not read more: said here, before it is half way there.
    if words.len() > MAX_WORDS as usize || words.iter().any(|w| w.len() > MAX_WORD as usize) || words.iter().map(String::len).sum::<usize>() > MAX_ALL {
        return Err(bad("this is too much for one question"));
    }
    let mut q = u32::try_from(words.len()).map_err(|_| bad("too many words"))?.to_be_bytes().to_vec();
    for w in words {
        q.extend(u32::try_from(w.len()).map_err(|_| bad("too long"))?.to_be_bytes());
        q.extend(w.as_bytes());
    }
    let size = match &input {
        Some(f) => f.metadata()?.len(),
        None => 0,
    };
    q.extend(size.to_be_bytes());
    s.write_all(&q)?;
    if let Some(f) = &mut input {
        if io::copy(&mut f.take(size), &mut s)? != size {
            return Err(bad("the file changed while it was read"));
        }
    }
    loop {
        let mut kind = [0];
        s.read_exact(&mut kind)?;
        match kind {
            [b'x'] => return Ok(i32::from_be_bytes(four(&mut s)?)),
            [k @ (b'o' | b'e')] => {
                let text = some(&mut s)?;
                if k == b'o' {
                    out.write_all(&text)?;
                    out.flush()?;
                } else {
                    err.write_all(&text)?;
                }
            }
            _ => return Err(bad("an answer that is none")),
        }
    }
}

/// Answer questions until the other end is closed (or [`UnixStream::shutdown`] is called on this one). `start` makes the
/// program for the words; an error of it is the answer.
pub fn serve(s: &UnixStream, start: &mut dyn FnMut(&[String]) -> Result<Command, String>) {
    let mut all = || -> io::Result<()> {
        while let Some(words) = question(s)? {
            answer(s, &words, start)?;
        }
        Ok(())
    };
    // Whoever asked would wait for ever: others hold this end open too.
    if all().is_err() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

fn question(mut s: &UnixStream) -> io::Result<Option<Vec<String>>> {
    let mut count = [0; 4];
    match s.read_exact(&mut count) {
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        r => r?,
    }
    let count = u32::from_be_bytes(count);
    if count > MAX_WORDS {
        return Err(bad("too many words"));
    }
    let (mut words, mut all) = (Vec::new(), 0);
    for _ in 0..count {
        let word = some(&mut s)?;
        all += word.len();
        if all > MAX_ALL {
            return Err(bad("too long"));
        }
        words.push(String::from_utf8(word).map_err(|_| bad("not text"))?);
    }
    Ok(Some(words))
}

fn answer(mut s: &UnixStream, words: &[String], start: &mut dyn FnMut(&[String]) -> Result<Command, String>) -> io::Result<()> {
    let mut size = [0; 8];
    s.read_exact(&mut size)?;
    let size = u64::from_be_bytes(size);
    if size > MAX_INPUT {
        return Err(bad("too long"));
    }
    let started = start(words).and_then(|mut c| {
        c.stdin(if size > 0 { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        c.spawn().map_err(|e| format!("{} can't be started: {e}", c.get_program().to_string_lossy()))
    });
    let mut child = match started {
        Ok(c) => c,
        Err(why) => {
            io::copy(&mut s.take(size), &mut io::sink())?;
            frame(s, b'e', format!("{why}\n").as_bytes())?;
            return end(s, 127);
        }
    };
    if let Some(mut to) = child.stdin.take() {
        // A program that wants no more of it: the rest still has to be taken off the connection.
        let mut from = s.take(size);
        let _ = io::copy(&mut from, &mut to);
        io::copy(&mut from, &mut io::sink())?;
    }
    let one = Mutex::new(s);
    let relay = |from: Option<Box<dyn Read + Send>>, kind: u8| {
        let Some(mut from) = from else { return };
        let mut part = [0; 8192];
        while let Ok(n @ 1..) = from.read(&mut part) {
            let s = one.lock().unwrap_or_else(|e| e.into_inner());
            if frame(&s, kind, part.get(..n).unwrap_or_default()).is_err() {
                return;
            }
        }
    };
    let (out, err) = (child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|o| Box::new(o) as Box<dyn Read + Send>));
    std::thread::scope(|t| {
        t.spawn(|| relay(err, b'e'));
        relay(out, b'o');
    });
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    end(s, code)
}

fn frame(mut s: &UnixStream, kind: u8, text: &[u8]) -> io::Result<()> {
    let mut all = vec![kind];
    all.extend(u32::try_from(text.len()).unwrap_or(0).to_be_bytes());
    all.extend(text);
    s.write_all(&all)
}
fn end(mut s: &UnixStream, code: i32) -> io::Result<()> {
    let mut all = vec![b'x'];
    all.extend(code.to_be_bytes());
    s.write_all(&all)
}
fn four(s: &mut impl Read) -> io::Result<[u8; 4]> {
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    Ok(n)
}
/// Its length, then itself.
fn some(s: &mut impl Read) -> io::Result<Vec<u8>> {
    let size = u32::from_be_bytes(four(s)?);
    if size > MAX_WORD {
        return Err(bad("too long"));
    }
    let mut all = vec![0; size as usize];
    s.read_exact(&mut all)?;
    Ok(all)
}

/// For tests, and for a caller that has the connection itself.
pub fn number(s: UnixStream) -> RawFd {
    s.into_raw_fd()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(questions: Vec<(Vec<&'static str>, Option<std::fs::File>)>, mut start: impl FnMut(&[String]) -> Result<Command, String> + Send + 'static) -> Vec<(i32, String, String)> {
        let (a, b) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || serve(&b, &mut start));
        let fd = number(a);
        let answers = questions
            .into_iter()
            .map(|(words, input)| {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = ask(fd, &words.into_iter().map(str::to_string).collect::<Vec<_>>(), input, &mut out, &mut err).unwrap();
                (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
            })
            .collect();
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
        server.join().unwrap();
        answers
    }

    #[test]
    fn questions_and_answers() {
        let f = std::env::temp_dir().join(format!("bhserve-ask-{}", std::process::id()));
        std::fs::write(&f, vec![b'z'; 300_000]).unwrap();
        let open = || Some(std::fs::File::open(&f).unwrap());
        let got = talk(vec![(vec!["a b", ""], None), (vec!["no"], open()), (vec!["count"], open()), (vec!["stop"], open()), (vec!["again"], None)], |w| {
            let script = match w.first().map(String::as_str) {
                Some("no") => return Err("not that".into()),
                Some("count") => "wc -c | tr -d ' '",
                Some("stop") => "exec <&-; echo x",
                _ => "echo \"$#:$1\"; echo e >&2; exit 5",
            };
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script, "sh"]).args(w);
            Ok(c)
        });
        std::fs::remove_file(&f).unwrap();
        let want = [(5, "2:a b\n", "e\n"), (127, "", "not that\n"), (0, "300000\n", ""), (0, "x\n", ""), (5, "1:again\n", "e\n")];
        assert_eq!(got.iter().map(|(c, o, e)| (*c, o.as_str(), e.as_str())).collect::<Vec<_>>(), want);
    }

    #[test]
    fn too_much_for_one_question_is_said_before_it_is_sent() {
        let (a, b) = UnixStream::pair().unwrap();
        let fd = number(a);
        for words in [vec!["x".repeat(MAX_WORD as usize + 1)], vec![String::new(); MAX_WORDS as usize + 1], vec!["x".repeat(MAX_WORD as usize); MAX_ALL / MAX_WORD as usize + 1]] {
            assert!(ask(fd, &words, None, &mut Vec::new(), &mut Vec::new()).is_err_and(|e| e.to_string().contains("too much")));
        }
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
        assert_eq!((&b).read(&mut [0; 4]).unwrap(), 0, "nothing was sent");
    }

    /// Only the program it is given to has it, not what that one starts by itself.
    #[test]
    fn a_program_gets_the_connection() {
        // The plain shell of Debian knows numbers up to 9 only.
        let mut c = Command::new("/bin/bash");
        c.args(["-c", "[ -e /dev/fd/$BHSERVE_ASK ] && printf '\\0\\0\\0\\0' >&$BHSERVE_ASK"]);
        let ours = give(&mut c).unwrap();
        let mut child = c.spawn().unwrap();
        let mut got = [9; 4];
        (&ours).read_exact(&mut got).unwrap();
        assert!(child.wait().unwrap().success() && got == [0; 4]);
        drop(c);
        assert_eq!((&ours).read(&mut got).unwrap(), 0, "nobody else has the other end");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_program_of_root() {
        assert_eq!(may_be_run_as_root(Path::new("/bin/sh")), Ok(()));
        let f = std::env::temp_dir().join(format!("bhserve-mine-{}", std::process::id()));
        std::fs::write(&f, "").unwrap();
        // The tests can be root's too: then the file is, but everybody may write to it.
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o666)).unwrap();
        assert!(may_be_run_as_root(&f).is_err_and(|e| e.contains("bhserve-mine")));
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn nonsense_ends_the_talk() {
        for nonsense in [&[0xff; 12][..], &[0, 0, 0, 1, 0xff, 0, 0, 0], &[0, 0, 0, 1, 0, 0, 0, 1, 0xff]] {
            let (mut a, b) = UnixStream::pair().unwrap();
            let t = std::thread::spawn(move || serve(&b, &mut |_| panic!("asked")));
            a.write_all(nonsense).unwrap();
            t.join().unwrap();
            assert!(!a.read(&mut [0; 4]).is_ok_and(|n| n > 0), "no answer");
        }
    }
}
