//! Starting and stopping on Windows. bhserve.exe calls it and says the messages to the user (see [`crate::report`]):
//!   bhserve-engine _run -- nginx start
//!
//! What PHP needs before it starts is in win_php.rs, everything at once in win_all.rs.

use crate::change::Change;
use crate::report::Report;
use crate::site::public_address;
use crate::win_all::windows_is_ending;
use crate::win_processes::{ask, port_open, prepare, quiet, remove, wait_for, Machine};
use crate::win_rules::{is_name, node_site, php_port, python_site, with_port, Settings, Vhost};
use crate::win_text::{crlf, slashes, Place, APACHE_PORT};
use crate::windows::{read, settings};
use crate::win_servers::ENGINES;
use crate::{files, Ctx, Output};
use serde_json::{json, Value};
use std::fs::File;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

pub struct Run {
    pub m: Machine,
    pub set: Settings,
    pub report: Report,
    /// One start or stop at a time: two at once would start it twice, and the first one would be forgotten.
    lock: Option<File>,
    /// The list of certificate authorities: not asked for again in one command.
    pub asked_certificates: bool,
}

const ENDING: &str = "Windows is shutting down";

/// Also asked by one that waited for another command, or that comes after others in "start all".
pub fn may_start() -> Result<(), String> {
    if windows_is_ending() { Err(ENDING.into()) } else { Ok(()) }
}

/// What to tell the user, or why it did not work.
pub type Done = Result<String, String>;

/// None: not a command that has moved, bhserve.exe does all of it.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<Output> {
    let words: Vec<&str> = args.strip_prefix(&["--".to_string()])?.iter().map(String::as_str).collect();
    let known = matches!(words.as_slice(), ["nginx", "test" | "start" | "stop" | "reload" | "restart"] | ["apache", "start" | "stop" | "reload"]
        | ["redis" | "memcached" | "mailpit" | "mariadb" | "mysql" | "postgresql" | "mongodb", "start" | "stop"] | ["database", "stop"]
        | ["php" | "node" | "python" | "tunnel", "start" | "stop", _]);
    if !known {
        return None;
    }
    let mut r = Run::new(ctx);
    let done = r.lock().and_then(|()| {
        // The settings can have changed while we waited.
        r.set = settings(&ctx.home);
        r.command(&words)
    });
    let good = done.is_ok();
    match &done {
        Ok(text) => r.report.ok(text),
        Err(why) => why.lines().filter(|l| !l.trim().is_empty()).for_each(|l| r.report.no(l)),
    }
    Some(Output { code: i32::from(!good), stdout: r.report.into_text().into_bytes(), stderr: Vec::new() })
}

impl Run {
    pub fn new(ctx: &Ctx) -> Run {
        prepare();
        Run::only_look(ctx)
    }
    /// For the app itself, which goes on afterwards: nothing is started with it.
    pub fn only_look(ctx: &Ctx) -> Run {
        Run { m: Machine::new(ctx), set: settings(&ctx.home), report: Report::default(), lock: None, asked_certificates: false }
    }
    pub fn lock(&mut self) -> Result<(), String> {
        if self.lock.is_none() {
            let one = files::lock(&self.m.home, "programs.lock").map_err(|e| format!("another start or stop can't be waited for: {e}"))?;
            self.lock = Some(one);
        }
        Ok(())
    }
    pub fn unlock(&mut self) {
        self.lock = None;
    }

    pub fn command(&mut self, words: &[&str]) -> Done {
        // Also for one that waited for another command until now.
        if !words.contains(&"stop") {
            may_start()?;
        }
        match words {
            ["nginx", "test"] => self.nginx_files().and_then(|()| self.nginx_test()).map(|()| "nginx accepts its settings".into()),
            ["nginx", "start"] => self.nginx_start(),
            ["nginx", "stop"] => self.nginx_stop(),
            ["nginx", "reload"] => self.nginx_reload(),
            ["nginx", _] => self.nginx_restart(),
            ["apache", "start"] => self.apache_start(),
            ["apache", "stop"] => self.apache_stop(),
            ["apache", _] => self.apache_reload(),
            ["php", "start", version] => self.php_start(version),
            ["php", _, version] => self.php_stop(version),
            ["node", "start", name] => self.node_start(name),
            ["node", _, name] => self.node_stop(name),
            ["python", "start", name] => self.python_start(name),
            ["python", _, name] => self.python_stop(name),
            ["tunnel", "start", name] => self.tunnel_start(name),
            ["tunnel", _, name] => self.tunnel_stop(name),
            [engine @ ("mariadb" | "mysql"), "start"] => self.database_start(engine),
            ["database", _] => self.database_stop(&ENGINES),
            [engine @ ("mariadb" | "mysql"), _] => self.database_stop(&[engine]),
            ["postgresql", "start"] => self.postgres_start(),
            ["postgresql", _] => self.postgres_stop(),
            ["mongodb", "start"] => self.mongo_start(),
            ["mongodb", _] => self.mongo_stop(),
            [tool, "start"] => self.small_start(tool),
            [tool, _] => self.small_stop(tool),
            _ => Err("unknown command".into()),
        }
    }

