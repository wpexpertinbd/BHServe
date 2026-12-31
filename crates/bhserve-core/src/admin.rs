//! What needs the administrator. The engine always runs as the user and asks for a *task* of `bhserve-admin`, the only
//! program of ours that runs as administrator (docs/PHASE2-RUST-ENGINE.md). The question goes to whoever started the
//! engine and gave it a connection: the app, or `bhserve-admin as-user`. In a terminal nobody did: there it is `sudo`.

use crate::processes::{system, test_folder};
use crate::unix::is_root;
use bhserve_admin::{ask, tasks};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const MAC: bool = cfg!(target_os = "macos");

/// The connection this program was given.
static ASK: OnceLock<Option<RawFd>> = OnceLock::new();

/// The first thing this program does: from now on nothing it starts gets the connection by itself, no server and no app of
/// the user.
pub fn begin() {
    let given = ask::given();
    std::env::remove_var(ask::NAME);
    let _ = ASK.set(given);
}

/// The old engine may ask too.
pub fn pass_on(c: &mut Command) {
    if let Some(Some(fd)) = ASK.get() {
        ask::pass_on(c, *fd);
    }
}

/// Why a task was not done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Not {
    /// The user closed the window that asks for the password, or may not do this here.
    Declined,
    /// This system does not open ports below 1024 to normal users (`ports on`).
    PortsRefused,
    /// The reason is on the screen.
    Failed,
}

/// What happens meanwhile. Several tasks are counted from 1; a single one has no beginning and end of its own.
#[derive(Debug, PartialEq)]
pub enum Event<'a> {
    Text(&'a [u8]),
    Begins(usize),
    Ended(usize, bool),
}

/// A task is a list of words: `["package", "install", "nginx"]`.
pub type Task = Vec<String>;
pub fn task(words: &[&str]) -> Task {
    words.iter().map(|w| w.to_string()).collect()
}

pub fn show(text: &[u8]) {
    // Somebody who no longer listens must not end it half way.
    let mut out = io::stdout();
    let _ = out.write_all(text).and_then(|()| out.flush());
}

/// Do these tasks, with one question for all of them.
pub fn with(all: &[Task], input: Option<File>, hear: &mut dyn FnMut(Event)) -> Result<(), Not> {
    if all.is_empty() {
        return Ok(());
    }
    let words = all.join(&tasks::NEXT.to_string());
    let hear = RefCell::new(Hear { say: hear, line: Vec::new(), inside: false, errors: Vec::new(), said: false });
    let code = match ASK.get().copied().flatten() {
        Some(fd) => ask::ask(fd, &words, input, &mut Out(&hear), &mut Errors(&hear)).map_err(|e| format!("the administrator can't be asked: {e}")),
        None => by_ourselves(&words, input, &hear),
    };
    let mut hear = hear.into_inner();
    let code = code.unwrap_or_else(|why| {
        hear.errors(format!("  \x1b[31m✗\x1b[0m {why}\n").as_bytes());
        1
    });
    hear.end(code)
}

/// It lies where only the administrator can change it (Linux); on macOS it is a part of the app.
fn program() -> Result<PathBuf, String> {
    let stand_in = test_folder().map(|t| t.join("fake/bhserve-admin"));
    let place = || {
        let me = std::env::current_exe().ok()?.canonicalize().ok()?;
        let folder = me.parent()?;
        Some(if MAC { folder } else { folder.parent()? }.join("bhserve-admin"))
    };
    if let Some(stand_in) = stand_in {
        return Ok(stand_in);
    }
    let program = place().unwrap_or_default();
    if program.is_file() {
        return ask::may_be_run_as_root(&program).map(|()| program);
    }
    Err(format!("BHServe's program for administrator tasks is missing: {} — reinstall BHServe", program.display()))
}

fn by_ourselves(words: &[String], input: Option<File>, hear: &RefCell<Hear>) -> Result<i32, String> {
    let program = program()?;
    let mut c = if is_root() {
        // A BHServe that belongs to root itself.
        Command::new(program)
    } else {
        let mut c = system("sudo");
        // Without a terminal nobody could type a password: it would wait for ever.
        if !can_type() {
            c.arg("-n");
        }
        c.arg(program);
        c
    };
    // The errors stay on the terminal: that is where sudo asks.
    c.args(words).stdin(input.map_or_else(Stdio::inherit, Stdio::from)).stdout(Stdio::piped()).stderr(Stdio::inherit());
    let mut child = c.spawn().map_err(|e| format!("{} can't be started: {e}", c.get_program().to_string_lossy()))?;
    if let Some(mut out) = child.stdout.take() {
        let mut part = [0; 8192];
        while let Ok(n @ 1..) = out.read(&mut part) {
            hear.borrow_mut().text(part.get(..n).unwrap_or_default());
        }
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    let mut hear = hear.borrow_mut();
    if code != 0 && !hear.said && !can_type() {
        hear.errors("  \x1b[31m✗\x1b[0m This needs your password: run it in a terminal, or use the BHServe app.\n".as_bytes());
    }
    Ok(code)
}

/// Can the user be asked for the password here?
fn can_type() -> bool {
    !std::env::var("BHSERVE_GUI").is_ok_and(|v| v == "1") && File::open("/dev/tty").is_ok()
}

const MARK: &[u8] = b"@@task ";

/// Takes the lines that say how far it is out of what the program says.
struct Hear<'a> {
    say: &'a mut dyn FnMut(Event),
    /// The beginning of a line that could still become one of ours.
    line: Vec<u8>,
    /// In the middle of a line that is none.
    inside: bool,
    errors: Vec<u8>,
    said: bool,
}

