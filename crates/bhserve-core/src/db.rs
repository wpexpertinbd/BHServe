//! Databases on macOS and Linux: listing, making, deleting, passwords. The commands around it are in `db_commands.rs`.
//!
//! It works through the databases' own clients. Neither a password nor SQL (it can hold one) is ever put on a command
//! line, which other programs can read: SQL goes through the client's input, passwords through its environment.

use crate::change::{on_disk, Change};
use crate::db_rules::{engine, text, valid, Engine};
use crate::{half, tools, Ctx};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const NEEDS_SERVER: &str = "(is the server running?)";

/// The databases' own programs on this computer.
#[derive(Default)]
pub struct Computer {
    pub user: String,
    pub mysql: String,
    /// MariaDB's socket, when only the server behind it may be asked. Empty: the one the client's settings name.
    pub socket: String,
    pub psql: String,
    pub createdb: String,
    pub dropdb: String,
    /// Linux: the words before the client's name that make it the system's administrator ("sudo -n").
    pub sudo: Vec<String>,
    /// PHP with the MongoDB extension, the folder with its settings, and mongo-admin.php. Empty: no MongoDB here.
    pub mongo: Vec<String>,
}

/// What a program said, and whether it was content.
struct Said {
    out: String,
    err: String,
    good: bool,
}

fn talk(mut c: Command, input: &str) -> Said {
    let failed = |e: std::io::Error| Said { out: String::new(), err: e.to_string(), good: false };
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return failed(e),
    };
    let (pipe, input) = (child.stdin.take(), input.to_string());
    let writing = std::thread::spawn(move || {
        // A refused login ends the client before it reads: its own message says why, not our broken pipe.
        pipe.map(|mut p| p.write_all(input.as_bytes()))
    });
    let said = child.wait_with_output();
    let _ = writing.join();
    match said {
        Ok(o) => Said {
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            // MariaDB's client warns about every login without a password on this computer.
            err: String::from_utf8_lossy(&o.stderr).lines().filter(|l| !l.contains("ssl-verify-server-cert")).collect::<Vec<_>>().join("\n"),
            good: o.status.success(),
        },
        Err(e) => failed(e),
    }
}

/// Ready to print.
#[derive(Default)]
struct Answer(String);

impl Answer {
    fn ok(mut self, text: impl AsRef<str>) -> Answer {
        self.0.push_str(&format!("  \x1b[32m✓\x1b[0m {}\n", text.as_ref()));
        self
    }
    fn warn(mut self, text: impl AsRef<str>) -> Answer {
        self.0.push_str(&format!("  \x1b[33m!\x1b[0m {}\n", text.as_ref()));
        self
    }
    fn heading(&mut self, text: &str) {
        self.0.push_str(&format!("\n\x1b[1m{text}\x1b[0m\n"));
    }
}

type Done = Result<Answer, Refused>;

/// The message for the user, and what the database's own program said about it.
pub struct Refused {
    pub why: String,
    pub said: String,
}
impl<T: Into<String>> From<T> for Refused {
    fn from(why: T) -> Refused {
        Refused { why: why.into(), said: String::new() }
    }
}
/// Content, or refused with this message and the program's own words.
fn check(said: Said, why: &str) -> Result<String, Refused> {
    if said.good { Ok(said.out) } else { Err(Refused { why: why.into(), said: said.err }) }
}

// ── MariaDB and MySQL ──────────────────────────────────────────────────────

#[derive(Clone)]
enum Login {
    /// The user's own (Homebrew's MariaDB has one, and ~/.my.cnf can name one).
    Own,
    Root,
    /// root with exactly this password, "" = none: not one of a settings file or of the environment. And the server's socket.
    Only(String, Option<String>),
    /// root with the password `db root-passwd` saved.
    Saved(String),
    Administrator,
}

struct Mysql<'a> {
    computer: &'a Computer,
    login: Login,
}

