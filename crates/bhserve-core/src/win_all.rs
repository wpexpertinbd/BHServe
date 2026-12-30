//! Whole commands on Windows: everything started or stopped in the right order, one of them, the choice of what starts by
//! itself, the first setup, PHP's settings. bhserve.exe calls it and says each line to the user when it comes:
//!   bhserve-engine _do -- start all
//!
//! And the end of the session: [`session_ends`], called by the app itself.

use crate::change::Change;
use crate::win_get::say;
use crate::win_processes::{end_group, process_list, wait_for};
use crate::win_rules::{is_php_key, php_key, sites};
use crate::win_servers::ENGINES;
use crate::win_run::{make_folder, Done, Run};
use crate::windows::{read, settings};
use crate::{files, Ctx};
use serde_json::json;
use std::io::{Read, Write};
use std::time::Duration;
use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

pub const PHP_VERSIONS: [&str; 6] = ["8.5", "8.4", "8.3", "8.2", "8.1", "7.4"];
const KEYS: [&str; 13] =
    ["php", "nginx", "apache", "mysql", "mariadb", "postgresql", "mongodb", "redis", "memcached", "mkcert", "mailpit", "fnm", "python"];
const TOOLS: [&str; 5] = ["python", "python3", "fnm", "node", "mkcert"];

/// None: not a command that has moved, bhserve.exe does it.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<i32> {
    let words: Vec<&str> = args.strip_prefix(&["_do".to_string(), "--".to_string()])?.iter().map(String::as_str).collect();
    let known = matches!(words.as_slice(), ["init"] | ["session-ends", "really" | "cancelled"] | ["start" | "stop" | "restart" | "enable" | "disable", _] | ["php", "status" | "heal" | "ioncube"]
        | ["php", "ini" | "reload" | "ioncube" | "mongodb", _]);
    if !known {
        return None;
    }
    if let ["session-ends", how] = words.as_slice() {
        // What the app does, for the tests.
        session_ends(ctx, &|| *how == "really").iter().for_each(|c| say(&format!("info {}", c.join(" "))));
        return Some(0);
    }
    let mut r = Run::new(ctx);
    let done = match words.as_slice() {
        ["init"] => r.first_setup(),
        ["start", "all"] => r.start_all(),
        ["stop", "all"] => r.stop_all(),
        // What could not be stopped does not keep the rest from coming back.
        ["restart", "all"] => {
            let stopped = r.stop_all();
            r.start_all().and_then(|said| stopped.map(|_| said))
        }
        ["restart", one] => r.one_of("stop", one).map(|said| r.report.ok(said)).and_then(|()| r.one_of("start", one)),
        [verb @ ("start" | "stop"), one] => r.one_of(verb, one),
        [verb, key] if *verb != "php" => r.choose_start(key, *verb == "enable"),
        ["php", what] => match *what {
            "status" => r.php_status(),
            // After a login some workers can fail to load it: once more is enough when the computer is calm again.
            what => match r.php_heal(if what == "heal" { 1 } else { 3 }) {
                Ok((false, text)) if what != "heal" => Err(text),
                done => done.map(|(_, text)| text),
            },
        },
        ["php", what, version] => r.php_version(version).and_then(|v| r.alone(|r| match *what {
            "ini" => r.php_ini(&v).map(|p| p.to_string_lossy().into_owned()),
            "reload" => r.php_reload(&v),
            "ioncube" => r.ioncube(&v),
            _ => r.php_mongodb(&v),
        })),
        _ => return None,
    };
    r.show();
    match &done {
        Ok(text) if text.is_empty() => {}
        Ok(text) => r.report.ok(text),
        Err(why) => why.lines().filter(|l| !l.trim().is_empty()).for_each(|l| r.report.no(l)),
    }
    r.show();
    Some(i32::from(done.is_err()))
}