    // ── files ───────────────────────────────────────────────────────────────

    pub fn home(&self, path: &str) -> PathBuf {
        path.split('/').fold(self.m.home.clone(), |p, part| p.join(part))
    }
    pub fn place(&self) -> Place {
        Place { home: slashes(&self.m.home.to_string_lossy()), http: self.set.http_port, https: self.set.https_port }
    }
    /// A file of ours, whole or not at all. (Files a program writes back to go with its run file, below.)
    pub fn write(&self, path: &Path, text: &str) -> Result<(), String> {
        let mut c = Change::default();
        make_folder(path.parent())?;
        c.write(path, &crlf(text)).map_err(|e| format!("could not write {}: {e}", path.display()))?;
        c.keep();
        Ok(())
    }
    fn note(&self, name: &str, text: &str) -> Result<(), String> {
        make_folder(Some(&self.home("run")))?;
        // Written in one go and not moved there: its time tells when the program was started.
        std::fs::write(self.m.run_file(name), text).map_err(|e| format!("could not write {}: {e}", self.m.run_file(name).display()))
    }
    /// Start a program that stays, and write down which one it is. One that can't be found again could never be stopped.
    pub fn launch(&self, mut c: Command, what: &str, name: &str, note: impl Fn(u32) -> String) -> Result<Child, String> {
        may_start()?;
        let mut child = c.spawn().map_err(|e| format!("{what} could not be started: {e}"))?;
        if let Err(why) = self.note(name, &note(child.id())) {
            let _ = child.kill();
            let _ = child.wait();
            remove(&self.m.run_file(name));
            return Err(why);
        }
        Ok(child)
    }

    // ── nginx ───────────────────────────────────────────────────────────────

    pub fn nginx_running(&self) -> bool {
        !self.m.running("nginx", &["nginx.exe"]).is_empty()
    }
    /// nginx's main file and all it needs beside it.
    pub fn nginx_files(&self) -> Result<(), String> {
        let place = self.place();
        // nginx opens its own logs\error.log before it reads its settings.
        for dir in ["logs", "run", "tmp", "nginx/logs", "nginx/sites", "nginx/conf"] {
            make_folder(Some(&self.home(dir)))?;
        }
        // Copies in a folder that stays: site files name them, and an update removes the old nginx folder.
        if let Some(from) = self.m.find("nginx", "nginx.exe").and_then(|e| Some(e.parent()?.join("conf"))) {
            for name in ["fastcgi_params", "mime.types"] {
                if let Some(text) = files::text(from.join(name)) {
                    self.write(&self.home("nginx/conf").join(name), &text)?;
                }
            }
        }
        for (_, file, on) in crate::win_rules::sites(&self.home("nginx/sites")) {
            if let Some(text) = files::text(&file).filter(|_| on) {
                let new = place.healed(&text);
                if new != text {
                    self.write(&file, &new)?;
                }
            }
        }
        self.write(&self.home("nginx/nginx.conf"), &place.nginx_main())
    }
    fn nginx(&self, exe: &Path) -> Command {
        let dir = format!("{}/nginx", self.place().home);
        let mut c = quiet(exe);
        c.arg("-p").arg(&dir).arg("-c").arg(format!("{dir}/nginx.conf"));
        c
    }
    /// Without nginx nothing can judge its files: then they are fine.
    pub fn nginx_test(&self) -> Result<(), String> {
        let Some(exe) = self.m.find("nginx", "nginx.exe") else { return Ok(()) };
        let mut c = self.nginx(&exe);
        c.arg("-t");
        let said = ask(c, "", Duration::from_secs(60));
        // A port that is taken fails the whole test: only the settings count.
        if said.text().contains("syntax is ok") { Ok(()) } else { Err(said.text()) }
    }
    /// The master in the pid file, if that number still belongs to our nginx. The file can be old: `nginx -s stop` would
    /// then signal whatever program has the number now.
    fn nginx_master(&self) -> bool {
        let pid = read(self.m.run_file("nginx.pid")).and_then(|t| t.trim().parse().ok());
        pid.is_some_and(|p| self.m.ours(p, "nginx"))
    }