impl<'a> Mysql<'a> {
    /// The first login that may manage databases. A server can let anybody in who then may do nothing (an anonymous
    /// user), so being let in is not enough; if there is no better one, that login is taken.
    fn open(ctx: &Ctx, computer: &'a Computer) -> Result<Mysql<'a>, Refused> {
        let saved = saved_password(&ctx.home).map(Login::Saved);
        let other = text_of(other_password_file(&ctx.home)).map(Login::Saved);
        let administrator = (!computer.sudo.is_empty()).then_some(Login::Administrator);
        let (mut said, mut let_in) = (String::new(), None);
        for login in [Some(Login::Own), saved, other, Some(Login::Root), administrator].into_iter().flatten() {
            let m = Mysql { computer, login };
            let s = m.run("SELECT 1 FROM mysql.user LIMIT 1;");
            if s.good {
                return Ok(m);
            }
            // Only a statement has a line. (Not asked a second time: a server can lock a login after a few failures.)
            if s.err.contains(" at line ") {
                let_in = let_in.or(Some(m));
            } else if !matches!(m.login, Login::Administrator) || said.is_empty() {
                said = s.err; // not sudo's words, which say nothing about the database
            }
        }
        let_in.ok_or(Refused { why: format!("no connection to MariaDB or MySQL {NEEDS_SERVER}"), said })
    }

    fn run(&self, sql: &str) -> Said {
        let mut c = match (&self.login, self.computer.sudo.split_first()) {
            (Login::Administrator, Some((sudo, words))) => {
                let mut c = Command::new(sudo);
                c.args(words).arg(&self.computer.mysql);
                c
            }
            _ => Command::new(&self.computer.mysql),
        };
        // It has to be the first word. MySQL reads one more file in the user's folder.
        if matches!(self.login, Login::Only(..)) {
            c.arg("--no-defaults").env_remove("HOME");
        }
        c.args(["--batch", "--skip-column-names", "--binary-mode", "--connect-timeout=5", "--default-character-set=utf8mb4"]);
        match &self.login {
            Login::Own | Login::Administrator => {}
            Login::Root => {
                c.arg("--user=root");
            }
            Login::Only(password, socket) => {
                c.arg("--user=root").args(socket.iter().map(|s| format!("--socket={s}")));
                if password.is_empty() { c.arg("--skip-password").env_remove("MYSQL_PWD") } else { c.env("MYSQL_PWD", password) };
            }
            Login::Saved(password) => {
                c.arg("--user=root").env("MYSQL_PWD", password);
            }
        }
        if !self.computer.socket.is_empty() {
            // Said on the command line it wins over a settings file. All three: with another computer's name from there the
            // client goes to that one, whatever the protocol and the socket are.
            c.args(["--host=localhost".to_string(), "--protocol=socket".into(), format!("--socket={}", self.computer.socket)]);
        }
        // [`text`] escapes with backslashes, which a server can be told to take as they are.
        talk(c, &format!("SET SESSION sql_mode='';\n{sql}\n"))
    }

    fn names(&self) -> Result<Vec<String>, Refused> {
        let all = check(self.run("SHOW DATABASES;"), "the databases could not be listed")?;
        Ok(all.lines().filter(|d| !d.is_empty() && !["information_schema", "performance_schema", "mysql", "sys"].contains(d)).map(str::to_string).collect())
    }

    /// Make a database. False: there is one with this name.
    fn create(&self, name: &str) -> Result<bool, String> {
        // Without IF NOT EXISTS, so that an existing one is never taken for a new one.
        let said = self.run(&format!("CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"));
        if said.good { Ok(true) } else if said.err.contains("ERROR 1007") { Ok(false) } else { Err(said.err) }
    }

    /// The database's own user: made if needed, with this password and all rights on the database.
    fn grant(&self, name: &str, password: &str) -> Said {
        let password = text(password);
        // In a GRANT, _ stands for any character: a_b would open axb too.
        let only = name.replace('_', "\\_");
        self.run(&format!(
            "CREATE USER IF NOT EXISTS '{name}'@'localhost' IDENTIFIED BY '{password}';\n\
             ALTER USER '{name}'@'localhost' IDENTIFIED BY '{password}';\n\
             GRANT ALL PRIVILEGES ON `{only}`.* TO '{name}'@'localhost';"
        ))
    }

    fn socket(&self) -> Option<String> {
        let said = self.run("SHOW VARIABLES LIKE 'socket';");
        said.out.split_whitespace().nth(1).filter(|s| s.starts_with('/')).map(str::to_string)
    }
    /// Can root log in with this password?
    fn root_opens(&self, password: &str) -> bool {
        Mysql { computer: self.computer, login: Login::Only(password.into(), self.socket()) }.run("SELECT 1;").good
    }
    /// One statement and no FLUSH: it either happened or it did not.
    fn set_root(&self, password: &str) -> Said {
        self.run(&format!("ALTER USER 'root'@'localhost' IDENTIFIED BY '{}';", text(password)))
    }
}

/// The server at [`Computer::socket`], for `db_rest.rs`.
#[cfg(target_os = "macos")]
pub struct Local {
    computer: Computer,
    login: Login,
}
#[cfg(target_os = "macos")]
impl Local {
    pub fn open(ctx: &Ctx, computer: Computer) -> Option<Local> {
        let login = Mysql::open(ctx, &computer).ok()?.login;
        Some(Local { computer, login })
    }
    fn run(&self, sql: &str) -> Option<String> {
        let said = Mysql { computer: &self.computer, login: self.login.clone() }.run(sql);
        said.good.then(|| said.out.trim().to_string())
    }
    /// In bytes.
    pub fn cache_size(&self) -> Option<u64> {
        self.run("SELECT @@GLOBAL.innodb_buffer_pool_size;")?.parse().ok()
    }
    pub fn set_cache_size(&self, bytes: u64) -> bool {
        self.run(&format!("SET GLOBAL innodb_buffer_pool_size={bytes};")).is_some()
    }
    pub fn pid(&self) -> Option<u32> {
        let file = self.run("SELECT @@GLOBAL.pid_file;")?;
        text_of(file.into())?.trim().parse().ok().filter(|p| *p > 1)
    }
}

/// The socket the server itself says it listens on. None: it does not run, or lets us not in.
pub fn socket(ctx: &Ctx, client: &str, user: &str) -> Option<String> {
    let computer = Computer { user: user.into(), mysql: client.into(), ..Computer::default() };
    Mysql::open(ctx, &computer).ok()?.socket()
}

fn text_of(file: PathBuf) -> Option<String> {
    crate::files::text(file).filter(|p| !p.is_empty())
}
fn saved_password(home: &Path) -> Option<String> {
    text_of(password_file(home))
}
pub fn password_file(home: &Path) -> PathBuf {
    home.join("config/db-root.pw")
}
/// While root's password is changed the new one, and for some time after that the one before. So when the computer goes
/// off, one of the two is right. Empty: none.
pub fn other_password_file(home: &Path) -> PathBuf {
    home.join("config/db-root.other")
}
/// The server has written the change to its own disk by then.
const SURE: Duration = Duration::from_secs(120);

// ── PostgreSQL ─────────────────────────────────────────────────────────────

impl Computer {
    fn postgres(&self, sql: &str) -> Said {
        let mut c = Command::new(&self.psql);
        c.args(["-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-U", &self.user, "-d", "postgres"]);
        talk(c, &format!("SET standard_conforming_strings=on;\n{sql}\n"))
    }
    fn postgres_role(&self, name: &str, password: &str) -> Said {
        let there = self.postgres(&format!("SELECT 1 FROM pg_roles WHERE rolname='{name}';"));
        if !there.good {
            return there;
        }
        // A role that is there already keeps everything but its password.
        let (verb, login) = if there.out.trim() == "1" { ("ALTER", "") } else { ("CREATE", "LOGIN ") };
        let password = password.replace('\'', "''");
        self.postgres(&format!("BEGIN;\n{verb} ROLE \"{name}\" {login}PASSWORD '{password}';\nGRANT ALL PRIVILEGES ON DATABASE \"{name}\" TO \"{name}\";\nCOMMIT;"))
    }

