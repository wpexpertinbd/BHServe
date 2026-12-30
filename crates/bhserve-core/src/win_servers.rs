//! The database servers on Windows: MariaDB or MySQL (one of them at a time, on port 3306), PostgreSQL and MongoDB.
//! Only on this computer (127.0.0.1), with their data in folders of BHServe's own.

use crate::change::Change;
use crate::files;
use crate::win_all::ask_mysql_to_stop;
use crate::win_processes::{age, ask, port_open, port_owner, quiet, remove, wait_for, Said};
use crate::win_run::{make_folder, with_pid, Done, Run};
use crate::windows::read;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MYSQL: i64 = 3306;
pub const POSTGRES: i64 = 5432;
pub const MONGO: i64 = 27017;

const SERVERS: [&str; 2] = ["mysqld.exe", "mariadbd.exe"];
/// Shared with macOS and Linux.
const MONGO_ADMIN: &str = include_str!("../../../engine/mongo-admin.php");

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}
/// The end of a program's words: the reason is there.
fn end_of(text: &str, most: usize) -> &str {
    let text = text.trim();
    let from = text.char_indices().rev().nth(most.saturating_sub(1)).map_or(0, |(i, _)| i);
    text.get(from..).unwrap_or(text)
}
/// A new data folder: made, and with nothing in it. Whatever is in there already is somebody's data.
fn new_folder(dir: &Path) -> Result<(), String> {
    make_folder(Some(dir))?;
    match std::fs::read_dir(dir).map(|mut d| d.next().is_none()) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("data dir not empty and not initialized: {}", dir.display())),
        Err(e) => Err(format!("{} can't be read: {e}", dir.display())),
    }
}

impl Run {
    // ── MariaDB and MySQL ───────────────────────────────────────────────────