    pub fn nginx_start(&mut self) -> Done {
        may_start()?;
        self.nginx_files()?;
        let exe = self.m.find("nginx", "nginx.exe").ok_or("nginx not installed — run: bhserve install nginx")?;
        if self.nginx_running() {
            return Ok("nginx already running".into());
        }
        self.nginx_test().map_err(|e| format!("nginx config test failed:\n{e}"))?;
        let mut child = self.nginx(&exe).spawn().map_err(|e| format!("nginx could not be started: {e}"))?;
        // It writes its pid file itself, when it has its ports.
        let up = wait_for(Duration::from_secs(5), || self.nginx_master() || !matches!(child.try_wait(), Ok(None)));
        if up && matches!(child.try_wait(), Ok(None)) {
            return Ok("nginx started".into());
        }
        let port = self.set.http_port;
        Err(if port_open(port.into()) {
            format!("nginx failed to start: another program already uses port {port}. Stop it, or choose another port in Settings")
        } else {
            "nginx failed to start (see logs/nginx-error.log)".into()
        })
    }
    pub fn nginx_stop(&mut self) -> Done {
        if let Some(exe) = self.m.find("nginx", "nginx.exe").filter(|_| self.nginx_master()) {
            let mut c = self.nginx(&exe);
            c.args(["-s", "stop"]);
            ask(c, "", Duration::from_secs(15));
            wait_for(Duration::from_secs(3), || !self.nginx_running());
        }
        // Whatever is left of ours (an older start, no pid file): a later start must not find it running, or a changed
        // certificate or setting would never take effect.
        if !self.m.end_all("nginx", &["nginx.exe"]) {
            return Err("nginx could not be stopped".into());
        }
        remove(&self.m.run_file("nginx.pid"));
        Ok("nginx stopped".into())
    }
    pub fn nginx_reload(&mut self) -> Done {
        self.nginx_files()?;
        let Some(exe) = self.m.find("nginx", "nginx.exe").filter(|_| self.nginx_running()) else { return Ok("nginx is not running".into()) };
        self.nginx_test().map_err(keeps("nginx"))?;
        if self.nginx_master() {
            let mut c = self.nginx(&exe);
            c.args(["-s", "reload"]);
            if ask(c, "", Duration::from_secs(30)).good {
                return Ok("nginx reloaded".into());
            }
        }
        self.nginx_restart()
    }
    /// After a new certificate: old workers would keep showing the previous one on open connections.
    pub fn nginx_restart(&mut self) -> Done {
        self.nginx_files()?;
        self.nginx_test().map_err(keeps("nginx"))?;
        self.nginx_stop()?;
        self.nginx_start()
    }

    // ── Apache ──────────────────────────────────────────────────────────────

