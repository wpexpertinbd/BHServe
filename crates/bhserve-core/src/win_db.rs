//! Databases on Windows: listing, making, deleting, passwords. One step each: `create shop mysql`.
//!
//! It works through the databases' own clients. Neither a password nor SQL (it can hold one) is ever put on a command
//! line, which other programs can read: SQL goes through the client's input, passwords through its environment.

use crate::change::{on_disk, Change};
use crate::db_rules::{engine, text, valid, Engine};
use crate::report::Report;
use crate::win_processes::{ask, quiet, wait_for, Said};
use crate::win_rules::{refused, right_password_of, with_new_password};
use crate::win_run::Run;
use crate::win_servers::{MYSQL, POSTGRES};
use crate::win_sites::valid_name;
use crate::windows::settings;
use crate::{files, Ctx};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

type Done = Result<(), String>;

/// The server has written a change to its own disk by then.
const SURE: Duration = Duration::from_secs(120);

/// One change, alone, and what it has to say.
pub fn change(ctx: &Ctx, password: &str, words: &[&str]) -> (Report, Done) {
    let mut r = Run::new(ctx);
    // Both: the server must not become another one between two steps. Always in this order.
    let locks = files::lock(&ctx.home, "files.lock").map_err(|e| e.to_string()).and_then(|one| r.lock().map(|()| one));
    let done = locks.map_err(|e| format!("another change of BHServe can't be waited for: {e}")).and_then(|_one| {
        r.set = settings(&ctx.home);
        if let Err(why) = r.right_password() {
            // A new password would take the place of the one that could not be saved.
            if words == ["root-passwd"] {
                return Err(why);
            }
            r.report.warn(why);
        }
        match words {
            // "mysql" is either of them, the one that runs. This one is meant: a database of MySQL can have the same name.
            ["create" | "drop" | "passwd", _, "mariadb"] if r.mysql_engine() == Some("mysql") => Err("MySQL is running, not MariaDB — nothing was changed".into()),
            ["create", name, e] => engine(e).and_then(|e| r.create(e, name, password)),
            ["drop", name, e] => engine(e).and_then(|e| r.drop_database(e, name)),
            ["passwd", name, e] => engine(e).and_then(|e| r.set_password(e, name, password)),
            ["site-new", site, name] => r.site_new(site, name),
            ["root-passwd"] => r.root_password(password),
            _ => Err("unknown command".into()),
        }
    });
    (r.report, done)
}
/// After a start: the port is open before the server answers. Then the password that counts is known, too.
pub fn ready(ctx: &Ctx, limit: Duration) -> Done {
    let r = Run::new(ctx);
    if r.has_passwords() {
        return right_password(ctx, limit);
    }
    wait_for(limit, || r.root_opens("").is_some());
    Ok(())
}
/// After a start: the other server can run now, or the computer went off while a password was changed.
pub fn right_password(ctx: &Ctx, limit: Duration) -> Done {
    let mut r = Run::new(ctx);
    if !r.has_passwords() {
        return Ok(());
    }
    let _one = files::lock(&ctx.home, "files.lock").map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
    r.lock()?;
    r.set = settings(&ctx.home);
    let mut done = Ok(false);
    wait_for(limit, || {
        done = r.right_password();
        done != Ok(false)
    });
    done.map(|_| ())
}
/// For the app: is there a password for root?
pub fn root_status(ctx: &Ctx) -> &'static str {
    let r = Run::new(ctx);
    if r.mysql_engine().is_none() { "unavailable" } else if r.set.root_password.is_empty() { "blank" } else { "set" }
}

/// Can a database of this name have a user of the same name?
fn login(name: &str) -> Done {
    if ["root", "mysql"].contains(&name.to_ascii_lowercase().as_str()) {
        return Err(format!("'{name}' is also a login the database server needs, so this database can't have a user of its own — choose another name"));
    }
    Ok(())
}


const NO_MYSQL: &str = "database server not running — bhserve start mariadb";
const NO_POSTGRES: &str = "PostgreSQL not running — bhserve start postgresql";

