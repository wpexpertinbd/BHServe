//! `db …`: databases of MariaDB or MySQL, PostgreSQL and MongoDB, and everything around the work itself (`db.rs`).

use crate::change::Change;
use crate::commands::{answers, until, user_id, Work};
use crate::db::{self, Computer};
use crate::follow::in_app;
use crate::processes::output_of;
use crate::programs::{Done, Failed};
use crate::report::{is_quiet, print};
use crate::sites::write;
use crate::unix::{is_program, system_file};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");
const FAST: &str = "# BHServe — fast dev database (Settings › Database). Remove with: bhserve db fast off
# After a crash or power loss, roughly the last second of writes can be lost.
[mysqld]
innodb_flush_log_at_trx_commit = 2
innodb_doublewrite             = 0
innodb_buffer_pool_size        = @M
innodb_log_file_size           = 512M
max_connections                = 300
";

/// What is said after `db`.
struct Words<'a> {
    verb: &'a str,
    name: &'a str,
    engine: &'a str,
    json: bool,
    /// None: it can be in the environment, which keeps it out of the list of programs.
    password: Option<&'a str>,
}
impl<'a> Words<'a> {
    fn read(words: &[&'a str]) -> Result<Words<'a>, String> {
        let mut all = Words { verb: words.first().copied().unwrap_or("list"), name: "", engine: "mysql", json: false, password: None };
        let mut words = words.iter().skip(1);
        while let Some(word) = words.next() {
            let mut value = || words.next().copied().ok_or_else(|| format!("{word} needs a value"));
            match *word {
                "--engine" => all.engine = value()?,
                "--password" => all.password = Some(value()?),
                "--json" => all.json = true,
                _ if word.starts_with("--") => return Err(format!("unknown flag: {word}")),
                _ => all.name = word,
            }
        }
        Ok(all)
    }
}

impl Work<'_> {
    pub fn databases(&mut self, words: &[&str]) -> Done {
        let w = match Words::read(words) {
            Ok(w) => w,
            Err(why) => return self.run.refuse(why),
        };
        let password = match (w.password, std::env::var("BHSERVE_DB_PASSWORD")) {
            (Some(given), _) => given.to_string(),
            (None, Err(std::env::VarError::NotUnicode(_))) => return self.run.refuse("the password has characters that are not valid text (UTF-8)"),
            (None, given) => given.unwrap_or_default(),
        };
        match w.verb {
            "list" => self.database(if w.json { &["list", "--json"] } else { &["list"] }),
            "create" | "passwd" | "drop" if w.name.is_empty() => {
                let more = match w.verb { "create" => " [--password PW]", "passwd" => " --password PW", _ => "" };
                self.run.refuse(format!("usage: bhserve db {} <name> [--engine mysql|pg|mongodb]{more}", w.verb))
            }
            "create" | "passwd" | "drop" => {
                let words = [w.verb, w.name, w.engine];
                if let Err(why) = db::may(&self.run.computer.user, &words, !password.is_empty()) {
                    return self.run.refuse(why);
                }
                if matches!(w.engine, "mongodb" | "mongo") {
                    if !self.state.is_installed("mongodb") {
                        return self.run.refuse("MongoDB is not installed");
                    }
                    if !answers(27017) {
                        return self.run.refuse("MongoDB is not running — start it first");
                    }
                }
                self.database_with(password, &words)
            }
            "root-status" => self.database(&["root-status"]),
            "root-passwd" => {
                let (socket, template) = (self.socket(), self.brought("adminer-login.php"));
                self.database_with(password, &["root-passwd", &socket, &template])
            }
            "fast" => self.fast(w.name),
            _ => self.wrong_words("db"),
        }
    }

    // ── the work itself ─────────────────────────────────────────────────────

    /// The databases' own programs. In a terminal of Linux sudo can ask for the password: a MariaDB that BHServe did not
    /// install may know only the system's root.
    fn database_programs(&self, mongo: bool) -> Computer {
        let prefix = &self.run.computer.prefix;
        let user = self.run.computer.user.clone();
        let mongo = if mongo && self.state.is_installed("mongodb") && answers(27017) { self.mongo_words().unwrap_or_default() } else { Vec::new() };
        if MAC {
            let postgres = |name: &str| format!("{prefix}/opt/postgresql@17/bin/{name}");
            return Computer { user, mysql: format!("{prefix}/bin/mysql"), psql: postgres("psql"), createdb: postgres("createdb"), dropdb: postgres("dropdb"), mongo, ..Computer::default() };
        }
        let mysql = ["mariadb", "mysql"].iter().map(|c| format!("{prefix}/usr/bin/{c}")).find(|c| Path::new(c).is_file());
        // The newest one that has its programs: a version that was removed can leave its folder.
        let folder = PathBuf::from(format!("{prefix}/usr/lib/postgresql"));
        let there = |v: &u32| is_program(&folder.join(format!("{v}/bin/createdb")));
        let version = std::fs::read_dir(&folder).ok().and_then(|l| l.flatten().filter_map(|f| f.file_name().to_str()?.parse::<u32>().ok()).filter(there).max());
        let postgres = |name: &str| version.map(|v| format!("{}/{v}/bin/{name}", folder.display())).unwrap_or_default();
        let asks = user_id() != "0" && !in_app() && std::io::stderr().is_terminal();
        Computer {
            user, mysql: mysql.unwrap_or_else(|| "/usr/bin/mariadb".into()), psql: format!("{prefix}/usr/bin/psql"), createdb: postgres("createdb"), dropdb: postgres("dropdb"),
            sudo: if asks { vec!["sudo".into()] } else { Vec::new() }, mongo, ..Computer::default()
        }
    }
    pub fn database(&mut self, words: &[&str]) -> Done {
        self.database_with(String::new(), words)
    }
    fn database_with(&mut self, password: String, words: &[&str]) -> Done {
        self.show();
        let mongo = matches!(words, ["list" | "mongo-series", ..] | [.., "mongodb" | "mongo"]);
        match db::run(self.ctx, self.database_programs(mongo), password, words) {
            Ok(said) => {
                print(said.as_bytes());
                Ok(())
            }
            Err(refused) => {
                // First what the database's own program complained about.
                if !refused.said.trim().is_empty() && !is_quiet() {
                    eprintln!("{}", refused.said.trim_end());
                }
                self.run.refuse(refused.why)
            }
        }
    }
    pub fn database_quietly(&mut self, words: &[&str]) -> bool {
        self.quiet(|w| w.database(words)).is_ok()
    }

    /// Without sudo: this is asked again and again.
    pub fn database_answers(&self) -> bool {
        db::opens(self.ctx, &Computer { sudo: Vec::new(), ..self.database_programs(false) })
    }

    /// A new site can get a database: a server runs, and root can log in.
    pub fn database_ready(&mut self) -> Done {
        let Some(key) = ["mariadb", "mysql"].into_iter().find(|k| self.state.is_installed(k)) else { return Err(Failed) };
        let runs = if MAC { system_file("/tmp/mysql.sock").exists() } else { self.state.service_runs(key) };
        if !runs {
            let _ = self.quiet(|w| w.service_start(key));
        }
        // On Linux only the administrator may be known there: sudo then tells it who we are.
        let by_sudo = !self.database_programs(false).sudo.is_empty();
        let up = until(Duration::from_secs(15), || {
            if MAC { system_file("/tmp/mysql.sock").exists() } else { self.database_answers() || (by_sudo && self.state.service_runs(key)) }
        });
        if !up {
            if !MAC {
                self.run.report.warn(format!("{key} lets only the system's administrator in as root — give it a password once, in a terminal: bhserve db root-passwd --password <password>"));
            }
            return Err(Failed);
        }
        self.database(&["root-ready"])
    }

    // ── fast dev database (macOS) ───────────────────────────────────────────

    fn fast_files(&self) -> [PathBuf; 2] {
        // The second one is what a version before 1.7 called it.
        ["bhserve-fast.cnf", "dev-speed.cnf"].map(|n| Path::new(&self.run.computer.prefix).join("etc/my.cnf.d").join(n))
    }
    fn fast(&mut self, how: &str) -> Done {
        let [file, old] = self.fast_files();
        let on = match how {
            "" | "status" => {
                self.print(if MAC && (file.is_file() || old.is_file()) { "on" } else { "off" });
                return Ok(());
            }
            "on" => true,
            "off" => false,
            _ => return self.run.refuse("usage: bhserve db fast {on|off|status}"),
        };
        if !MAC || !self.state.is_installed("mariadb") {
            return self.run.refuse("fast dev database is available for Homebrew MariaDB on macOS");
        }
        let mut change = Change::default();
        let mut remove = |f: &Path| change.remove(f).map_err(|e| format!("couldn't delete {}: {e}", f.display()));
        let done = remove(&old).and_then(|()| if on { Ok(()) } else { remove(&file) });
        let done = done.and_then(|()| {
            if !on {
                return Ok(());
            }
            let memory = output_of("sysctl", &["-n", "hw.memsize"]).trim().parse::<u64>().unwrap_or_default() / (1024 * 1024);
            write(&mut change, &file, &FAST.replace('@', &(memory / 8).clamp(512, 2048).to_string()))
        });
        if let Err(why) = done {
            return self.run.refuse(why);
        }
        change.keep();
        // Its settings are read at the start only.
        if self.state.service_runs("mariadb") && (self.quiet(|w| w.all_or_one("restart", "mariadb")).is_err() || !until(Duration::from_secs(60), || self.database_answers())) {
            return self.run.refuse(format!("fast dev database set to {how}, but MariaDB did not come back — start it from Services (log: {}/var/mysql/*.err)", self.run.computer.prefix));
        }
        self.run.report.ok(format!("fast dev database: {how}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let w = Words::read(&["create", "--engine", "pg", "shop", "--password", "--x"]).ok();
        assert!(w.is_some_and(|w| (w.verb, w.name, w.engine, w.password) == ("create", "shop", "pg", Some("--x"))));
        assert!(Words::read(&[]).is_ok_and(|w| w.verb == "list"));
        for bad in [&["create", "--engine"][..], &["drop", "x", "--force"]] {
            assert!(Words::read(bad).is_err(), "{bad:?}");
        }
    }
}