struct Out<'a, 'b>(&'a RefCell<Hear<'b>>);
struct Errors<'a, 'b>(&'a RefCell<Hear<'b>>);
impl Write for Out<'_, '_> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().text(text);
        Ok(text.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Write for Errors<'_, '_> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().errors(text);
        Ok(text.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Hear<'_> {
    fn text(&mut self, text: &[u8]) {
        if !self.said {
            self.said = true;
            let before = std::mem::take(&mut self.errors);
            self.pass(&before);
        }
        for part in text.split_inclusive(|b| *b == b'\n') {
            let ends = part.ends_with(b"\n");
            if self.inside {
                self.pass(part);
            } else {
                self.line.extend(part);
                let ours = self.line.starts_with(MARK) || MARK.starts_with(&self.line);
                if ours && !ends {
                    continue;
                }
                let line = std::mem::take(&mut self.line);
                match event(&line).filter(|_| ours) {
                    Some(e) => (self.say)(e),
                    None => self.pass(&line),
                }
            }
            self.inside = !ends;
        }
    }
    /// What the program that asks for the password says comes before anything else, and is replaced by our own words when
    /// the user closed the window.
    fn errors(&mut self, text: &[u8]) {
        if self.said {
            self.pass(text);
        } else {
            self.errors.extend(text);
        }
    }
    fn pass(&mut self, text: &[u8]) {
        if !text.is_empty() {
            (self.say)(Event::Text(text));
        }
    }
    fn end(mut self, code: i32) -> Result<(), Not> {
        let rest = std::mem::take(&mut self.line);
        self.pass(&rest);
        let errors = std::mem::take(&mut self.errors);
        // pkexec: 126 = the window was closed, 127 = not allowed, or it could not start.
        if !self.said && (code == 126 || (code == 127 && String::from_utf8_lossy(&errors).contains("Not authorized"))) {
            self.pass("  \x1b[31m✗\x1b[0m Cancelled — administrator approval is required for this action.\n".as_bytes());
            return Err(Not::Declined);
        }
        self.pass(&errors);
        match code {
            0 => Ok(()),
            tasks::PORTS_REFUSED => Err(Not::PortsRefused),
            // It always says why a task failed. Nothing at all: it was never started.
            _ if !self.said => Err(Not::Declined),
            _ => Err(Not::Failed),
        }
    }
}

/// `@@task 3 ok`
fn event(line: &[u8]) -> Option<Event<'static>> {
    let mut words = std::str::from_utf8(line).ok()?.strip_prefix("@@task ")?.split_whitespace();
    let number = words.next()?.parse().ok()?;
    Some(match words.next()? {
        "run" => Event::Begins(number),
        "ok" => Event::Ended(number, true),
        "fail" => Event::Ended(number, false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(parts: &[(char, &str)], code: i32) -> (String, Result<(), Not>) {
        let mut all = String::new();
        let mut say = |e: Event| all.push_str(&match e {
            Event::Text(t) => String::from_utf8_lossy(t).into_owned(),
            Event::Begins(n) => format!("<{n}"),
            Event::Ended(n, good) => format!("{n}{}>", if good { '+' } else { '-' }),
        });
        let mut h = Hear { say: &mut say, line: Vec::new(), inside: false, errors: Vec::new(), said: false };
        for (kind, text) in parts {
            if *kind == 'o' { h.text(text.as_bytes()) } else { h.errors(text.as_bytes()) }
        }
        let done = h.end(code);
        (all, done)
    }

    #[test]
    fn how_far_it_is() {
        let said = [('o', "@@task 1 run\nget"), ('o', "ting it\n@@ta"), ('o', "sk 1 ok\n@@task 2 run\n@@other\nsee @@task 2 ok\n@"), ('o', "@task 2 fail\nend")];
        assert_eq!(heard(&said, 1), ("<1getting it\n1+><2@@other\nsee @@task 2 ok\n2->end".into(), Err(Not::Failed)));
        assert_eq!(heard(&[('o', "@@task x\n"), ('o', "@@")], 7), ("@@task x\n@@".into(), Err(Not::PortsRefused)));
    }

    #[test]
    fn a_closed_window() {
        let (said, done) = heard(&[('e', "Error executing command as another user: Request dismissed\n")], 126);
        assert!(done == Err(Not::Declined) && said.contains("Cancelled — administrator approval") && !said.contains("another user"), "{said}");
        assert_eq!(heard(&[('e', "x can't be started\n")], 127), ("x can't be started\n".into(), Err(Not::Declined)));
        // What went wrong inside a task is no closed window.
        assert_eq!(heard(&[('e', "W: slow\n"), ('o', "a\n"), ('e', "E: no\n")], 126), ("W: slow\na\nE: no\n".into(), Err(Not::Failed)));
    }
}