    pub fn apache_running(&self) -> bool {
        !self.m.running("apache", &["httpd.exe"]).is_empty() && port_open(APACHE_PORT.into())
    }
    fn apache_conf(&self) -> PathBuf {
        self.home("apache/httpd.conf")
    }
    fn apache_files(&self, exe: &Path) -> Result<(), String> {
        let server = exe.parent().and_then(Path::parent).ok_or("Apache's folder is not complete")?;
        for dir in ["apache/sites", "logs", "run"] {
            make_folder(Some(&self.home(dir)))?;
        }
        self.write(&self.apache_conf(), &self.place().apache_main(&server.to_string_lossy()))
    }
    /// Without Apache nothing can judge its files: then they are fine.
    pub fn apache_test(&self) -> Result<(), String> {
        let Some(exe) = self.m.find("apache", "httpd.exe") else { return Ok(()) };
        self.apache_files(&exe)?;
        let mut c = quiet(&exe);
        c.arg("-t").arg("-f").arg(slashes(&self.apache_conf().to_string_lossy()));
        let said = ask(c, "", Duration::from_secs(60));
        if said.text().contains("Syntax OK") { Ok(()) } else { Err(said.text()) }
    }
    /// Apache's site files name PHP's folder, which changes with an update. True: one of them is new.
    fn apache_heal(&self) -> bool {
        let mut changed = false;
        for (name, _, _) in crate::win_rules::sites(&self.home("apache/sites")) {
            let file = self.home("apache/sites").join(format!("{name}.conf"));
            let Some(site) = self.site(&name).filter(|s| s.v.kind == "apache" && !s.v.root.is_empty()) else { continue };
            // Its PHP is not there now: the file has to be right when it is back.
            if self.php_exe(&self.set.php_version(&site.v.php)).is_none() {
                continue;
            }
            let text = crlf(&self.apache_text(&site));
            if files::text(&file).is_some_and(|old| old != text) {
                changed |= self.write(&file, &text).is_ok();
            }
        }
        changed
    }

    pub fn apache_start(&mut self) -> Done {
        may_start()?;
        let exe = self.m.find("apache", "httpd.exe").ok_or("Apache not installed (no httpd.exe)")?;
        self.apache_files(&exe)?;
        let healed = self.apache_heal();
        if self.apache_running() {
            if !healed {
                return Ok("apache already running".into());
            }
            self.apache_test().map_err(keeps("apache"))?;
            self.apache_stop()?;
        }
        self.apache_test().map_err(|e| format!("apache config test failed:\n{e}"))?;
        // Not `-k start`, which is about a Windows service.
        let mut c = quiet(&exe);
        c.arg("-f").arg(slashes(&self.apache_conf().to_string_lossy()));
        let mut child = c.spawn().map_err(|e| format!("apache could not be started: {e}"))?;
        wait_for(Duration::from_secs(8), || self.apache_running() || !matches!(child.try_wait(), Ok(None)));
        if matches!(child.try_wait(), Ok(None)) && self.apache_running() {
            return Ok(format!("apache started (:{APACHE_PORT})"));
        }
        Err(if self.m.running("apache", &["httpd.exe"]).is_empty() && port_open(APACHE_PORT.into()) {
            format!("apache failed to start: another program already uses port {APACHE_PORT}")
        } else {
            "apache failed to start (see logs\\apache-error.log)".into()
        })
    }
    pub fn apache_stop(&mut self) -> Done {
        if !self.m.end_all("apache", &["httpd.exe"]) {
            return Err("apache could not be stopped".into());
        }
        remove(&self.m.run_file("httpd.pid"));
        Ok("apache stopped".into())
    }
    pub fn apache_reload(&mut self) -> Done {
        if !self.apache_running() {
            return Ok("apache is not running".into());
        }
        self.apache_heal();
        self.apache_test().map_err(keeps("apache"))?;
        self.apache_stop()?;
        self.apache_start()
    }

    // ── PHP ─────────────────────────────────────────────────────────────────