    fn mongo(&self, words: &[&str], password: &str) -> Said {
        let [php, settings, script] = self.mongo.as_slice() else {
            return Said { out: String::new(), err: "PHP can't talk to MongoDB yet — run: bhserve php mongodb".into(), good: false };
        };
        let mut c = Command::new(php);
        c.args(["-d", "display_startup_errors=0", "-d", "error_reporting=0", script]).args(words);
        c.env("PHP_INI_SCAN_DIR", format!("{settings}:")).env("BHSERVE_DB_PASSWORD", password);
        talk(c, "")
    }
}

// ── the commands ───────────────────────────────────────────────────────────

struct Db<'a> {
    ctx: &'a Ctx,
    computer: Computer,
    password: String,
}

impl Db<'_> {
    fn may_get_password(&self, engine: Engine, name: &str) -> Result<(), Refused> {
        if needed_login(&self.computer.user, engine, name) { Err(no_password_for(name).into()) } else { Ok(()) }
    }

    fn list(&self, json: bool) -> Done {
        let (mut mysql, mut users) = (Vec::new(), Vec::new());
        if let Ok(m) = Mysql::open(self.ctx, &self.computer) {
            mysql = m.names()?;
            users = m.run("SELECT user FROM mysql.user WHERE host='localhost';").out.lines().map(str::to_string).collect();
        }
        let postgres = self.computer.postgres("SELECT datname FROM pg_database WHERE datistemplate=false AND datname<>'postgres';").out;
        let mongo = if self.computer.mongo.is_empty() { String::new() } else { self.computer.mongo(&["list"], "").out };
        // MongoDB: name, tab, 1 if it has a user of its own.
        let mongo = mongo.lines().map(|l| l.split_once('\t').unwrap_or((l, "")));
        let rows = mysql.iter().map(|d| (d.as_str(), "mysql", users.contains(d), true))
            .chain(postgres.lines().map(|d| (d, "pg", false, false)))
            .chain(mongo.map(|(d, user)| (d, "mongodb", user == "1", user == "1")))
            .filter(|(d, ..)| !d.is_empty());
        let mut a = Answer::default();
        if json {
            let rows: Vec<String> = rows
                .map(|(name, engine, has, shown)| {
                    let name = serde_json::Value::from(name);
                    let user = if shown { name.clone() } else { "".into() };
                    format!("{{\"name\":{name},\"engine\":\"{engine}\",\"hasUser\":{has},\"user\":{user}}}")
                })
                .collect();
            a.0 = format!("[{}]\n", rows.join(","));
            return Ok(a);
        }
        let rows: Vec<_> = rows.collect();
        for (engine, title) in [("mysql", "MySQL/MariaDB databases"), ("pg", "PostgreSQL databases"), ("mongodb", "MongoDB databases")] {
            if engine != "mongodb" || !self.computer.mongo.is_empty() {
                a.heading(title);
            }
            for (name, ..) in rows.iter().filter(|r| r.1 == engine) {
                a = a.ok(name);
            }
        }
        Ok(a)
    }

    fn create(&self, engine: Engine, name: &str) -> Done {
        valid(engine, name)?;
        let password = !self.password.is_empty();
        if password {
            self.may_get_password(engine, name)?;
        }
        let failed = format!("create failed {NEEDS_SERVER}");
        let a = Answer::default();
        match engine {
            Engine::Mysql => {
                let m = Mysql::open(self.ctx, &self.computer).map_err(|r| Refused { why: failed.clone(), said: r.said })?;
                let new = m.create(name).map_err(|said| Refused { why: failed, said })?;
                let mut a = a.ok(format!("created mysql db '{name}'"));
                // Made by hand: a site that had one of this name does not own it, so it must never go with that site.
                if let Some(Err(why)) = new.then(|| self.forget(&m, name)) {
                    let gone = m.run(&format!("DROP DATABASE `{name}`;")).good; // new and empty
                    return Err(format!("{why}. The database '{name}' was {}", if gone { "not made" } else { "made, but could go with a site later" }).into());
                }
                if password {
                    check(m.grant(name, &self.password), "user/grant failed")?;
                    a = a.ok(format!("user '{name}'@localhost created with password"));
                }
                Ok(a)
            }
            Engine::Postgres => {
                self.needs(&self.computer.createdb)?;
                let mut c = Command::new(&self.computer.createdb);
                c.args(["-U", &self.computer.user, name]);
                check(talk(c, ""), &failed)?;
                let a = a.ok(format!("created postgres db '{name}'"));
                if !password {
                    return Ok(a);
                }
                let said = self.computer.postgres_role(name, &self.password);
                Ok(if said.good { a.ok(format!("role '{name}' created with password")) } else { a.warn(format!("role/grant failed: {}", said.err)) })
            }
            Engine::Mongo => {
                check(self.computer.mongo(&["create", name], &self.password), "create failed")?;
                let a = a.ok(format!("created MongoDB database '{name}'"));
                Ok(if password { a.ok(format!("user '{name}' created with password (authSource={name})")) } else { a })
            }
        }
    }

    fn set_password(&self, engine: Engine, name: &str) -> Done {
        valid(engine, name)?;
        if self.password.is_empty() {
            return Err("no password given (--password or $BHSERVE_DB_PASSWORD)".into());
        }
        self.may_get_password(engine, name)?;
        let a = Answer::default();
        match engine {
            Engine::Mysql => {
                let failed = format!("set password failed {NEEDS_SERVER}");
                let m = Mysql::open(self.ctx, &self.computer).map_err(|r| Refused { why: failed.clone(), said: r.said })?;
                check(m.grant(name, &self.password), &failed)?;
                Ok(a.ok(format!("password set for '{name}'@localhost")))
            }
            Engine::Postgres => {
                self.needs(&self.computer.psql)?;
                check(self.computer.postgres_role(name, &self.password), "set password failed")?;
                Ok(a.ok(format!("password set for role '{name}'")))
            }
            Engine::Mongo => {
                check(self.computer.mongo(&["passwd", name], &self.password), "set password failed")?;
                Ok(a.ok(format!("password set for MongoDB user '{name}' (authSource={name})")))
            }
        }
    }

    fn drop(&self, engine: Engine, name: &str) -> Done {
        valid(engine, name)?;
        let failed = format!("drop failed {NEEDS_SERVER}");
        let a = Answer::default();
        match engine {
            Engine::Mysql => {
                let m = Mysql::open(self.ctx, &self.computer).map_err(|r| Refused { why: failed.clone(), said: r.said })?;
                check(m.run(&format!("DROP DATABASE IF EXISTS `{name}`;")), &failed)?;
                let forgotten = self.forget(&m, name);
                let a = if needed_login(&self.computer.user, engine, name) {
                    a.ok(format!("dropped mysql db '{name}' (the login '{name}' stays: BHServe needs it)"))
                } else {
                    check(m.run(&format!("DROP USER IF EXISTS '{name}'@'localhost';")), &format!("the database '{name}' is dropped, but its user is not"))?;
                    a.ok(format!("dropped mysql db '{name}' (and its user, if any)"))
                };
                Ok(match forgotten {
                    Ok(()) => a,
                    Err(why) => a.warn(why),
                })
            }
            Engine::Postgres => {
                self.needs(&self.computer.dropdb)?;
                let mut c = Command::new(&self.computer.dropdb);
                c.args(["-U", &self.computer.user, name]);
                check(talk(c, ""), &failed)?;
                Ok(a.ok(format!("dropped postgres db '{name}'")))
            }
            Engine::Mongo => {
                check(self.computer.mongo(&["drop", name], ""), "drop failed")?;
                Ok(a.ok(format!("dropped MongoDB database '{name}' (and its users)")))
            }
        }
    }

    fn needs(&self, program: &str) -> Result<(), Refused> {
        if Path::new(program).is_file() { Ok(()) } else { Err("postgresql not installed".into()) }
    }

    /// A new database of this name is not one BHServe made for a site.
    fn forget(&self, m: &Mysql, database: &str) -> Result<(), String> {
        // For most servers on a Mac Shop and shop are the same database, on Linux they are two.
        let two = m.run("SELECT @@lower_case_table_names;").out.trim() == "0";
        let same = |l: &str| if two { l == database } else { l.eq_ignore_ascii_case(database) };
        let folder = self.ctx.home.join("sites-meta");
        let unread = |e: std::io::Error| format!("could not read which databases belong to sites ({}): {e}", folder.display());
        let files = match std::fs::read_dir(&folder) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            files => files.map_err(unread)?,
        };
        for f in files {
            let f = f.map_err(unread)?.path();
            if f.extension().is_none_or(|e| e != "db") {
                continue;
            }
            let text = crate::files::bytes(&f).map_err(unread)?;
            if String::from_utf8_lossy(&text).lines().next().is_some_and(same) {
                std::fs::remove_file(&f).map_err(|e| format!("could not delete {}: {e}", f.display()))?;
            }
        }
        Ok(())
    }

    /// The database a new site gets. What it says is for the person who adds the site; the site is there either way.
    fn site_new(&self, site: &str, name: &str) -> Done {
        valid(Engine::Mysql, name)?;
        let login = if password_file(&self.ctx.home).is_file() { "the one set under Databases" } else { "none" };
        let login = format!("(user: root · password: {login} · host: localhost)");
        let a = Answer::default();
        let m = Mysql::open(self.ctx, &self.computer)?;
        Ok(match m.create(name) {
            // Just a new one is recorded as the site's own, and only that one is ever deleted with the site.
            Ok(true) => match self.record(site, name) {
                Ok(()) => a.ok(format!("database '{name}' ready  {login}")),
                Err(e) => a.ok(format!("database '{name}' ready  {login}")).warn(format!("it will not be deleted with the site: {e}")),
            },
            Ok(false) => a.ok(format!("using the existing database '{name}'  {login}")),
            Err(said) => return Err(Refused { why: format!("could not create database '{name}'"), said }),
        })
    }
    fn record(&self, site: &str, name: &str) -> Result<(), String> {
        let mut change = Change::default();
        change.write(&self.site_record(site)?, &format!("{name}\n")).map_err(|e| e.to_string())?;
        change.keep();
        Ok(())
    }
    fn site_record(&self, site: &str) -> Result<PathBuf, String> {
        if site.is_empty() || site.starts_with('.') || !site.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) {
            return Err(format!("invalid site name '{site}'"));
        }
        Ok(self.ctx.home.join(format!("sites-meta/{site}.db")))
    }
    /// The database goes with its site, as the plan the user confirmed says. Its user, if it has one, stays.
    fn site_drop(&self, site: &str, name: &str) -> Done {
        valid(Engine::Mysql, name)?;
        let record = self.site_record(site)?;
        let failed = format!("nothing was deleted: the database '{name}' could not be dropped (start the database server, then try again)");
        if crate::files::text(&record).and_then(|t| t.lines().next().map(str::to_string)).as_deref() != Some(name) {
            return Err(format!("nothing was deleted: BHServe has no record that it made the database '{name}' for this site").into());
        }
        let m = Mysql::open(self.ctx, &self.computer).map_err(|r| Refused { why: failed.clone(), said: r.said })?;
        check(m.run(&format!("DROP DATABASE IF EXISTS `{name}`;")), &failed)?;
        std::fs::remove_file(&record).map_err(|e| format!("the database '{name}' is dropped, but {} could not be deleted: {e}", record.display()))?;
        Ok(Answer::default().ok(format!("dropped database '{name}'")))
    }

    fn root_status(&self) -> Done {
        let said = Mysql::open(self.ctx, &self.computer).map(|m| m.run("SELECT IF(LENGTH(authentication_string)>0,'set','blank') FROM mysql.user WHERE user='root' AND host='localhost' LIMIT 1;").out);
        let said = said.unwrap_or_default();
        Ok(Answer(format!("{}\n", if said.trim().is_empty() { "unavailable" } else { said.trim() })))
    }

    /// Before a site gets a database: root has no password here unless somebody set one. A new MariaDB has "invalid"
    /// there, which no password opens. A real one is never taken away.
    fn root_ready(&self) -> Done {
        let m = Mysql::open(self.ctx, &self.computer)?;
        // "=" in front, so that no answer and an empty one are not the same.
        let now = check(m.run("SELECT CONCAT('=',COALESCE(authentication_string,'')) FROM mysql.user WHERE user='root' AND host='localhost' LIMIT 1;"), "root's login could not be looked at")?;
        let saved = saved_password(&self.ctx.home).unwrap_or_default();
        let a = Answer::default();
        Ok(match now.trim() {
            // With a saved password this is a newly installed server: root gets the one the sites and tools know.
            "=" | "=invalid" => {
                if now.trim() != "=" || !saved.is_empty() {
                    check(m.set_root(&saved), "root's login could not be prepared")?;
                }
                a
            }
            _ if saved.is_empty() || !m.root_opens(&saved) => a.warn("root has a password BHServe doesn't know: new sites can't log in with it. Set it again under Databases"),
            _ => a,
        })
    }

    /// Two passwords are saved: which one is it? Without an answer both stay.
    fn right_password(&self) -> Result<(), String> {
        let file = other_password_file(&self.ctx.home);
        let Some(other) = crate::files::text(&file) else { return Ok(()) };
        let Ok(root) = Mysql::open(self.ctx, &self.computer) else { return Ok(()) };
        let mut change = Change::default();
        if root.root_opens(&saved_password(&self.ctx.home).unwrap_or_default()) {
            let age = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_none_or(|a| a < SURE) {
                return Ok(());
            }
        } else if root.root_opens(&other) {
            self.save_password(&other, &mut change)?;
        } else {
            return Ok(());
        }
        change.remove(&file).map_err(|e| format!("{} can't be deleted ({e})", file.display()))?;
        change.keep();
        Ok(())
    }
    fn save_password(&self, password: &str, change: &mut Change) -> Result<(), String> {
        let file = password_file(&self.ctx.home);
        if password.is_empty() { change.remove(&file) } else { change.write_private(&file, password) }.map_err(|e| format!("{} can't be written ({e})", file.display()))?;
        on_disk(&file);
        Ok(())
    }

    /// root's password, and the copy phpMyAdmin and Adminer log in with.
    fn root_password(&self, socket: &str, template: &str) -> Done {
        // The copy is one line of text.
        if self.password.contains(['\n', '\r', '\0']) {
            return Err("the root password must not contain a line break".into());
        }
        let failed = "failed (server running? do you have privilege?)";
        // Logged in before the saved password changes: it may be the one that opens the door.
        let m = Mysql::open(self.ctx, &self.computer).map_err(|r| Refused { why: failed.into(), said: r.said })?;
        // First beside the old one: when the computer goes off now, `right_password` finds out which of the two it is.
        let other = other_password_file(&self.ctx.home);
        let before = saved_password(&self.ctx.home).unwrap_or_default();
        let mut change = Change::default();
        change.write_private(&other, &self.password).map_err(|e| format!("the password was not changed: {} can't be written ({e})", other.display()))?;
        on_disk(&other);
        let said = m.set_root(&self.password);
        // Without an answer it can still have happened.
        if !said.good && !m.root_opens(&self.password) {
            // Nobody knows which one it is, until the server is there again.
            if !m.run("SELECT 1;").good {
                change.keep();
            }
            return check(said, failed).map(|_| Answer::default());
        }
        let saved = self.save_password(&self.password, &mut change)
            .and_then(|()| change.write_private(&other, &before).map_err(|e| format!("{} can't be written ({e})", other.display())));
        change.keep();
        saved.map_err(|why| format!("root has the new password, but {why} — restart the database server when it can"))?;
        let a = Answer::default().ok(if self.password.is_empty() { "root password cleared (blank)" } else { "root password set" });
        let mut change = Change::default();
        Ok(match tools::phpmyadmin(&self.ctx.home, socket, template, &mut change) {
            Ok(_) => {
                change.keep();
                a
            }
            Err(why) => a.warn(format!("couldn't update phpMyAdmin's login ({why}) — run: bhserve pma install")),
        })
    }
}

