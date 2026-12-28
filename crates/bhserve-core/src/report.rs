//! What the file half of a command answers to the old engine: messages for the user, and what the servers have to do next.
//! One per line, in the order they belong: `ok text`, `warn text`, `info text`, `no text`, `next words`, and `plan_… text`.
//! The words after `next` are fixed ones and checked names (docs/PHASE2-RUST-ENGINE.md, step 2).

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
    #[cfg(any(unix, test))]
    pub fn add(&mut self, other: Report) {
        self.0.push_str(&other.0);
    }
    pub fn no(&mut self, text: impl AsRef<str>) {
        self.line("no", text.as_ref());
    }
    /// One part of the answer to "what would be deleted?".
    pub fn plan(&mut self, part: &str, text: &str) {
        self.line(&format!("plan_{part}"), text);
    }
    pub fn next(&mut self, words: impl AsRef<str>) {
        self.line("next", words.as_ref());
    }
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