    pub fn php_exe(&self, version: &str) -> Option<PathBuf> {
        self.m.find(&format!("php/{version}"), "php-cgi.exe")
    }
    pub fn php_running(&self, version: &str) -> bool {
        let run = read(self.m.run_file(&format!("php-{version}.json"))).and_then(|t| serde_json::from_str::<Value>(&t).ok());
        run.and_then(|v| v.get("Pid")?.as_u64()?.try_into().ok()).is_some_and(|p| self.m.ours(p, &format!("php/{version}")))
    }
    pub fn php_start(&mut self, version: &str) -> Done {
        only_version(version)?;
        if self.php_running(version) {
            return Ok(format!("php {version} already running"));
        }
        let exe = self.php_exe(version).ok_or_else(|| format!("php {version} not installed — bhserve install php@{version}"))?;
        self.php_prepare(version)?;
        let port = php_port(version);
        // A php-cgi of ours that we lost track of still has the port: the new one could not start.
        if port_open(port.into()) {
            self.php_stop(version)?;
            if port_open(port.into()) {
                return Err(format!("php {version}: another program already uses port {port}"));
            }
        }
        let more = self.home("php/conf.d").join(version);
        make_folder(Some(&more))?;
        let mut c = quiet(&exe);
        c.arg("-b").arg(format!("127.0.0.1:{port}")).env_clear();
        // Only what a worker needs: a program that started us can have a broken PATH, or things in here that are not for
        // every website to read.
        for k in PHP_KEEPS {
            if let Some(v) = std::env::var_os(k).filter(|v| !v.is_empty()) {
                c.env(k, v);
            }
        }
        let windows = windows_folder();
        let system = windows.join("System32");
        let path = [exe.parent().unwrap_or(Path::new("")), &system, &system.join("Wbem"), &windows].map(|p| p.to_string_lossy().into_owned()).join(";");
        c.env("SystemRoot", &windows).env("windir", &windows).env("Path", path);
        // 12 workers, and the listener never ends by itself. Our folder comes after PHP's usual one (the empty name).
        c.env("PHP_FCGI_CHILDREN", "12").env("PHP_FCGI_MAX_REQUESTS", "0").env("PHP_INI_SCAN_DIR", format!(";{}", more.display()));
        let mut child = self.launch(c, &format!("php {version}"), &format!("php-{version}.json"), |pid| {
            json!({ "Version": version, "Port": port, "Pid": pid }).to_string()
        })?;
        // Until it answers, or a site added now would show an error at first.
        // Right after a login that takes a while.
        let up = wait_for(Duration::from_secs(20), || port_open(port.into()) || !matches!(child.try_wait(), Ok(None)));
        if !matches!(child.try_wait(), Ok(None)) {
            remove(&self.m.run_file(&format!("php-{version}.json")));
            return Err(format!("php {version}: php-cgi stopped right after starting"));
        }
        if !up {
            return Err(format!("php {version} was started, but does not answer on port {port} yet"));
        }
        Ok(format!("php-cgi {version} on :{port}"))
    }
    /// Every php-cgi of this version, not only the one in the run file: one left from an earlier start keeps the port, and
    /// then a "restart" changes nothing.
    pub fn php_stop(&mut self, version: &str) -> Done {
        only_version(version)?;
        if !self.m.end_all(&format!("php/{version}"), &["php-cgi.exe"]) {
            return Err(format!("php-cgi {version} could not be stopped"));
        }
        remove(&self.m.run_file(&format!("php-{version}.json")));
        Ok(format!("php-cgi {version} stopped"))
    }

    // ── Redis, Memcached, Mailpit ───────────────────────────────────────────