/// One of the words below. What comes back is ready to print.
pub fn run(ctx: &Ctx, computer: Computer, password: String, words: &[&str]) -> Result<String, Refused> {
    let db = Db { ctx, computer, password };
    // As for the files: one change at a time, and none while another command deletes a site with its database.
    let one = if matches!(words, ["list" | "root-status", ..]) { None } else {
        let one = half::lock(ctx).map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        if let Some(site) = half::removing(ctx) {
            return Err(half::being_removed(&site).into());
        }
        Some(one)
    };
    if one.is_some() {
        // A new password would take the place of the one that could not be saved.
        db.right_password().or_else(|why| if matches!(words, ["right-password" | "root-passwd", ..]) { Err(why) } else { Ok(()) })?;
    }
    match words {
        // Only the line above.
        ["right-password"] => Ok(Answer::default()),
        ["list"] => db.list(false),
        ["list", "--json"] => db.list(true),
        ["create", name, e] => db.create(engine(e)?, name),
        ["passwd", name, e] => db.set_password(engine(e)?, name),
        ["drop", name, e] => db.drop(engine(e)?, name),
        ["root-status"] => db.root_status(),
        ["root-ready"] => db.root_ready(),
        ["root-passwd", socket, template] => db.root_password(socket, template),
        ["site-new", site, name] => db.site_new(site, name),
        ["site-drop", site, name] => db.site_drop(site, name),
        ["mongo-series"] => check(db.computer.mongo(&["series"], ""), "MongoDB's data could not be changed to the new format").map(|_| Answer::default()),
        _ => Err(format!("BHServe does not know this step: db {}", words.join(" ")).into()),
    }
    .map(|a| a.0)
}