    /// The one of ours that answers. Another MySQL on this computer (XAMPP, a Windows service) is never listed, changed
    /// or stopped.
    pub fn mysql_engine(&self) -> Option<&'static str> {
        if !port_open(MYSQL) {
            return None;
        }
        // Ours can run while another one has the port.
        let owner = port_owner(MYSQL);
        ["mariadb", "mysql"].into_iter().find(|e| {
            let ours = self.m.running(e, &SERVERS);
            !ours.is_empty() && owner.is_none_or(|p| ours.contains(&p))
        })
    }
    pub fn mysql_folder(&self, engine: &str) -> PathBuf {
        self.home(if engine == "mariadb" { "data-mariadb" } else { "data" })
    }
    /// mysqld.exe is in both; MariaDB's newer builds could have only mariadbd.exe.
    fn mysql_server(&self, engine: &str) -> Option<PathBuf> {
        self.m.find(engine, "mysqld.exe").or_else(|| self.m.find(engine, "mariadbd.exe"))
    }
    /// The engine started last: with both installed, that is the one the databases are in.
    pub fn choose(&self, engine: &str) {
        let file = self.home("config/db-engine");
        if read(&file).is_none_or(|c| c.trim() != engine) {
            let mut c = Change::default();
            if c.write(&file, engine).is_ok() {
                c.keep();
            }
        }
    }

    fn mysql_new_data(&self, engine: &str) -> Result<(), String> {
        let data = self.mysql_folder(engine);
        if data.join("mysql").is_dir() {
            return Ok(());
        }
        new_folder(&data)?;
        let datadir = format!("--datadir={}", data.display());
        // Without a password: root is only reachable from this computer.
        let c = if engine == "mariadb" {
            let mut c = quiet(&self.m.find("mariadb", "mariadb-install-db.exe").or_else(|| self.m.find("mariadb", "mysql_install_db.exe")).ok_or("mariadb-install-db not found")?);
            c.arg(&datadir);
            c
        } else {
            let mut c = quiet(&self.mysql_server("mysql").ok_or("mysqld not found — install MySQL")?);
            c.args(["--initialize-insecure", &datadir, "--console"]);
            c
        };
        let said = ask(c, "", seconds(1800));
        if data.join("mysql").is_dir() {
            return Ok(());
        }
        // It was empty when we began, so what is in it now is half a start, which would block the next try.
        let _ = std::fs::remove_dir_all(&data);
        let why = said.text();
        let why = end_of(&why, 300);
        Err(format!("{engine} initialize failed{}{why}", if why.is_empty() { "" } else { ": " }))
    }

    pub fn database_start(&mut self, engine: &str) -> Done {
        let done = self.mysql_start(engine);
        // Some machines (Windows on ARM, where the x64 server is emulated) can't set up MariaDB's TLS, and it then
        // refuses to start at all. It listens on 127.0.0.1 only, so there it goes without.
        if done.is_err() && engine == "mariadb" && self.tls_broken() && self.without_tls() {
            return self.mysql_start(engine);
        }
        done
    }
    fn mysql_start(&self, engine: &str) -> Done {
        match self.mysql_engine() {
            Some(e) if e == engine => {
                self.choose(engine);
                return Ok(format!("{engine} already running"));
            }
            Some(e) => return Err(format!("{e} is already running on :{MYSQL} — stop it before starting {engine}")),
            None if port_open(MYSQL) => {
                return Err(format!("another program already uses port {MYSQL} (a MySQL of its own?) — stop it first"));
            }
            // Still reading its files, or closing them: a second one on the same files must not start.
            None if ["mariadb", "mysql"].iter().any(|e| !self.m.running(e, &SERVERS).is_empty()) => {
                if wait_for(seconds(15), || self.mysql_engine() == Some(engine)) {
                    self.choose(engine);
                    return Ok(format!("{engine} already running"));
                }
                return Err("the database server is still starting or stopping — wait a moment, or stop it first".into());
            }
            None => {}
        }
        let exe = self.mysql_server(engine).ok_or_else(|| format!("{engine} not installed"))?;
        self.mysql_new_data(engine)?;
        let data = self.mysql_folder(engine);
        let mut c = quiet(&exe);
        // The named pipe: an app with DB_HOST=localhost uses it on Windows, and would hang without.
        c.arg(format!("--datadir={}", data.display())).args([
            "--bind-address=127.0.0.1",
            "--enable-named-pipe",
            "--max-allowed-packet=1024M",
            "--innodb-buffer-pool-size=256M",
            "--innodb-flush-log-at-trx-commit=2",
        ]);
        c.arg(format!("--port={MYSQL}"));
        if engine == "mysql" {
            c.arg("--mysqlx=0");
        }
        let mut child = self.launch(c, engine, "mysqld.json", with_pid(json!({ "pid": 0, "port": MYSQL, "engine": engine })))?;
        wait_for(seconds(15), || self.mysql_engine().is_some() || !matches!(child.try_wait(), Ok(None)));
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(format!("{engine} stopped right after starting (see {}\\*.err)", data.display()));
        }
        if self.mysql_engine().is_none() {
            return Err(format!("{engine} started but port never opened (see {}\\*.err)", data.display()));
        }
        self.choose(engine);
        Ok(format!("{engine} started on :{MYSQL} (root · no password)"))
    }

    /// Is that what the newest log ends with?
    fn tls_broken(&self) -> bool {
        let logs = std::fs::read_dir(self.mysql_folder("mariadb")).into_iter().flatten().flatten().map(|f| f.path());
        let newest = logs.filter(|p| p.extension().is_some_and(|e| e == "err")).min_by_key(|p| age(p).unwrap_or(Duration::MAX));
        let end = newest.and_then(|p| {
            let mut f = files::open(&p).ok()?;
            let size = f.metadata().ok()?.len();
            f.seek(SeekFrom::Start(size.saturating_sub(2000))).ok()?;
            let mut text = Vec::new();
            f.take(4000).read_to_end(&mut text).ok()?;
            Some(String::from_utf8_lossy(&text).into_owned())
        });
        end.is_some_and(|t| t.contains("Failed to setup SSL"))
    }
    /// For the server and its tools (which ask for TLS by default), in the my.ini both read from this version's own
    /// folder. False: there is one already, or it can't be written.
    fn without_tls(&self) -> bool {
        let folder = self.mysql_server("mariadb").and_then(|e| Some(e.parent()?.parent()?.to_path_buf()));
        let Some(ini) = folder.map(|f| f.join("my.ini")).filter(|f| !f.exists()) else { return false };
        self.write(&ini, "# BHServe: TLS does not work on this computer; the server is local only.\n[client]\nskip-ssl\n[mysqld]\nskip-ssl\n").is_ok()
    }

    /// The client for the running engine, or else the other one's (they read each other's servers, but not each other's
    /// password plugins).
    pub fn mysql_client(&self, engine: &str) -> Option<PathBuf> {
        let (maria, mysql) = ([("mariadb", "mariadb.exe"), ("mariadb", "mysql.exe")], [("mysql", "mysql.exe")]);
        let all = if engine == "mariadb" { [&maria[..], &mysql[..]] } else { [&mysql[..], &maria[..]] };
        all.concat().into_iter().find_map(|(tool, program)| self.m.find(tool, program))
    }

    /// Asked politely first (it has files to close), then ended.
    pub fn database_stop(&mut self) -> Done {
        let left = || SERVERS.iter().any(|s| ["mariadb", "mysql"].iter().any(|e| !self.m.running(e, &[s]).is_empty()));
        // This needs no password, but only a server of this login hears it.
        let pids = |r: &Self| (["mariadb", "mysql"]).map(|e| r.m.running(e, &SERVERS)).concat();
        if pids(self).into_iter().filter(|p| ask_mysql_to_stop(*p)).count() > 0 {
            wait_for(seconds(30), || !left());
        }
        let client = self.mysql_engine().and_then(|e| self.mysql_client(e));
        let admin = client.and_then(|c| ["mysqladmin.exe", "mariadb-admin.exe"].iter().map(|f| c.with_file_name(f)).find(|f| f.is_file()));
        if let Some(admin) = admin {
            let mut c = quiet(&admin);
            c.args(["-u", "root", "-h", "127.0.0.1", "-P", &MYSQL.to_string(), "--connect-timeout=5", "shutdown"]);
            if !self.set.root_password.is_empty() {
                c.env("MYSQL_PWD", &self.set.root_password);
            }
            if ask(c, "", seconds(30)).good {
                wait_for(seconds(10), || !left());
            }
        }
        let gone = ["mariadb", "mysql"].map(|e| self.m.end_all(e, &SERVERS));
        if gone.contains(&false) {
            return Err("the database server could not be stopped".into());
        }
        remove(&self.m.run_file("mysqld.json"));
        Ok("database stopped".into())
    }

    // ── PostgreSQL ──────────────────────────────────────────────────────────

    pub fn postgres_running(&self) -> bool {
        port_open(POSTGRES) && !self.m.running("postgresql", &["postgres.exe"]).is_empty()
    }
    pub fn postgres_start(&mut self) -> Done {
        if self.postgres_running() {
            return Ok("PostgreSQL already running".into());
        }
        if port_open(POSTGRES) {
            return Err(format!("another program already uses port {POSTGRES} (a PostgreSQL of its own?) — stop it first"));
        }
        let data = self.home("pgdata");
        if !data.join("PG_VERSION").is_file() {
            let initdb = self.m.find("postgresql", "initdb.exe").ok_or("initdb not found — install PostgreSQL")?;
            new_folder(&data)?;
            let mut c = quiet(&initdb);
            c.args(["-U", "postgres", "-A", "trust", "--encoding=UTF8", "-D"]).arg(&data);
            let said = ask(c, "", seconds(300));
            if !data.join("PG_VERSION").is_file() {
                return Err(format!("initdb failed:\n{}", said.text()));
            }
        }
        let ctl = self.m.find("postgresql", "pg_ctl.exe").ok_or("pg_ctl not found")?;
        make_folder(Some(&self.home("logs")))?;
        let mut c = quiet(&ctl);
        c.arg("start").arg("-D").arg(&data).arg("-l").arg(self.home("logs/postgresql.log"));
        c.args(["-o", &format!("-p {POSTGRES} -c listen_addresses=127.0.0.1"), "-w", "-t", "30"]);
        let said = ask(c, "", seconds(60));
        if wait_for(seconds(8), || self.postgres_running()) {
            return Ok(format!("PostgreSQL started on :{POSTGRES} (postgres · trust)"));
        }
        Err(format!("PostgreSQL failed to start:\n{}", said.text()))
    }
    pub fn postgres_stop(&mut self) -> Done {
        // The program, not its port: that is closed while it starts and stops.
        let left = || !self.m.running("postgresql", &["postgres.exe"]).is_empty();
        if let Some(ctl) = self.m.find("postgresql", "pg_ctl.exe").filter(|_| left()) {
            let mut c = quiet(&ctl);
            c.arg("stop").arg("-D").arg(self.home("pgdata")).args(["-m", "fast", "-w", "-t", "20"]);
            ask(c, "", seconds(60));
        }
        if !wait_for(seconds(3), || !left()) { Err("PostgreSQL could not be stopped".into()) } else { Ok("PostgreSQL stopped".into()) }
    }

    // ── MongoDB ─────────────────────────────────────────────────────────────

    pub fn mongo_running(&self) -> bool {
        port_open(MONGO) && !self.m.running("mongodb", &["mongod.exe"]).is_empty()
    }
    pub fn mongo_start(&mut self) -> Done {
        if self.mongo_running() {
            return Ok("MongoDB already running".into());
        }
        let exe = self.m.find("mongodb", "mongod.exe").ok_or("MongoDB is not installed")?;
        if port_open(MONGO) {
            return Err(format!("another program already uses port {MONGO} (a MongoDB of its own?) — stop it first"));
        }
        let runs = || !self.m.running("mongodb", &["mongod.exe"]).is_empty();
        if runs() {
            // A second one on the same files must not start.
            return if wait_for(seconds(15), || self.mongo_running()) { Ok("MongoDB already running".into()) } else { Err("MongoDB is still starting or stopping — wait a moment, or stop it first".into()) };
        }
        let (data, log) = (self.home("mongodata"), self.home("logs/mongodb.log"));
        make_folder(Some(&data))?;
        make_folder(log.parent())?;
        if std::fs::metadata(&log).is_ok_and(|m| m.len() > 20_000_000) {
            remove(&log);
        }
        let mut c = quiet(&exe);
        c.arg("--dbpath").arg(&data).args(["--port", &MONGO.to_string(), "--bind_ip", "127.0.0.1", "--logpath"]).arg(&log).arg("--logappend");
        let mut child = self.launch(c, "MongoDB", "mongodb.json", with_pid(json!({ "pid": 0, "port": MONGO })))?;
        // The first start makes its files.
        wait_for(seconds(45), || self.mongo_running() || !matches!(child.try_wait(), Ok(None)));
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(format!("MongoDB stopped right after starting — see {}", log.display()));
        }
        if self.mongo_running() {
            return Ok(format!("MongoDB started on :{MONGO}"));
        }
        Err(format!("MongoDB started but does not answer on port {MONGO} — see {}", log.display()))
    }
    pub fn mongo_stop(&mut self) -> Done {
        if self.mongo_running() && self.mongo_admin(&["stop"], "").good {
            wait_for(seconds(10), || self.m.running("mongodb", &["mongod.exe"]).is_empty()); // it closes its files
        }
        // Whatever is left; its journal survives that.
        if !self.m.end_all("mongodb", &["mongod.exe"]) {
            return Err("MongoDB could not be stopped".into());
        }
        remove(&self.m.run_file("mongodb.json"));
        Ok("MongoDB stopped".into())
    }

    /// A PHP that can talk to MongoDB: the default one, else any.
    fn mongo_php(&self) -> Option<PathBuf> {
        let default = self.set.php_version("php");
        ["", "8.5", "8.4", "8.3", "8.2", "8.1", "7.4"].iter().find_map(|v| {
            let exe = self.m.find(&format!("php/{}", if v.is_empty() { &default } else { *v }), "php.exe")?;
            let dir = exe.parent()?;
            let on = read(dir.join("php.ini")).is_some_and(|t| t.lines().any(|l| l == "extension=mongodb"));
            (on && dir.join("ext").join("php_mongodb.dll").is_file()).then_some(exe)
        })
    }
    /// The password goes through the environment, which other users' programs can't read.
    pub fn mongo_admin(&self, words: &[&str], password: &str) -> Said {
        let failed = |why: &str| Said { good: false, out: String::new(), err: why.into() };
        let Some(php) = self.mongo_php() else { return failed("PHP can't talk to MongoDB yet — bhserve php mongodb") };
        let script = self.home("config/mongo-admin.php");
        let mut change = Change::default();
        if let Err(e) = change.write(&script, MONGO_ADMIN) {
            return failed(&format!("could not write {}: {e}", script.display()));
        }
        change.keep();
        let mut c = quiet(&php);
        c.args(["-d", "display_startup_errors=0"]).arg(&script).args(words).env("BHSERVE_DB_PASSWORD", password);
        ask(c, "", seconds(30))
    }
}