/// Windows lets no new program start any more, and one that is started all the same shows an error on the user's screen.
pub fn windows_is_ending() -> bool {
    // SAFETY: a plain question.
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

impl Run {
    fn show(&mut self) {
        std::mem::take(&mut self.report).into_text().lines().for_each(say);
    }
    /// Alone with the servers, with the settings as they are then.
    fn alone(&mut self, what: impl FnOnce(&mut Self) -> Done) -> Done {
        self.lock()?;
        self.set = settings(&self.m.home);
        let done = what(self);
        self.unlock();
        done
    }

    // ── everything ──────────────────────────────────────────────────────────

    /// One step of many: said at once, and one that fails does not hold up the rest.
    fn part(&mut self, name: &str, failed: &mut Vec<String>, what: impl FnOnce(&mut Self) -> Done) {
        match self.alone(what) {
            Ok(text) => self.report.ok(text),
            Err(why) => {
                failed.push(name.into());
                why.lines().filter(|l| !l.trim().is_empty()).for_each(|l| self.report.failed(format!("{name}: {l}")));
            }
        }
        self.show();
    }

    /// The web servers first: they don't need PHP to start, and so nothing that is wrong with a PHP takes every site down.
    fn start_all(&mut self) -> Done {
        let mut failed = Vec::new();
        let chosen = self.chosen();
        let wanted = |key: &str| chosen.iter().any(|k| k == key);
        let there = |r: &Self, tool: &str, program: &str| r.m.find(tool, program).is_some();
        if wanted("apache") && there(self, "apache", "httpd.exe") {
            self.part("Apache", &mut failed, |r| r.apache_start());
        }
        if wanted("nginx") && there(self, "nginx", "nginx.exe") {
            self.part("nginx", &mut failed, |r| r.nginx_start());
        }
        for version in self.active_php() {
            if self.php_exe(&version).is_none() {
                self.report.warn(format!("php {version} not installed — bhserve install php@{version}"));
                continue;
            }
            self.part(&format!("PHP {version}"), &mut failed, |r| r.php_start(&version));
        }
        if self.mysql_engine().is_none() {
            if let Some(engine) = self.database_to_start(&chosen) {
                self.part(if engine == "mysql" { "MySQL" } else { "MariaDB" }, &mut failed, |r| r.database_start(engine));
            }
        }
        if wanted("postgresql") && there(self, "postgresql", "postgres.exe") {
            self.part("PostgreSQL", &mut failed, |r| r.postgres_start());
        }
        if wanted("mongodb") && there(self, "mongodb", "mongod.exe") {
            self.part("MongoDB", &mut failed, |r| r.mongo_start());
        }
        for (tool, name) in [("redis", "Redis"), ("memcached", "Memcached"), ("mailpit", "Mailpit")] {
            if wanted(tool) && self.is_installed(tool) {
                self.part(name, &mut failed, |r| r.small_start(tool));
            }
        }
        if failed.is_empty() { Ok(String::new()) } else { Err(format!("not everything started: {}", failed.join(", "))) }
    }

    /// First what can be reached from the internet, then the apps, the servers and the databases.
    fn stop_all(&mut self) -> Done {
        let mut failed = Vec::new();
        for (kind, name) in self.apps() {
            self.part(&format!("{kind} {name}"), &mut failed, |r| match kind {
                "tunnel" => r.tunnel_stop(&name),
                "node-app" => r.node_stop(&name),
                _ => r.python_stop(&name),
            });
        }
        if self.nginx_running() {
            self.part("nginx", &mut failed, |r| r.nginx_stop());
        }
        for version in self.php_versions() {
            if !self.m.running(&format!("php/{version}"), &["php-cgi.exe"]).is_empty() {
                self.part(&format!("PHP {version}"), &mut failed, |r| r.php_stop(&version));
            }
        }
        let runs = |r: &Self, tool: &str, programs: &[&str]| !r.m.running(tool, programs).is_empty();
        if ["mariadb", "mysql"].iter().any(|e| runs(self, e, &["mysqld.exe", "mariadbd.exe"])) {
            self.part("database", &mut failed, |r| r.database_stop(&ENGINES));
        }
        if runs(self, "postgresql", &["postgres.exe"]) {
            self.part("PostgreSQL", &mut failed, |r| r.postgres_stop());
        }
        if runs(self, "mongodb", &["mongod.exe"]) {
            self.part("MongoDB", &mut failed, |r| r.mongo_stop());
        }
        for (tool, program) in [("redis", "redis-server.exe"), ("memcached", "memcached.exe"), ("mailpit", "mailpit.exe")] {
            if runs(self, tool, &[program]) {
                self.part(tool, &mut failed, |r| r.small_stop(tool));
            }
        }
        if runs(self, "apache", &["httpd.exe"]) {
            self.part("Apache", &mut failed, |r| r.apache_stop());
        }
        if failed.is_empty() { Ok("all services stopped".into()) } else { Err(format!("not everything stopped: {}", failed.join(", "))) }
    }

    /// `start nginx`, `nodesite start shop`, in the order they have to be started.
    fn commands_for_all_that_runs(&self) -> Vec<Vec<String>> {
        let all = process_list();
        let runs = |tool: &str, programs: &[&str]| !self.m.ours_in(&all, tool, programs).is_empty();
        let servers: [(&str, &[&str]); 9] = [
            ("apache", &["httpd.exe"]), ("nginx", &["nginx.exe"]), ("mariadb", &["mysqld.exe", "mariadbd.exe"]), ("mysql", &["mysqld.exe"]),
            ("postgresql", &["postgres.exe"]), ("mongodb", &["mongod.exe"]), ("redis", &["redis-server.exe"]), ("memcached", &["memcached.exe"]), ("mailpit", &["mailpit.exe"]),
        ];
        let servers = servers.iter().filter(|(tool, programs)| runs(tool, programs)).map(|(tool, _)| tool.to_string());
        let php = self.php_versions().into_iter().filter(|v| runs(&format!("php/{v}"), &["php-cgi.exe"])).map(|v| format!("php@{v}"));
        let mut v: Vec<Vec<String>> = servers.chain(php).map(|s| vec!["start".into(), s]).collect();
        // What is open to the internet comes last, and only when it was: a tunnel that ended by itself left its file.
        let open = |kind: &str, name: &str| kind != "tunnel" || self.m.started_by(&format!("tunnel-{name}.pid")).is_some();
        v.extend(self.apps().into_iter().rev().filter(|(kind, name)| open(kind, name)).map(|(kind, name)| vec![match kind { "node-app" => "nodesite", "python-app" => "pysite", _ => "tunnel" }.into(), "start".into(), name]));
        v
    }

    /// The tunnels and apps that run: what they are, and the name.
    fn apps(&self) -> Vec<(&'static str, String)> {
        let names = |dir: &str, start: &str, end: &str| -> Vec<String> {
            let all = std::fs::read_dir(self.home(dir)).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned());
            let mut v: Vec<String> = all.filter_map(|n| n.strip_prefix(start)?.strip_suffix(end).map(str::to_string)).collect();
            v.sort();
            v
        };
        let runs = |file: String| self.m.app(&format!("{file}.json")).is_some();
        let tunnels = names("run", "tunnel-", ".pid").into_iter().map(|n| ("tunnel", n));
        let node = names("node-sites", "", ".json").into_iter().filter(|n| runs(format!("nodesite-{n}-frontend")) || runs(format!("nodesite-{n}-backend"))).map(|n| ("node-app", n));
        let python = names("py-sites", "", ".json").into_iter().filter(|n| runs(format!("pysite-{n}"))).map(|n| ("python-app", n));
        tunnels.chain(node).chain(python).collect()
    }

    // ── one of them ─────────────────────────────────────────────────────────

    fn one_of(&mut self, verb: &str, name: &str) -> Done {
        let start = verb == "start";
        if TOOLS.contains(&name) {
            return Ok(format!("{name} is a tool — {}", if start { "ready once it is installed" } else { "nothing to stop" }));
        }
        let name = match name { "postgres" => "postgresql", "httpd" => "apache", n => n };
        if name.starts_with("php") {
            let version = self.php_version(name)?;
            return self.alone(|r| if start { r.php_start(&version) } else { r.php_stop(&version) });
        }
        if !KEYS.contains(&name) {
            return Err(format!("don't know how to {verb} '{name}'"));
        }
        self.alone(|r| {
            // Asked here: until now another command could still be starting one. Stopping ends whichever runs.
            let other = match name { "mysql" => "mariadb", "mariadb" => "mysql", _ => "" };
            let runs = |e: &str| !r.m.running(e, &["mysqld.exe", "mariadbd.exe"]).is_empty();
            if !start && !other.is_empty() && !runs(name) && runs(other) {
                return Ok(format!("{name} is not running ({other} is)"));
            }
            r.command(&[name, verb])
        })
    }

    /// "8.4", "php8.4", "php@8.4", and "php" or "default" for the default one → "8.4".
    fn php_version(&self, name: &str) -> Result<String, String> {
        let name = name.strip_prefix("php").map(|v| v.trim_start_matches('@')).unwrap_or(name);
        let version = if matches!(name, "" | "default") { self.set.php_version("php") } else { name.to_string() };
        if is_php_key(&format!("php@{version}")) { Ok(version) } else { Err(format!("unknown PHP version '{version}'")) }
    }
    /// The versions that are there, also those BHServe no longer offers.
    pub fn php_versions(&self) -> Vec<String> {
        let all = self.m.bins.iter().filter_map(|b| std::fs::read_dir(b.join("php")).ok()).flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned());
        let mut v: Vec<String> = all.filter(|n| is_php_key(&format!("php@{n}")) && self.php_exe(n).is_some()).collect();
        v.sort_by(|a, b| b.cmp(a));
        v.dedup();
        v
    }
    /// The default version, those the sites use, and those the user chose.
    pub fn active_php(&self) -> Vec<String> {
        let mut v = vec![self.set.php_version("php")];
        let used = sites(&self.home("nginx/sites")).into_iter().filter(|(_, _, on)| *on).filter_map(|(_, file, _)| {
            let text = read(file)?;
            let version: String = text.split_once("php=php")?.1.trim_start_matches('@').chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            is_php_key(&format!("php@{version}")).then_some(version)
        });
        let starred = self.chosen().into_iter().filter_map(|k| Some(k.strip_prefix("php@")?.to_string())).filter(|n| is_php_key(&format!("php@{n}")) && self.php_exe(n).is_some());
        for version in used.chain(starred) {
            if !v.contains(&version) {
                v.push(version);
            }
        }
        v
    }
    fn is_installed(&self, key: &str) -> bool {
        match key {
            "mysql" | "mariadb" => ["mysqld.exe", "mariadbd.exe"].iter().any(|p| self.m.find(key, p).is_some()),
            "redis" => self.m.find(key, "redis-server.exe").is_some(),
            _ => self.m.find(key, &format!("{key}.exe")).is_some(),
        }
    }
    /// With both installed and chosen it is the one started last, else the only one with databases.
    fn database_to_start(&self, chosen: &[String]) -> Option<&'static str> {
        let mut left = vec!["mariadb", "mysql"];
        left.retain(|e| chosen.iter().any(|k| k == e) && self.is_installed(e));
        let last = read(self.home("config/db-engine")).unwrap_or_default();
        let used: Vec<&str> = left.iter().copied().filter(|e| self.mysql_folder(e).join("mysql").is_dir()).collect();
        let pick = left.iter().find(|e| **e == last.trim()).or(match used.as_slice() { [one] => left.iter().find(|e| *e == one), _ => None });
        pick.or(left.first()).copied()
    }

    // ── what starts by itself ───────────────────────────────────────────────

    fn chosen(&self) -> Vec<String> {
        if let Some(list) = read(self.home("config/enabled")) {
            return list.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        }
        [php_key(&self.set.default_php), "nginx".into(), "mysql".into(), "mariadb".into()].into()
    }
    fn choose_start(&mut self, key: &str, on: bool) -> Done {
        if !KEYS.contains(&key) && !key.strip_prefix("php@").is_some_and(|v| PHP_VERSIONS.contains(&v)) {
            return Err(format!("unknown service: {key}"));
        }
        let _one = files::lock(&self.m.home, "files.lock").map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        self.set = settings(&self.m.home);
        let mut list = self.chosen();
        let before = list.clone();
        list.retain(|k| k != key);
        let mut said = format!("{key} won't auto-start");
        if on {
            list.push(key.into());
            said = format!("{key} will auto-start");
            // They use the same port: only one of them can be the one that starts.
            if let Some(other) = match key { "mysql" => Some("mariadb"), "mariadb" => Some("mysql"), _ => None } {
                self.choose(key);
                list.retain(|k| k != other);
                if before.iter().any(|k| k == other) && self.is_installed(other) {
                    self.report.info(format!("{other} won't: both use the same port"));
                }
            }
        }
        self.write(&self.home("config/enabled"), &(list.join("\n") + "\n"))?;
        Ok(said)
    }

    // ── the first setup ─────────────────────────────────────────────────────

    fn first_setup(&mut self) -> Done {
        for dir in ["config", "bin", "nginx/sites", "run", "logs", "sites", "certs", "tmp/client_body", "tmp/proxy", "tmp/fastcgi", "tmp/uwsgi", "tmp/scgi"] {
            make_folder(Some(&self.home(dir)))?;
        }
        let _one = files::lock(&self.m.home, "files.lock").map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        let file = self.home("config/bhserve.json");
        if file.is_file() {
            self.report.ok(format!("config already exists: {}", file.display()));
        } else {
            let s = settings(&self.m.home);
            let text = serde_json::to_string_pretty(&json!({
                "tld": s.tld, "http_port": s.http_port, "https_port": s.https_port, "default_php": s.default_php.trim_start_matches("php@"),
                "default_web": s.default_web, "sites_root": s.sites_root,
                // The app's own.
                "autostart": false, "minimize_to_tray": true, "dashboard_page_size": 10, "sites_page_size": 15,
                "databases_page_size": 15, "apps_page_size": 15, "auto_update": true, "start_services_on_launch": false,
                "root_password": "",
            }));
            let mut c = Change::default();
            c.write(&file, &text.map_err(|e| e.to_string())?).map_err(|e| format!("could not write {}: {e}", file.display()))?;
            c.keep();
            self.report.ok(format!("wrote default config: {}", file.display()));
        }
        self.alone(|r| r.nginx_files().map(|()| String::new()))?;
        Ok(format!("directories ready under {}", self.m.home.display()))
    }
}