/// Does MariaDB or MySQL let us in?
pub fn opens(ctx: &Ctx, computer: &Computer) -> bool {
    Mysql::open(ctx, computer).is_ok()
}

/// Before anything is started or asked for: can a database of this name be made, changed or deleted at all?
pub fn may(user: &str, words: &[&str], password: bool) -> Result<(), String> {
    let [verb @ ("create" | "passwd" | "drop"), name, e] = words else { return Ok(()) };
    let e = engine(e)?;
    valid(e, name)?;
    if *verb != "drop" && password && needed_login(user, e, name) {
        return Err(no_password_for(name));
    }
    Ok(())
}

/// Is there a login of this name that BHServe or the server needs? It then never belongs to a database.
fn needed_login(user: &str, engine: Engine, name: &str) -> bool {
    let needed: &[&str] = match engine {
        Engine::Mysql => &["root", "mysql", user],
        Engine::Postgres => &["postgres", user],
        Engine::Mongo => &[],
    };
    needed.iter().any(|n| n.eq_ignore_ascii_case(name))
}
fn no_password_for(name: &str) -> String {
    format!("'{name}' is also a login the database server or BHServe needs, so this database can't have a user with a password of its own — choose another name")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_does_not_read_is_no_problem() {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "echo no >&2; exit 3"]);
        let s = talk(c, &"x".repeat(1_000_000));
        assert!(!s.good && s.err == "no");
        assert!(!talk(Command::new("/nonexistent"), "").good);
    }
}