fn check(said: Said, why: &str) -> Result<String, String> {
    if said.good { Ok(said.out) } else { Err(format!("{why}:\n{}", said.text())) }
}

impl Run {
    // ── MariaDB and MySQL ───────────────────────────────────────────────────

    fn mysql_as(&self, password: &str, sql: &str) -> Result<Said, String> {
        self.mysql_with(password, false, sql)
    }
    /// Can root log in with exactly this password? None: no answer.
    fn root_opens(&self, password: &str) -> Option<bool> {
        let said = self.mysql_with(password, true, "SELECT 1;").ok()?;
        if said.good { Some(true) } else { refused(&said.err).then_some(false) }
    }
    /// `alone`: a password in a settings file of this computer does not count, which would win over ours.
    fn mysql_with(&self, password: &str, alone: bool, sql: &str) -> Result<Said, String> {
        // Its own client: MariaDB's can't load the plugin MySQL checks passwords with, and the other way round. Neither
        // finds its plugins by itself.
        let engine = self.mysql_engine().ok_or(NO_MYSQL)?;
        let client = self.mysql_client(engine).ok_or("mysql client not found")?;
        let mut c = quiet(&client);
        if alone {
            // The one beside the server is ours: it says whether TLS works here. This has to be the first word.
            let ini = client.parent().and_then(|b| b.parent()).map(|d| d.join("my.ini")).filter(|f| f.is_file());
            c.arg(ini.map_or("--no-defaults".into(), |f| format!("--defaults-file={}", f.display()))).env_remove("APPDATA");
        }
        c.args(["-u", "root", "-h", "127.0.0.1", "-P", &MYSQL.to_string(), "--connect-timeout=5", "-N", "--batch", "--binary-mode", "--default-character-set=utf8mb4"]);
        if let Some(plugins) = client.parent().and_then(|b| b.parent()).map(|d| d.join("lib").join("plugin")).filter(|d| d.is_dir()) {
            c.arg(format!("--plugin-dir={}", plugins.display()));
        }
        if password.is_empty() {
            c.env_remove("MYSQL_PWD");
        } else {
            c.env("MYSQL_PWD", password);
        }
        // `text` escapes with backslashes, which a server can be told to take as they are.
        let mut said = ask(c, &format!("SET SESSION sql_mode='';\n{sql}\n"), Duration::from_secs(600));
        // MariaDB's client warns about every login without a password on this computer.
        said.err = said.err.lines().filter(|l| !l.contains("ssl-verify-server-cert")).collect::<Vec<_>>().join("\n");
        Ok(said)
    }
    fn mysql(&self, sql: &str) -> Result<Said, String> {
        self.mysql_as(&self.set.root_password, sql)
    }

    pub fn mysql_names(&self) -> Result<Vec<String>, String> {
        let all = check(self.mysql("SHOW DATABASES;")?, "the databases could not be listed")?;
        Ok(all.lines().map(str::trim).filter(|d| !d.is_empty() && !["information_schema", "performance_schema", "mysql", "sys"].contains(d)).map(str::to_string).collect())
    }
    /// Make a database. False: there is one with this name.
    fn mysql_create(&self, name: &str) -> Result<bool, String> {
        // Without IF NOT EXISTS, so that an existing one is never taken for a new one.
        let said = self.mysql(&format!("CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"))?;
        if !said.good && said.err.contains("ERROR 1007") {
            return Ok(false);
        }
        check(said, "create failed").map(|_| true)
    }
    pub fn mysql_drop(&self, name: &str) -> Done {
        valid(Engine::Mysql, name)?;
        check(self.mysql(&format!("DROP DATABASE IF EXISTS `{name}`;"))?, "drop failed").map(|_| ())
    }
    /// The database's own user: made if needed, with this password and all rights on the database.
    fn mysql_user(&self, name: &str, password: &str) -> Done {
        login(name)?;
        let password = text(password);
        // In a GRANT, _ stands for any character: a_b would open axb too.
        let only = name.replace('_', "\\_");
        // A program can come in by either name of this computer.
        let sql: String = ["localhost", "127.0.0.1"]
            .iter()
            .map(|host| {
                format!(
                    "CREATE USER IF NOT EXISTS '{name}'@'{host}' IDENTIFIED BY '{password}';\nALTER USER '{name}'@'{host}' IDENTIFIED BY '{password}';\n\
                     GRANT ALL PRIVILEGES ON `{only}`.* TO '{name}'@'{host}';\n"
                )
            })
            .collect();
        check(self.mysql(&sql)?, "set password failed").map(|_| ())
    }