// ── the end of the session ──────────────────────────────────────────────────

/// Windows gives us about five seconds and then names what still runs, with a button to end it. The databases are asked to
/// close their files, everything else has nothing to lose. No other program is started for it: Windows would refuse.
/// `ends`: false when the user kept Windows running after all. The answer is what brings back everything that ran: the words
/// for bhserve.exe, one command each.
pub fn session_ends(ctx: &Ctx, ends: &dyn Fn() -> bool) -> Vec<Vec<String>> {
    let r = Run::only_look(ctx);
    let ran = r.commands_for_all_that_runs();
    let m = &r.m;
    // A start that is under way sees itself that Windows ends.
    let databases = || -> Vec<u32> {
        let all = process_list();
        [("mariadb", &["mysqld.exe", "mariadbd.exe"][..]), ("mysql", &["mysqld.exe"]), ("postgresql", &["postgres.exe"]), ("mongodb", &["mongod.exe"])]
            .iter()
            .flat_map(|(tool, programs)| m.ours_in(&all, tool, programs))
            .collect()
    };
    let asked = databases();
    for pid in &asked {
        // Each hears only its own.
        let _ = ask_mysql_to_stop(*pid) || tell(&format!("Global\\Mongo_{pid}"));
    }
    let postgres = read(m.home.join("pgdata/postmaster.pid")).and_then(|t| t.lines().next()?.trim().parse::<u32>().ok());
    if let Some(pid) = postgres.filter(|p| m.ours(*p, "postgresql")) {
        ask_postgres_to_stop(pid);
    }

    let apps = || -> Vec<u32> { std::fs::read_dir(m.home.join("run")).into_iter().flatten().flatten().filter_map(|f| m.started_by(&f.file_name().to_string_lossy())).collect() };
    end_group(&apps().into_iter().filter(|p| !asked.contains(p)).collect::<Vec<_>>(), &|p| apps().contains(&p));
    let ours = || -> Vec<u32> { process_list().iter().filter(|p| !p.name.starts_with("bhserve") && m.any_of_ours(p.pid)).map(|p| p.pid).collect() };
    end_group(&ours().into_iter().filter(|p| !asked.contains(p)).collect::<Vec<_>>(), &|p| m.any_of_ours(p));
    if !asked.is_empty() {
        wait_for(Duration::from_secs(3), || databases().is_empty() || !ends());
    }
    // What is left, and what somebody started in the meantime.
    if ends() {
        end_group(&ours(), &|p| m.any_of_ours(p));
    } else {
        // They were asked and will go: starting them before that would find them "already running".
        wait_for(Duration::from_secs(60), || databases().is_empty());
    }
    ran
}

/// MariaDB and MySQL wait for this event, as `mysqladmin shutdown` and Windows' services do. Another session's server does
/// not hear it. True: it was told.
pub fn ask_mysql_to_stop(pid: u32) -> bool {
    tell(&format!("MySQLShutdown{pid}"))
}
/// Set an event another program waits for. False: nobody waits for it.
fn tell(event: &str) -> bool {
    let name: Vec<u16> = event.encode_utf16().chain([0]).collect();
    // SAFETY: an ended string; the handle is checked and closed once.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if event.is_null() {
            return false;
        }
        let told = SetEvent(event) != 0;
        windows_sys::Win32::Foundation::CloseHandle(event);
        told
    }
}
/// What `pg_ctl stop -m fast` does: signal 2 through the server's own pipe.
fn ask_postgres_to_stop(pid: u32) {
    let ask = std::thread::Builder::new().spawn(move || {
        let pipe = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\pgsignal_{pid}"));
        let _ = pipe.and_then(|mut p| p.write_all(&[2]).and_then(|()| p.read_exact(&mut [0])));
    });
    // One that does not answer holds up nothing.
    wait_for(Duration::from_millis(700), || ask.as_ref().map_or(true, |t| t.is_finished()));
}