    /// Only on this computer (127.0.0.1): none of them asks for a password.
    fn small(&self, tool: &str) -> (&'static str, Vec<i64>, Vec<&'static str>) {
        match tool {
            "redis" => ("redis-server.exe", vec![6379], vec!["--bind", "127.0.0.1", "--protected-mode", "yes", "--port", "6379", "--save", ""]),
            "memcached" => ("memcached.exe", vec![11211], vec!["-l", "127.0.0.1", "-U", "0", "-p", "11211", "-m", "64"]),
            _ => ("mailpit.exe", vec![8025, 1025], vec!["--listen", "127.0.0.1:8025", "--smtp", "127.0.0.1:1025"]),
        }
    }
    pub fn small_start(&mut self, tool: &str) -> Done {
        let (program, ports, args) = self.small(tool);
        let main = ports.first().copied().unwrap_or_default();
        let done = || Ok(match tool { "mailpit" => "mailpit on UI :8025 / SMTP :1025".into(), t => format!("{t} on :{main}") });
        let exe = if tool == "memcached" { self.memcached() } else { self.m.find(tool, program) };
        let exe = exe.ok_or_else(|| format!("{tool} not installed — bhserve {}{tool}", if tool == "mailpit" { "" } else { "install " }))?;
        if !self.m.running(tool, &[program]).is_empty() && port_open(main) {
            return done();
        }
        if let Some(port) = ports.iter().find(|p| port_open(**p)) {
            return Err(format!("{tool} can't start: another program already uses port {port}"));
        }
        let mut c = quiet(&exe);
        c.args(args);
        // Mailpit is a Go program, which ends at once without these; a program that started us can have lost them.
        let windows = windows_folder();
        c.env("SystemRoot", &windows).env("windir", &windows);
        let note = if tool == "mailpit" { json!({ "pid": 0, "ui": 8025, "smtp": 1025 }) } else { json!({ "pid": 0, "port": main }) };
        let mut child = self.launch(c, tool, &format!("{tool}.json"), with_pid(note))?;
        wait_for(Duration::from_secs(8), || port_open(main) || !matches!(child.try_wait(), Ok(None)));
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(format!("{tool} stopped right after starting"));
        }
        if port_open(main) { done() } else { Err(format!("{tool} started but does not answer on port {main}")) }
    }
    /// The archive holds several; a 64-bit one is preferred.
    fn memcached(&self) -> Option<PathBuf> {
        let all = self.m.bins.iter().map(|b| b.join("memcached")).filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten();
        let mut dirs: Vec<PathBuf> = all.map(|f| f.path()).filter(|p| p.is_dir()).collect();
        dirs.retain(|p| p.file_name().is_some_and(|n| ["win64", "x64"].iter().any(|w| n.to_string_lossy().contains(w))));
        dirs.sort();
        dirs.iter().find_map(|d| crate::win_rules::find_program(d, "memcached.exe")).or_else(|| self.m.find("memcached", "memcached.exe"))
    }
    pub fn small_stop(&mut self, tool: &str) -> Done {
        let (program, ..) = self.small(tool);
        if !self.m.end_all(tool, &[program]) {
            return Err(format!("{tool} could not be stopped"));
        }
        remove(&self.m.run_file(&format!("{tool}.json")));
        Ok(format!("{tool} stopped"))
    }

    // ── Node and Python apps ────────────────────────────────────────────────

    pub fn app_settings(&self, dir: &str, name: &str) -> Option<Value> {
        let rules = if dir == "node-sites" { node_site } else { python_site };
        is_name(name).then(|| read(self.home(dir).join(format!("{name}.json"))))?.and_then(|t| rules(&t))
    }

    /// Start an app of the user through cmd.exe, as he would type it. `more`: folders before the usual PATH.
    fn app_start(&self, file: &str, app: &Value, more: &[PathBuf]) -> Result<(), String> {
        let text = |k: &str| app.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (command, folder, port) = (text("Cmd"), text("Dir"), app_port(app));
        if port_open(port) {
            // Not ours, or an app we lost track of: starting a second one on the same port can't work.
            return Err(format!("another program already uses port {port}"));
        }
        if command.trim().is_empty() {
            return Err("no start command".into());
        }
        if !Path::new(&folder).is_dir() {
            return Err(format!("folder not found: {folder}"));
        }
        make_folder(Some(&self.home("logs")))?;
        let log = self.home("logs").join(format!("{file}.log"));
        let mut c = quiet(&windows_folder().join("System32").join("cmd.exe"));
        c.raw_arg(format!("/c \"{} > \"{}\" 2>&1\"", with_port(&command, port), log.display())).current_dir(&folder);
        let old = std::env::var("PATH").unwrap_or_default();
        let path: Vec<String> = more.iter().map(|p| p.to_string_lossy().into_owned()).chain([old]).collect();
        c.env("PATH", path.join(";")).env("PORT", port.to_string()).env("PYTHONUNBUFFERED", "1");
        self.launch(c, "it", &format!("{file}.json"), with_pid(json!({ "pid": 0, "port": port }))).map(|_| ())
    }
    /// The programs of the user's Node version: the default one, else the newest.
    fn node_folder(&self) -> Option<PathBuf> {
        let root = self.home("node");
        let default = root.join("aliases").join("default");
        let exe = Some(default.join("node.exe")).filter(|p| p.is_file()).or_else(|| crate::win_rules::find_program(&root, "node.exe"))?;
        exe.parent().map(Path::to_path_buf)
    }

    pub fn node_start(&mut self, name: &str) -> Done {
        let app = self.app_settings("node-sites", name).ok_or_else(|| format!("no node-app '{name}'"))?;
        let front = app.get("Frontend").cloned().unwrap_or_else(|| json!({}));
        let back = app.get("Backend").filter(|b| b.is_object()).cloned();
        let node: Vec<PathBuf> = self.node_folder().into_iter().collect();
        let parts: Vec<(&str, &Value)> = [("frontend", Some(&front)), ("backend", back.as_ref())].into_iter().filter_map(|(w, p)| Some((w, p?))).collect();
        let mut wrong = Vec::new();
        for (which, part) in &parts {
            let file = format!("nodesite-{name}-{which}");
            if self.m.app(&format!("{file}.json")).is_none() {
                wrong.extend(self.app_start(&file, part, &node).err().map(|e| format!("{which}: {e}")));
            }
        }
        if wrong.is_empty() {
            // The first start compiles and can take longer than this: then it is still "starting".
            let gone = |which: &str, part: &Value| self.m.app(&format!("nodesite-{name}-{which}.json")).is_none() && !port_open(app_port(part));
            wait_for(Duration::from_secs(8), || parts.iter().all(|(_, p)| port_open(app_port(p))) || parts.iter().any(|(w, p)| gone(w, p)));
            wrong.extend(parts.iter().filter(|(w, p)| gone(w, p)).map(|(w, _)| format!("the {w} stopped right after starting — see its log")));
        }
        if !wrong.is_empty() {
            return Err(format!("{name}: {}", wrong.join("; ")));
        }
        let backend = back.map(|b| format!(", backend :{}", app_port(&b))).unwrap_or_default();
        Ok(format!("node-app {name} starting (frontend :{}{backend})", app_port(&front)))
    }
    pub fn node_stop(&mut self, name: &str) -> Done {
        self.app_stop(name, &[("the frontend", format!("nodesite-{name}-frontend.json")), ("the backend", format!("nodesite-{name}-backend.json"))])?;
        Ok(format!("node-app {name} stopped"))
    }
    fn app_stop(&self, name: &str, parts: &[(&str, String)]) -> Result<(), String> {
        if !is_name(name) {
            return Err(format!("invalid site name '{name}'"));
        }
        let left: Vec<&str> = parts.iter().filter(|(_, f)| !self.m.end_app(f, pid_in_json)).map(|(w, _)| *w).collect();
        if left.is_empty() { Ok(()) } else { Err(format!("{name}: {} could not be stopped", left.join(" and "))) }
    }

    pub fn python_start(&mut self, name: &str) -> Done {
        let app = self.app_settings("py-sites", name).ok_or_else(|| format!("no python-app '{name}'"))?;
        let (port, file) = (app_port(&app), format!("pysite-{name}"));
        if self.m.app(&format!("{file}.json")).is_some() {
            return Ok(format!("python-app {name} already running on :{port}"));
        }
        let mut app = app;
        if let Some(o) = app.as_object_mut().filter(|o| !o.contains_key("Cmd")) {
            o.insert("Cmd".into(), "python app.py".into());
        }
        // The project's own environment first: `python` and `flask` are the ones in there.
        let folder = app.get("Dir").and_then(Value::as_str).unwrap_or_default();
        let own = Path::new(folder).join(".venv").join("Scripts");
        let wanted = app.get("Venv").and_then(Value::as_bool).unwrap_or(true) && own.is_dir();
        let ours = self.m.find("python", "python.exe").and_then(|e| Some(e.parent()?.to_path_buf()));
        let more: Vec<PathBuf> = wanted.then_some(own).into_iter().chain(ours).collect();
        self.app_start(&file, &app, &more).map_err(|e| format!("{name}: {e}"))?;
        let gone = || self.m.app(&format!("{file}.json")).is_none() && !port_open(port);
        wait_for(Duration::from_secs(8), || port_open(port) || gone());
        if gone() { Err(format!("{name} stopped right after starting — see its log")) } else { Ok(format!("python-app {name} starting on :{port}")) }
    }
    pub fn python_stop(&mut self, name: &str) -> Done {
        self.app_stop(name, &[("it", format!("pysite-{name}.json"))])?;
        Ok(format!("python-app {name} stopped"))
    }

    // ── tunnels ─────────────────────────────────────────────────────────────

    fn tunnel_start(&mut self, name: &str) -> Done {
        let file = is_name(name).then(|| self.home("nginx/sites").join(format!("{name}.conf"))).filter(|f| f.is_file());
        let text = file.and_then(read).ok_or_else(|| format!("no such site, or it is disabled: {name}"))?;
        let domain = Vhost::parse(&text, "").domain;
        if domain.is_empty() {
            return Err("this site's nginx file has no server_name".into());
        }
        let exe = self.m.find("cloudflared", "cloudflared.exe").ok_or("cloudflared not installed — bhserve tunnel install")?;
        let of = |end: &str| self.m.run_file(&format!("tunnel-{name}.{end}"));
        let pid_file = format!("tunnel-{name}.pid");
        if self.m.started(&pid_file, pid_in_text).is_some() {
            let url = read(of("url")).map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
            return Ok(url.unwrap_or_else(|| "tunnel already running".into()));
        }
        remove(&of("url"));
        make_folder(Some(&self.home("run")))?;
        let log = File::create(of("log")).and_then(|f| Ok((f.try_clone()?, f))).map_err(|e| format!("could not write {}: {e}", of("log").display()))?;
        let secure = text.contains(&format!("listen 127.0.0.1:{} ssl", self.set.https_port));
        let origin = if secure { format!("https://127.0.0.1:{}", self.set.https_port) } else { format!("http://127.0.0.1:{}", self.set.http_port) };
        let mut c = quiet(&exe);
        c.args(["tunnel", "--no-autoupdate", "--url", &origin, "--http-host-header", &domain]).stdout(log.0).stderr(log.1);
        if secure {
            c.arg("--no-tls-verify");
        }
        let mut child = self.launch(c, "the tunnel", &pid_file, |pid| pid.to_string())?;
        let address = || read(of("log")).as_deref().and_then(public_address);
        wait_for(Duration::from_secs(40), || address().is_some() || !matches!(child.try_wait(), Ok(None)));
        if !matches!(child.try_wait(), Ok(None)) {
            remove(&self.m.run_file(&pid_file));
            return Err(format!("tunnel exited early — see {}", of("log").display()));
        }
        match address() {
            Some(url) => {
                std::fs::write(of("url"), &url).map_err(|e| format!("could not write {}: {e}", of("url").display()))?;
                Ok(url)
            }
            None => Ok(format!("tunnel up but no URL yet — check {}", of("log").display())),
        }
    }
    pub fn tunnel_stop(&mut self, name: &str) -> Done {
        if !is_name(name) {
            return Err(format!("invalid site name '{name}'"));
        }
        if !self.m.end_app(&format!("tunnel-{name}.pid"), pid_in_text) {
            return Err(format!("the tunnel of {name} could not be stopped"));
        }
        remove(&self.m.run_file(&format!("tunnel-{name}.url")));
        Ok(format!("tunnel stopped ({name})"))
    }
}

