//! What one step of a command has to say: messages for the user, and what the servers have to do next.
//! One per line, in the order they belong: `ok text`, `warn text`, `info text`, `no text`, `next words`, and `plan_… text`.
//! The words after `next` are fixed ones and checked names (`Work::next` in commands.rs, `Work::follow` in win_follow.rs).

use std::sync::atomic::{AtomicUsize, Ordering};

static QUIET: AtomicUsize = AtomicUsize::new(0);

/// Everything this program says to the user goes through here.
pub fn print(text: &[u8]) {
    use std::io::Write;
    if QUIET.load(Ordering::Relaxed) == 0 {
        // Somebody who no longer listens must not end a start half way.
        let mut out = std::io::stdout();
        let _ = out.write_all(text).and_then(|()| out.flush());
    }
}
/// A step whose words would only confuse: the command says itself how it ended.
#[cfg(unix)]
pub fn quietly<T>(what: impl FnOnce() -> T) -> T {
    QUIET.fetch_add(1, Ordering::Relaxed);
    let done = what();
    QUIET.fetch_sub(1, Ordering::Relaxed);
    done
}
#[cfg(unix)]
pub fn is_quiet() -> bool {
    QUIET.load(Ordering::Relaxed) > 0
}

/// One line on Windows: no colours, and what went wrong goes where errors belong.
#[cfg(windows)]
pub fn tell(kind: &str, text: &str) {
    use std::io::Write;
    match kind {
        "ok" => print(format!("  ✓ {text}\n").as_bytes()),
        "warn" => print(format!("  ! {text}\n").as_bytes()),
        "info" => print(format!("    {text}\n").as_bytes()),
        "title" => print(format!("\n{text}\n").as_bytes()),
        "no" | "failed" => drop(std::io::stderr().write_all(format!("  ✗ {text}\n").as_bytes())),
        _ => {}
    }
}

#[derive(Default)]
pub struct Report(String);

impl Report {
    fn line(&mut self, kind: &str, text: &str) {
        // One message is one line, whatever is in it: a file's name must not be able to add a `next`.
        let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        self.0.push_str(&format!("{kind} {text}\n"));
    }
    pub fn ok(&mut self, text: impl AsRef<str>) {
        self.line("ok", text.as_ref());
    }
    pub fn warn(&mut self, text: impl AsRef<str>) {
        self.line("warn", text.as_ref());
    }
    pub fn info(&mut self, text: impl AsRef<str>) {
        self.line("info", text.as_ref());
    }
    /// What another one said, after this.
    #[cfg(unix)]
    pub fn add(&mut self, other: Report) {
        self.0.push_str(&other.0);
    }
    #[cfg(unix)]
    pub fn title(&mut self, text: &str) {
        self.line("title", text);
    }
    /// Print it as the user sees it, and forget it. What has to happen next is not in it (see [`Report::steps`]).
    #[cfg(unix)]
    pub fn show(&mut self) {
        let mut text = String::new();
        for line in std::mem::take(&mut self.0).lines() {
            let (kind, said) = line.split_once(' ').unwrap_or((line, ""));
            match kind {
                "ok" => text.push_str(&format!("  \x1b[32m✓\x1b[0m {said}\n")),
                "warn" => text.push_str(&format!("  \x1b[33m!\x1b[0m {said}\n")),
                "no" => text.push_str(&format!("  \x1b[31m✗\x1b[0m {said}\n")),
                "info" => text.push_str(&format!("  \x1b[2m{said}\x1b[0m\n")),
                "title" => text.push_str(&format!("\n\x1b[1m{said}\x1b[0m\n")),
                _ => {}
            }
        }
        if !text.is_empty() {
            print(text.as_bytes());
        }
    }
    /// The same on Windows, line by line.
    #[cfg(windows)]
    pub fn show(&mut self) {
        std::mem::take(self).lines().for_each(|(kind, text)| tell(kind, text));
    }
    /// Kind and text.
    #[cfg(windows)]
    pub fn lines(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.lines().map(|l| l.split_once(' ').unwrap_or((l, "")))
    }
    /// The same in its order: what was said, and what has to happen before the rest is said.
    #[cfg(unix)]
    pub fn steps(self) -> Vec<(Report, Option<String>)> {
        let mut steps = vec![(Report::default(), None)];
        for line in self.0.lines() {
            if let Some((said, next)) = steps.last_mut() {
                match line.strip_prefix("next ") {
                    None => said.0.push_str(&format!("{line}\n")),
                    Some(words) => {
                        *next = Some(words.to_string());
                        steps.push((Report::default(), None));
                    }
                }
            }
        }
        steps
    }
    #[cfg(unix)]
    pub fn no(&mut self, text: impl AsRef<str>) {
        self.line("no", text.as_ref());
    }
    /// One of several things did not work; the others go on.
    #[cfg(windows)]
    pub fn failed(&mut self, text: impl AsRef<str>) {
        self.line("failed", text.as_ref());
    }
    /// One part of the answer to "what would be deleted?".
    pub fn plan(&mut self, part: &str, text: &str) {
        self.line(&format!("plan_{part}"), text);
    }
    pub fn planned(&self, part: &str) -> String {
        let start = format!("plan_{part} ");
        self.0.lines().find_map(|l| l.strip_prefix(&start)).unwrap_or_default().to_string()
    }
    /// Only the plan, to ask it after everything else was said.
    #[cfg(unix)]
    pub fn plans(&self) -> Report {
        Report(self.0.lines().filter(|l| l.starts_with("plan_")).map(|l| format!("{l}\n")).collect())
    }
    pub fn next(&mut self, words: impl AsRef<str>) {
        self.line("next", words.as_ref());
    }
    #[cfg(test)]
    pub fn into_text(self) -> String {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_one_line() {
        let mut r = Report::default();
        r.ok("a\nnext reload apache\r\u{1b}[31m");
        r.next("hosts");
        assert_eq!(r.into_text(), "ok a next reload apache  [31m\nnext hosts\n");
    }
}