    fn has_passwords(&self) -> bool {
        !self.set.root_password.is_empty() || self.set.root_passwords.values().any(|p| !p.is_empty())
    }
    /// `now`: of the server that runs. Adminer's page and WordPress read that one.
    fn save_passwords(&mut self, now: &str, mut each: BTreeMap<String, String>) -> Done {
        // Of a server that was never here there is nothing to know.
        each.retain(|k, _| self.mysql_folder(k.trim_end_matches("-before")).is_dir());
        let file = self.home("config/bhserve.json");
        let settings = self.settings_with(&[("root_password", now.into()), ("root_passwords", json!(each))])?;
        let mut change = Change::default();
        change.write(&file, &settings).map_err(|e| format!("{} can't be written ({e})", file.display()))?;
        change.keep();
        on_disk(&file);
        self.set.root_password = now.into();
        self.set.root_passwords = each;
        Ok(())
    }
    /// Which of the saved passwords opens the server that runs? That one counts from now on. Each is tried once: a login can
    /// be locked after some wrong ones. False: it does not answer yet.
    fn right_password(&mut self) -> Result<bool, String> {
        let Some(engine) = self.mysql_engine().filter(|_| self.has_passwords()) else { return Ok(true) };
        let answered = std::cell::Cell::new(false);
        let opens = |password: &str| {
            let answer = self.root_opens(password);
            answered.set(answered.get() || answer.is_some());
            answer
        };
        // The password was last changed when these settings were, or before that.
        let age = std::fs::metadata(self.home("config/bhserve.json")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        match right_password_of(engine, &self.set.root_password, &self.set.root_passwords, age.is_some_and(|a| a > SURE), opens) {
            Some((now, each)) => self.save_passwords(&now, each).map(|()| true),
            None => Ok(answered.get()),
        }
    }

    /// root's password, and the copy the sites' tools log in with.
    fn root_password(&mut self, password: &str) -> Done {
        if password.contains(['\n', '\r', '\0']) {
            return Err("the root password must not contain a line break".into());
        }
        let engine = self.mysql_engine().ok_or(NO_MYSQL)?;
        // Or a password nobody could try yet would lose its place to the new one.
        check(self.mysql("SELECT 1;")?, "set root password failed")?;
        let (old, before) = (self.set.root_password.clone(), self.set.root_passwords.clone());
        let each = with_new_password(engine, password, &old, &before);
        // First beside the old one: when the computer goes off now, `right_password` finds out which of the two it is.
        self.save_passwords(&old, each.clone()).map_err(|why| format!("the password was not changed: {why}"))?;
        let new = text(password);
        // MySQL has no root for 127.0.0.1.
        let said = self.mysql(&format!("ALTER USER IF EXISTS 'root'@'127.0.0.1' IDENTIFIED BY '{new}';\nALTER USER 'root'@'localhost' IDENTIFIED BY '{new}';"))?;
        // Without an answer it can still have happened.
        if !said.good && self.root_opens(password) != Some(true) {
            // Nobody knows which one it is, until the server is there again.
            if self.mysql("SELECT 1;").is_ok_and(|s| s.good) {
                let _ = self.save_passwords(&old, before);
            }
            return check(said, "set root password failed").map(|_| ());
        }
        self.save_passwords(password, each).map_err(|why| format!("root has the new password, but {why} — restart the database server when it can"))?;
        self.report.ok(if password.is_empty() { "root password cleared" } else { "root password set" });
        Ok(())
    }

    // ── PostgreSQL ──────────────────────────────────────────────────────────

    fn postgres(&self, sql: &str) -> Result<Said, String> {
        if !self.postgres_running() {
            return Err(NO_POSTGRES.into());
        }
        let mut c = quiet(&self.m.find("postgresql", "psql.exe").ok_or("psql not found — install PostgreSQL")?);
        c.args(["-X", "-q", "-A", "-t", "-w", "-v", "ON_ERROR_STOP=1", "-h", "127.0.0.1", "-p", &POSTGRES.to_string(), "-U", "postgres", "-d", "postgres"]);
        c.env("PGCLIENTENCODING", "UTF8");
        Ok(ask(c, sql, Duration::from_secs(600)))
    }

    /// None when it does not run.
    pub fn postgres_names(&self) -> Vec<String> {
        let said = self.postgres("SELECT datname FROM pg_database WHERE datistemplate=false AND datname<>'postgres';").ok().filter(|s| s.good);
        said.map(|s| s.out.lines().map(str::trim).filter(|d| !d.is_empty()).map(str::to_string).collect()).unwrap_or_default()
    }

    // ── the commands ────────────────────────────────────────────────────────

    /// For the app. A server that does not answer has no databases to show.
    pub fn databases(&self) -> Result<Value, String> {
        let mut all = Vec::new();
        if self.mysql_engine().is_some() {
            let names = self.mysql_names()?;
            let users = self.mysql("SELECT DISTINCT user FROM mysql.user;").map(|s| s.out).unwrap_or_default();
            all.extend(names.iter().map(|d| json!({ "name": d, "engine": "mysql", "hasUser": users.lines().any(|u| u.trim() == d), "user": d })));
        }
        all.extend(self.postgres_names().iter().map(|d| json!({ "name": d, "engine": "pg", "hasUser": false, "user": "" })));
        if self.mongo_running() {
            // Name, tab, 1 if it has a user of its own.
            let said = self.mongo_admin(&["list"], "");
            let rows = said.out.lines().filter_map(|l| l.split_once('\t')).filter(|_| said.good);
            all.extend(rows.map(|(d, u)| (d, u.trim() == "1")).map(|(d, u)| json!({ "name": d, "engine": "mongodb", "hasUser": u, "user": if u { d } else { "" } })));
        }
        Ok(all.into())
    }

    fn mongo(&self, words: &[&str], password: &str) -> Done {
        if self.m.find("mongodb", "mongod.exe").is_none() {
            return Err("MongoDB is not installed".into());
        }
        if !self.mongo_running() {
            return Err("MongoDB is not running — start it first".into());
        }
        check(self.mongo_admin(words, password), "MongoDB").map(|_| ())
    }

    fn create(&mut self, engine: Engine, name: &str, password: &str) -> Done {
        valid(engine, name)?;
        match engine {
            Engine::Mysql => {
                if !password.is_empty() {
                    login(name)?;
                }
                let new = self.mysql_create(name)?;
                // Made by hand: a site that had one of this name does not own it, so it must never go with that site.
                if new {
                    if let Err(why) = self.forget(name) {
                        let gone = self.mysql_drop(name).is_ok(); // new and empty
                        return Err(format!("{why}. The database '{name}' was {}", if gone { "not made" } else { "made, but could go with a site later" }));
                    }
                }
                if password.is_empty() {
                    self.report.ok(format!("database '{name}' ready (root · 127.0.0.1:{MYSQL})"));
                } else {
                    if let Err(why) = self.mysql_user(name, password) {
                        let gone = new && self.mysql_drop(name).is_ok(); // new and empty
                        return Err(if gone { format!("the database was not made: {why}") } else { format!("the database '{name}' is there, but not its user: {why}") });
                    }
                    self.report.ok(format!("database '{name}' ready (user: {name}, password as entered · 127.0.0.1:{MYSQL})"));
                }
            }
            Engine::Postgres if !password.is_empty() => return Err("a database user with a password is not supported for PostgreSQL on Windows yet".into()),
            Engine::Postgres => {
                check(self.postgres(&format!("CREATE DATABASE \"{name}\";"))?, "create failed")?;
                self.report.ok(format!("created PostgreSQL database '{name}'"));
            }
            Engine::Mongo => {
                self.mongo(&["create", name], password)?;
                let user = if password.is_empty() { String::new() } else { format!(" (user: {name}, authSource={name})") };
                self.report.ok(format!("created MongoDB database '{name}'{user}"));
            }
        }
        Ok(())
    }

    fn drop_database(&mut self, engine: Engine, name: &str) -> Done {
        valid(engine, name)?;
        match engine {
            Engine::Mysql => {
                self.mysql_drop(name)?;
                self.report.ok(format!("dropped database '{name}'"));
                if let Err(why) = self.forget(name) {
                    self.report.warn(why);
                }
            }
            Engine::Postgres => {
                check(self.postgres(&format!("DROP DATABASE IF EXISTS \"{name}\";"))?, "drop failed")?;
                self.report.ok(format!("dropped PostgreSQL database '{name}'"));
            }
            Engine::Mongo => {
                self.mongo(&["drop", name], "")?;
                self.report.ok(format!("dropped MongoDB database '{name}' (and its users)"));
            }
        }
        Ok(())
    }

    fn set_password(&mut self, engine: Engine, name: &str, password: &str) -> Done {
        valid(engine, name)?;
        if password.is_empty() {
            return Err("no password given".into());
        }
        match engine {
            Engine::Mysql => {
                self.mysql_user(name, password)?;
                self.report.ok(format!("set password for user '{name}'"));
            }
            Engine::Postgres => return Err("setting a PostgreSQL user password is not supported on Windows yet".into()),
            Engine::Mongo => {
                self.mongo(&["passwd", name], password)?;
                self.report.ok(format!("password set for MongoDB user '{name}' (authSource={name})"));
            }
        }
        Ok(())
    }

    /// The database a new site gets. Just a new one is recorded as the site's own, and only that one is ever deleted with
    /// the site.
    fn site_new(&mut self, site: &str, name: &str) -> Done {
        valid_name(site)?;
        valid(Engine::Mysql, name)?;
        if !self.mysql_create(name)? {
            self.report.ok(format!("using the existing database '{name}'"));
            return Ok(());
        }
        let mut record = self.record(site).unwrap_or_default();
        (record.database, record.engine) = (name.into(), self.mysql_engine().unwrap_or_default().into());
        let mut change = Change::default();
        let written = self.write_record(site, &record, &mut change);
        change.keep();
        self.report.ok(format!("database '{name}' ready  (root · {} · localhost)", if self.set.root_password.is_empty() { "no password" } else { "your root password" }));
        if let Err(why) = written {
            self.report.warn(format!("it will not be deleted with the site: {why}"));
        }
        Ok(())
    }

    /// A database made or dropped by hand is not one BHServe made for a site.
    pub fn forget(&self, database: &str) -> Done {
        let folder = self.home("sites-meta");
        let unread = |e: std::io::Error| format!("could not read which databases belong to sites ({}): {e}", folder.display());
        let all = match std::fs::read_dir(&folder).and_then(Iterator::collect::<Result<Vec<_>, _>>) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            all => all.map_err(unread)?,
        };
        let engine = self.mysql_engine().unwrap_or_default();
        for file in all {
            let name = file.file_name().to_string_lossy().into_owned();
            let Some(site) = name.strip_suffix(".json") else { continue };
            files::bytes(&file.path()).map_err(unread)?;
            // MySQL and MariaDB each have their own. One that is no record says nothing about a database.
            let Some(mut r) = self.record(site).filter(|r| r.database.eq_ignore_ascii_case(database) && r.engine == engine) else { continue };
            r.database.clear();
            r.engine.clear();
            let mut change = Change::default();
            self.write_record(site, &r, &mut change)?;
            change.keep();
        }
        Ok(())
    }
}