pub fn make_folder(dir: Option<&Path>) -> Result<(), String> {
    let Some(dir) = dir else { return Ok(()) };
    std::fs::create_dir_all(dir).map_err(|e| format!("could not make the folder {}: {e}", dir.display()))
}
fn keeps(server: &'static str) -> impl Fn(String) -> String {
    move |e| format!("{server} refused the new settings and keeps the old ones:\n{e}")
}
/// It becomes part of folder names.
fn only_version(version: &str) -> Result<(), String> {
    if crate::win_rules::is_php_key(&format!("php@{version}")) { Ok(()) } else { Err(format!("unknown PHP version '{version}'")) }
}
pub fn app_port(app: &Value) -> i64 {
    app.get("Port").and_then(Value::as_i64).unwrap_or(0)
}
pub fn with_pid(note: Value) -> impl Fn(u32) -> String {
    move |pid| {
        let mut n = note.clone();
        if let Some(o) = n.as_object_mut() {
            o.insert("pid".into(), pid.into());
        }
        n.to_string()
    }
}
fn pid_in_json(text: &str) -> Option<u32> {
    serde_json::from_str::<Value>(text).ok()?.get("pid")?.as_u64()?.try_into().ok()
}
fn pid_in_text(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}
/// C:\Windows, also when the program that started us lost the variable.
pub fn windows_folder() -> PathBuf {
    let known = ["SystemRoot", "windir"].iter().filter_map(std::env::var_os).map(PathBuf::from).find(|p| p.join("System32").is_dir());
    known.unwrap_or_else(|| r"C:\Windows".into())
}

const PHP_KEEPS: &[&str] = &[
    "SystemDrive", "ComSpec", "PATHEXT", "TEMP", "TMP", "USERPROFILE", "USERNAME", "USERDOMAIN", "HOMEDRIVE", "HOMEPATH", "LOGONSERVER", "APPDATA",
    "LOCALAPPDATA", "ALLUSERSPROFILE", "ProgramData", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "CommonProgramFiles",
    "CommonProgramFiles(x86)", "CommonProgramW6432", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL",
    "PROCESSOR_REVISION", "COMPUTERNAME", "OS",
];
