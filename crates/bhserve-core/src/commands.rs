//! The commands on macOS and Linux, from the first word to the exit code. Which file does what: here starting and
//! stopping, `follow.rs` what comes after a change, `site_commands.rs` sites and HTTPS, `app_commands.rs` Node and Python,
//! `db_commands.rs` databases, `tool_commands.rs` the web tools and the settings, `packages.rs`, `linux.rs` and `mac.rs`
//! the rest. They run as the user; `bhserve-admin` does what needs the administrator. Everything is printed as it happens.

use crate::change::Change;
use crate::follow::Meanwhile;
use crate::processes::{output_of, succeeds, Processes};
use crate::programs::{is_name, Computer, Done, Failed, Run};
use crate::report::{print, Report};
use crate::sites::{write, Sites};
use crate::unix::{app_settings, apache_sites, State};
use crate::{db, files, half, linux, mac, packages, settings, setup, tools, usage, Ctx, NOT_INITIALIZED};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAC: bool = cfg!(target_os = "macos");

/// None: it only reads, and `lib.rs` answers it. Nothing was printed then.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let (verb, rest) = words.split_first()?;
    match *verb {
        "api" | "status" | "doctor" | "logs" => None,
        "help" | "-h" | "--help" => {
            print(usage::ALL.as_bytes());
            Some(0)
        }
        _ => Some(whole(ctx, verb, rest, &words)),
    }
}

/// Not all of the words: a password can be among them.
fn whole(ctx: &Ctx, verb: &str, rest: &[&str], words: &[&str]) -> i32 {
    let mut report = Report::default();
    let refused = |mut report: Report, why: &str| { report.no(why); report.show(); 1 };
    if !usage::is_verb(verb) && !(cfg!(debug_assertions) && verb == "_test") {
        report.no(format!("bhserve {verb} — not a command"));
        report.show();
        print(usage::ALL.as_bytes());
        return 1;
    }
    let Some(home_text) = ctx.home.to_str() else { return refused(report, "BHServe's folder has a name that is not valid text (UTF-8)") };
    let Some(folder) = std::env::current_exe().ok().and_then(|p| Some(p.canonicalize().ok()?.parent()?.to_path_buf())) else {
        return refused(report, "BHServe does not find its own folder — install it again");
    };
    let first = matches!(verb, "init" | "bootstrap") || (!MAC && (verb.starts_with("self") || taken_back(words)));
    if !ctx.initialized() && !first {
        return refused(report, NOT_INITIALIZED);
    }
    // Guessing here could start the wrong servers, or ask for ports nobody wants.
    let config = match ctx.initialized().then(|| settings::read(&ctx.home)) {
        None => serde_json::json!({}),
        Some(Ok(config)) => config,
        // What is taken back before the package goes needs none of them, and looking at them must be possible.
        Some(Err(_)) if taken_back(words) || matches!(words, ["config"] | ["config", "show"]) => serde_json::json!({}),
        Some(Err(why)) => return refused(report, &format!("BHServe's settings: {why}")),
    };
    let state = State::new(ctx, config);
    let run = Run { home: &ctx.home, home_text, computer: Computer::of(&state), report, lock: None };
    let mut work = Work { ctx, folder, socket: None, permit: linux::Asked::default(), meanwhile: Meanwhile::default(), run, state };
    let done = work.command(verb, rest, words);
    i32::from(work.follow().and(done).is_err())
}

/// Linux: what the package's removal asks for.
fn taken_back(words: &[&str]) -> bool {
    !MAC && matches!(words, ["loginitem", "disable"] | ["helper", "uninstall"])
}

pub(crate) struct Work<'a> {
    pub ctx: &'a Ctx,
    /// Where this program is, with the files it brings along.
    folder: PathBuf,
    pub state: State<'a>,
    pub run: Run<'a>,
    /// Where the database listens. Asked again after one was started or stopped.
    pub socket: Option<String>,
    pub permit: linux::Asked,
    pub meanwhile: Meanwhile,
}

/// What `start` and `stop` take.
enum What {
    All,
    Nginx,
    Apache,
    Php(String),
    /// A database, a cache or Mailpit.
    Service(String),
    /// The names (`*.test`) and OpenLiteSpeed.
    Other(&'static str),
    Tool,
}

impl Work<'_> {
    fn command(&mut self, verb: &str, rest: &[&str], words: &[&str]) -> Done {
        match (verb, rest) {
            ("init", []) => self.init(),
            ("config", _) => self.settings(rest),
            ("site", _) => self.site(rest),
            ("secure" | "unsecure" | "resecure", [domain]) => self.https(verb, domain),
            ("db", _) => self.databases(rest),
            ("node", _) => self.node(rest),
            ("nodesite", _) => self.node_site(rest),
            ("pysite", _) => self.python_site(rest),
            ("pma", _) => self.web_tool("phpmyadmin", rest),
            ("adminer", _) => self.web_tool("adminer", rest),
            ("mailpit", [] | ["setup"]) => self.mailpit(),
            ("tunnel", ["start", name]) => self.tunnel_start(name),
            ("tunnel", ["stop", name]) => self.tunnel_stop(name),
            ("tunnel", ["install"]) => self.cloudflared(),
            ("php", ["mongodb"]) => self.php_mongodb("default"),
            ("php", ["mongodb", version]) => self.php_mongodb(version),
            ("reload", []) => if MAC { self.step(|w| w.run.nginx_reload()) } else { self.web_follows() },
            ("enable", [key]) => self.enable(key, true),
            ("disable", [key]) => self.enable(key, false),
            ("bootstrap", _) if MAC => self.core_stack(),
            #[cfg(debug_assertions)]
            ("_test", _) => self.part(rest),
            _ if linux::known(words) => self.linux(words),
            _ if mac::known(words) => self.mac(words),
            _ if packages::known(words) => self.packages(words),
            ("start" | "stop" | "restart", []) => self.all_or_one(verb, "all"),
            ("start" | "stop" | "restart", [what]) => self.all_or_one(verb, what),
            _ => self.wrong_words(verb),
        }
    }
    /// For the tests: one part of a command alone. A release has no such word.
    #[cfg(debug_assertions)]
    fn part(&mut self, words: &[&str]) -> Done {
        match words {
            ["files", words @ ..] => self.files(words),
            ["get", words @ ..] => self.get(words),
            ["db", words @ ..] => self.database(words),
            ["php", key] => self.php_write(key),
            ["apache"] => self.step(|w| w.run.apache_reload()),
            ["names"] => self.names(),
            ["web"] => self.web_now(),
            ["ols"] => self.tell_ols(),
            ["adminer", how] => self.adminer_files(how),
            ["adminer-login"] => self.adminer_login(),
            _ => self.run.refuse("no such part"),
        }
    }
    /// They are not the words of any command.
    pub fn wrong_words(&mut self, verb: &str) -> Done {
        self.run.refuse(usage::of(verb))
    }

    /// One step: alone with the servers, and shown when it is done.
    pub fn step(&mut self, what: impl FnOnce(&mut Self) -> Done) -> Done {
        match files::lock(&self.ctx.home, "programs.lock") {
            Ok(one) => self.run.lock = Some(one),
            Err(e) => return self.run.refuse(format!("another start or stop can't be waited for: {e}")),
        }
        let done = what(self);
        self.run.lock = None;
        self.state.processes = Processes::now();
        self.show();
        done
    }

    fn what(&self, name: &str) -> Option<What> {
        Some(match name {
            "all" => What::All,
            "nginx" => What::Nginx,
            "apache" | "httpd" => What::Apache,
            "dnsmasq" => What::Other("dnsmasq"),
            "ols" | "openlitespeed" if !MAC => What::Other("ols"),
            "python" | "fnm" => What::Tool,
            "mariadb" | "mysql" | "mongodb" | "redis" | "memcached" | "mailpit" => What::Service(name.into()),
            _ if name.starts_with("postgresql@") => What::Service(name.into()),
            _ if name.starts_with("php@") || name == "php" => What::Php(if MAC || name != "php" { name.into() } else { self.state.default_php() }),
            _ => What::Php(format!("php@{}", name.strip_prefix("php")?)),
        })
    }

    /// Before its package goes.
    pub fn stop_one(&mut self, key: &str) -> Done {
        match self.what(key) {
            Some(What::Other(_) | What::Tool | What::All) | None => Ok(()),
            Some(what) => {
                self.stop(key, &what)?;
                // Homebrew says "stopped" before the server is.
                if self.wait_until_stopped(&what) { Ok(()) } else { Err(Failed) }
            }
        }
    }

    pub fn all_or_one(&mut self, verb: &str, name: &str) -> Done {
        // One command can do this several times. Whether the user said no is remembered longer.
        self.permit.anew(verb == "restart");
        let Some(what) = self.what(name) else { return self.run.refuse(format!("{verb}: unknown target {name}")) };
        if let What::Php(key) = &what {
            if !settings::is_php_key(key) {
                return self.run.refuse(format!("unknown PHP version: {key}"));
            }
        }
        let back = match &what {
            What::All | What::Nginx | What::Apache | What::Php(_) => self.not_as_root(verb, &what)?,
            _ => Ok(()),
        };
        let nginx_again = matches!(what, What::Nginx) || (matches!(what, What::All) && self.chosen("nginx"));
        if verb == "restart" && nginx_again && !self.may_start_again() {
            return self.run.refuse("nothing was stopped: it runs as before");
        }
        let mut stopped = if verb == "start" { Ok(()) } else { self.stop(name, &what) };
        if verb == "stop" {
            return stopped.and(back);
        }
        if verb == "restart" && !self.wait_until_stopped(&what) {
            stopped = self.run.refuse(match what { What::All => "not all of it stopped: some still run as before".into(), _ => format!("{name} did not stop: it still runs as before") });
        }
        // What of everything could not be stopped does not keep the rest from coming back. One alone would be "started" as
        // the one it was.
        if stopped.is_err() && !matches!(what, What::All) {
            return stopped;
        }
        self.start(name, &what).and(stopped).and(back)
    }
    /// Linux: what a version up to 2.6 started as root ends, and comes back as the user's. Not what is stopped now: a
    /// restart starts it anyway.
    fn not_as_root(&mut self, verb: &str, what: &What) -> Result<Done, Failed> {
        let ends = |key: &str| verb != "start" && match what {
            What::All => true,
            What::Nginx => key == "nginx",
            What::Apache => key == "httpd",
            What::Php(k) => key == k,
            _ => false,
        };
        let mut was = self.end_servers_of_root(verb != "stop" || !ends("nginx"))?;
        was.retain(|k| !ends(k));
        Ok(self.start_again(&was))
    }

    /// "start all" starts it.
    fn chosen(&self, key: &str) -> bool {
        self.state.enabled(key, files::text(self.ctx.home.join("config/enabled")).as_deref(), &self.state.default_php())
    }
    /// nginx runs, and needs the administrator before it can start again: that is asked before it is stopped.
    fn may_start_again(&mut self) -> bool {
        if !self.state.needs_root_ports() || !self.state.is_running_now("nginx") {
            return true;
        }
        if MAC { self.mac_may_start_again() } else { self.linux_may_start_again() }
    }

    fn start(&mut self, name: &str, what: &What) -> Done {
        match what {
            What::All => self.start_all(),
            What::Nginx => self.nginx_start(),
            What::Apache => self.apache_start(),
            What::Php(key) => self.php_start(key),
            What::Service(key) => self.service_start(key),
            What::Other(word) if !MAC => self.linux_other("start", word),
            What::Other(_) => self.dns_start(),
            What::Tool => { self.run.report.ok(format!("{name} is a tool, not a daemon — it's ready once installed")); Ok(()) }
        }
    }
    fn stop(&mut self, name: &str, what: &What) -> Done {
        match what {
            What::All => self.stop_all(),
            What::Nginx => self.nginx_stop(),
            What::Apache => self.step(|w| w.run.apache_stop()),
            What::Php(key) => self.step(|w| w.run.php_stop(key)),
            What::Service(key) => self.service_stop(key),
            What::Other(word) if !MAC => self.linux_other("stop", word),
            What::Other(_) => self.dns_stop(),
            What::Tool => { self.run.report.ok(format!("{name} is a tool, not a daemon — nothing to stop")); Ok(()) }
        }
    }

    // ── everything ──────────────────────────────────────────────────────────

    /// PHP first, so that its sockets are there when nginx passes requests on. One that fails does not hold up the rest.
    fn start_all(&mut self) -> Done {
        self.run.report.title("Starting enabled services");
        self.show();
        self.logins();
        let mut failed: Vec<String> = Vec::new();
        let default = self.state.default_php();
        if self.state.php_pools().is_empty() {
            self.set_php(&default);
            let _ = self.step(|w| w.run.php_write(&default));
        }
        // Every version a site needs, chosen for the automatic start or not.
        for key in self.state.site_php_keys() {
            if self.state.is_installed(&key) && !self.state.php_running(&key) {
                self.kept_going(&key, &mut failed, |w| w.php_start(&key));
            }
        }
        let chosen = files::text(self.ctx.home.join("config/enabled"));
        let hidden = self.state.hide_bare_php();
        if !MAC {
            let on = |k: &str| self.state.enabled(k, chosen.as_deref(), &default);
            let mut services: Vec<String> = self.state.installed_rows().into_iter().filter(|(k, r)| matches!(*r, "db" | "cache" | "mail") && on(k)).map(|(k, _)| k).collect();
            if apache_sites(&self.ctx.home, "ols") && self.state.is_installed("openlitespeed") {
                services.push("openlitespeed".into());
            }
            let nginx = on("nginx") && self.state.is_installed("nginx");
            self.allow_start(nginx, &services);
        }
        // Names that were never set up are, chosen or not: without them no site opens at all.
        let on = |k: &str| self.state.is_installed(k) && (self.state.enabled(k, chosen.as_deref(), &default) || (k == "dnsmasq" && self.dns_missing()));
        let (nginx, dns) = (MAC && on("nginx"), MAC && on("dnsmasq"));
        self.mac_allow(nginx, dns);
        for (key, role) in self.state.installed_rows() {
            if key == "php" && hidden {
                let _ = self.step(|w| { let _ = w.run.php_stop("php"); w.run.report = Report::default(); Ok(()) });
                continue;
            }
            if !(self.state.enabled(&key, chosen.as_deref(), &default) || (role == "dns" && dns)) {
                continue;
            }
            match role {
                "php" => self.kept_going(&key, &mut failed, |w| w.php_start(&key)),
                "web" if key == "nginx" => self.kept_going("nginx", &mut failed, Work::nginx_start),
                "web" if key == "httpd" => self.kept_going("apache", &mut failed, Work::apache_start),
                "db" | "cache" | "mail" => self.kept_going(&key, &mut failed, |w| w.service_start(&key)),
                "dns" if MAC && (self.dns_missing() || !self.dns_running()) => self.kept_going(&key, &mut failed, Work::dns_start),
                _ => {}
            }
            self.show();
        }
        if !MAC && self.permit.gone_wrong("openlitespeed") {
            failed.push("openlitespeed".into());
            self.run.report.warn("openlitespeed failed to start (continuing) — its sites don't open until: bhserve start ols");
        }
        if apache_sites(&self.ctx.home, "apache") && !self.state.is_running_now("httpd") {
            let quiet = std::mem::take(&mut self.run.report);
            if self.apache_start().is_err() {
                failed.push("apache".into());
            }
            self.run.report = quiet;
        }
        if !MAC {
            // A browser installed since last time gets the certificate authority too.
            let _ = self.browsers(false);
        }
        // At the start of the computer a failed one would make systemd stop everything that did start.
        if failed.is_empty() || std::env::var_os("BHSERVE_OWNER_UID").is_some() {
            return Ok(());
        }
        failed.sort();
        failed.dedup();
        self.run.refuse(format!("not started: {}", failed.join(" ")))
    }

    fn kept_going(&mut self, name: &str, failed: &mut Vec<String>, start: impl FnOnce(&mut Self) -> Done) {
        if start(self).is_err() && !failed.iter().any(|f| f == name) {
            failed.push(name.into());
            self.run.report.warn(match name {
                "nginx" => "nginx failed to start — check vhost configs (continuing)".into(),
                _ => format!("{name} failed to start (continuing)"),
            });
        }
        self.show();
    }

    /// First what is open to the internet, then the apps, the servers and the databases.
    fn stop_all(&mut self) -> Done {
        self.run.report.title("Stopping all services");
        self.show();
        let mut good = true;
        let run = self.ctx.home.join("run");
        for name in names_in(&run, "tunnel-", ".pid") {
            if self.state.processes.server(&run.join(format!("tunnel-{name}.pid")), "cloudflared") {
                good &= self.step(|w| w.run.tunnel_stop(&name)).is_ok();
            }
        }
        for (folder, node) in [("node-sites", true), ("py-sites", false)] {
            for file in names_in(&self.ctx.home.join(folder), "", ".json") {
                let text = files::text(self.ctx.home.join(folder).join(format!("{file}.json"))).unwrap_or_default();
                let name = app_settings(text)("name");
                let parts = if node { vec![format!("node-{name}-fe"), format!("node-{name}-be")] } else { vec![format!("py-{name}")] };
                if is_name(&name) && parts.iter().any(|p| self.state.processes.app(&self.run.pid_file(p))) {
                    good &= self.step(|w| if node { w.run.node_stop(&name) } else { w.run.python_stop(&name) }).is_ok();
                }
            }
        }
        good &= self.nginx_stop().is_ok();
        if self.state.is_running_now("httpd") {
            good &= self.step(|w| w.run.apache_stop()).is_ok();
        }
        for key in self.state.php_pools() {
            good &= self.step(|w| w.run.php_stop(&key)).is_ok();
        }
        let mut services: Vec<String> = self.state.installed_rows().into_iter().filter(|(_, r)| matches!(*r, "db" | "cache" | "mail")).map(|(k, _)| k).collect();
        if !MAC {
            services.push("openlitespeed".into());
            services.retain(|k| self.state.service_runs(k));
            self.control_all("stop", &services);
        }
        for key in services {
            // Linux: they are stopped already, this only looks.
            if MAC || self.state.service_runs(&key) {
                good &= self.control("stop", &key).is_ok();
            }
        }
        if !good {
            return self.run.refuse("not everything could be stopped");
        }
        self.run.report.ok("all services stopped");
        Ok(())
    }

    /// The login files of the web tools, for copies older versions of BHServe installed.
    fn logins(&mut self) {
        let Ok(_one) = files::lock(&self.ctx.home, "files.lock") else { return };
        let pma = self.ctx.home.join("apps/phpmyadmin");
        let said = |f: &str| files::text(pma.join(f)).unwrap_or_default();
        let old = pma.join("config.inc.php").is_file()
            && !(said("config.inc.php").contains("['auth_type']      = 'signon'") && pma.join("bhserve-logout.php").is_file()
                && ["END BH-LOCAL", "bhsPassword"].iter().all(|t| said("bhserve-signon.php").contains(t)));
        let adminer = self.ctx.home.join("apps/adminer").is_dir();
        if !old && !adminer {
            return;
        }
        let socket = self.socket();
        let template = self.brought("adminer-login.php");
        let mut change = Change::default();
        let mut done = if old { tools::phpmyadmin(&self.ctx.home, &socket, &template, &mut change).map(|_| ()) } else { Ok(()) };
        if adminer {
            let postgres = self.postgres_login();
            done = done.and_then(|()| tools::adminer(&self.ctx.home, &socket, &template, &postgres, self.state.is_installed("mongodb"), &mut change));
        }
        match done {
            Ok(()) => change.keep(),
            Err(why) => self.run.report.warn(why),
        }
    }

    // ── one of them ─────────────────────────────────────────────────────────

    /// A file that comes with this program.
    pub fn brought(&self, name: &str) -> String {
        self.folder.join(name).to_string_lossy().into_owned()
    }
    /// Who Adminer logs in as.
    pub fn postgres_login(&self) -> String {
        let user = &self.run.computer.user;
        if MAC {
            format!("'user' => '{user}', 'server' => '127.0.0.1', 'probe' => 'tcp://127.0.0.1:5432'")
        } else {
            format!("'user' => '{user}', 'server' => ':/var/run/postgresql', 'probe' => 'unix:///var/run/postgresql/.s.PGSQL.5432'")
        }
    }

    fn set_php(&mut self, key: &str) {
        self.run.computer.fpm = self.state.php_server(key).to_string_lossy().into_owned();
        self.run.computer.socket = self.socket();
    }
    pub fn php_start(&mut self, key: &str) -> Done {
        self.set_php(key);
        self.step(|w| w.run.php_start(key))
    }
    /// Its settings anew; one that runs starts again with them.
    pub fn php_write(&mut self, key: &str) -> Done {
        self.set_php(key);
        self.step(|w| w.run.php_write(key))
    }

    /// Where MariaDB or MySQL listens: what it says itself, or else the usual places.
    pub fn socket(&mut self) -> String {
        if let Some(s) = &self.socket {
            return s.clone();
        }
        let prefix = &self.run.computer.prefix;
        let usual = ["/run/mysqld/mysqld.sock".to_string(), "/var/run/mysqld/mysqld.sock".into(), "/tmp/mysql.sock".into(), format!("{prefix}/var/run/mariadb.sock"), "/tmp/mariadb.sock".into()];
        let there = usual.iter().find(|s| std::fs::metadata(s).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type())));
        let client = ["mariadb", "mysql"].iter().map(|c| format!("{prefix}/{}/{c}", if MAC { "bin" } else { "usr/bin" })).find(|c| Path::new(c).is_file());
        let own = client.and_then(|c| db::socket(self.ctx, &c, &self.run.computer.user));
        let socket = own.or(there.cloned()).unwrap_or_else(|| if MAC { "/tmp/mysql.sock" } else { "/run/mysqld/mysqld.sock" }.into());
        self.socket = Some(socket.clone());
        socket
    }

    pub fn nginx_start(&mut self) -> Done {
        if self.permit.web {
            return Ok(());
        }
        if !MAC {
            if let Some(done) = self.nginx_with_admin() {
                return done;
            }
        } else {
            self.mac_ports()?;
        }
        if let Err(why) = self.nginx_files() {
            return self.run.refuse(why);
        }
        self.show();
        self.step(|w| w.run.nginx_start())?;
        self.wait_for_ports();
        if MAC && self.permit.again {
            self.mac_ports_unused();
        }
        self.show();
        Ok(())
    }

    pub fn nginx_files(&mut self) -> Result<(), String> {
        own_files(&self.ctx.home);
        let _one = half::lock(self.ctx).map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        // They can have changed while we waited.
        self.state.config = settings::read(&self.ctx.home)?;
        let place = self.state.place(&self.run.computer)?;
        let mut change = Change::default();
        setup::nginx_main(self.ctx, &place, &mut change, &mut self.run.report)?;
        setup::addresses(self.ctx, &place, &mut change, &mut self.run.report)?;
        change.keep();
        Ok(())
    }

    /// macOS: does port 80 reach the nginx that runs as the user?
    fn wait_for_ports(&mut self) {
        if !self.state.ports_ready() {
            return;
        }
        let port = settings::port(&self.state.config, "http_port", 80);
        if !until(Duration::from_secs(3), || answers(port)) {
            self.run.report.warn(format!("nginx runs, but macOS doesn't pass port {port} on to it. A VPN or firewall app may have removed BHServe's rule; it comes back by itself within a minute"));
        }
    }

    fn nginx_stop(&mut self) -> Done {
        if self.permit.web {
            return Ok(());
        }
        if let Some(done) = if MAC { self.mac_stop_root() } else { None } {
            return done;
        }
        self.step(|w| w.run.nginx_stop())
    }

    pub fn apache_start(&mut self) -> Done {
        // Up to 1.7.13 asking for Apache's version could start one with Homebrew's settings, on our port.
        if MAC {
            succeeds("pkill", &["-U", &user_id(), "-f", &format!("^{}/.*httpd --version", self.run.computer.prefix)]);
        }
        if let Err(why) = self.apache_files() {
            self.run.report.warn(why);
        }
        self.step(|w| w.run.apache_start())
    }

    /// Files of older versions: without the line for HTTPS an app sends browsers in circles, and Apache did not know a
    /// site's subdomains.
    fn apache_files(&mut self) -> Result<(), String> {
        let _one = half::lock(self.ctx).map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        // They can have changed while we waited.
        self.state.config = settings::read(&self.ctx.home)?;
        let place = self.state.place(&self.run.computer)?;
        let sites = Sites { home: &self.ctx.home, place: &place, folder: String::new() };
        for name in names_in(&self.ctx.home.join("apache/sites"), "", ".conf") {
            let text = files::text(sites.apache_file(&name)).unwrap_or_default();
            let Ok(found) = sites.load(&name) else { continue };
            let known = text.contains("ServerAlias") || found.site.names.len() < 2;
            let Some(domain) = found.site.names.first().cloned().filter(|_| found.kind == "apache" && !(text.contains("X-Forwarded-Proto") && known)) else { continue };
            let mut change = Change::default();
            if sites.store(found, &domain, &mut change, &mut Report::default()).is_ok() {
                change.keep();
            }
        }
        Ok(())
    }

    // ── databases, caches, Mailpit ──────────────────────────────────────────

    pub fn service_start(&mut self, key: &str) -> Done {
        self.socket = None;
        if !self.state.is_installed(key) {
            self.run.report.warn(format!("{key} not installed"));
            return Ok(());
        }
        if MAC && matches!(key, "mariadb" | "mysql") {
            self.only_this_computer();
        }
        if !self.state.service_runs(key) {
            self.control("start", key)?;
        }
        self.run.report.ok(format!("{key} start"));
        self.show();
        // The computer can have gone off while root's password was changed. The server takes a moment to answer.
        if matches!(key, "mariadb" | "mysql") && db::other_password_file(&self.ctx.home).is_file() && until(Duration::from_secs(15), || self.database_answers()) {
            let _ = self.database(&["right-password"]);
        }
        if key == "mongodb" { self.mongo_answers() } else { Ok(()) }
    }

    fn service_stop(&mut self, key: &str) -> Done {
        self.socket = None;
        if !self.state.is_installed(key) {
            self.run.report.warn(format!("{key} not installed"));
            return Ok(());
        }
        self.control("stop", key)?;
        self.run.report.ok(format!("{key} stop"));
        Ok(())
    }

    /// Through Homebrew on macOS, which also starts it with the computer, and systemd on Linux.
    fn control(&mut self, action: &str, key: &str) -> Done {
        if !MAC {
            return self.linux_control(action, key);
        }
        let (said, good) = self.state.control(action, key);
        if good {
            return Ok(());
        }
        let why = said.lines().find(|l| l.starts_with("Error") || l.contains("failed")).unwrap_or_default();
        // Stopped is what was wanted, whatever is said about it.
        if action == "stop" && until(Duration::from_secs(5), || !self.state.service_runs(key)) {
            return Ok(());
        }
        self.run.refuse(format!("{key} {action} failed: {why}"))
    }

    /// Root has no password at first, and Homebrew's own settings open the server to the whole network.
    fn only_this_computer(&self) {
        let folder = Path::new(&self.run.computer.prefix).join("etc/my.cnf.d");
        let file = folder.join("bhserve.cnf");
        if files::text(&file).is_some_and(|t| t.contains("127.0.0.1")) {
            return;
        }
        let mut change = Change::default();
        if write(&mut change, &file, "# BHServe — keep the DB on localhost only (root has no password by default)\n[mysqld]\nbind-address = 127.0.0.1\n").is_ok() {
            change.keep();
        }
    }

    /// After a crash or an update it puts its data in order first, for up to a minute.
    pub fn mongo_answers(&mut self) -> Done {
        let conf = if MAC { format!("{}/etc/mongod.conf", self.run.computer.prefix) } else { "/etc/mongod.conf".into() };
        let start = Instant::now();
        while !answers(27017) {
            let gone = start.elapsed() > Duration::from_secs(15) && !succeeds("pgrep", &["-x", "mongod"]);
            if gone || start.elapsed() > Duration::from_secs(60) {
                return self.run.refuse(format!("MongoDB was started but does not answer — see its log (the path is in {conf})"));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if files::text(&conf).unwrap_or_default().lines().any(open_to_all) {
            self.run.report.warn(format!("MongoDB has no password and other computers on your network can open it — set bindIp to 127.0.0.1 in {conf}"));
        }
        Ok(())
    }

    /// Homebrew says "stopped" before the server is. One that still runs would make the start do nothing.
    fn wait_until_stopped(&mut self, what: &What) -> bool {
        let keys: Vec<String> = match what {
            What::All => self.state.installed_rows().into_iter().filter(|(_, r)| matches!(*r, "db" | "cache" | "mail")).map(|(k, _)| k).collect(),
            What::Service(key) => vec![key.clone()],
            _ => return true,
        };
        let gone = until(Duration::from_secs(20), || !keys.iter().any(|k| self.state.service_runs(k)));
        self.state.processes = Processes::now();
        gone
    }

    // ── what "start all" starts ─────────────────────────────────────────────

    pub fn enable(&mut self, key: &str, on: bool) -> Done {
        if on && !self.state.is_known(key) {
            return self.run.refuse(format!("unknown service: {key}"));
        }
        let done = files::lock(&self.ctx.home, "files.lock").map_err(|e| e.to_string()).and_then(|_one| {
            let file = self.ctx.home.join("config/enabled");
            let mut list = self.state.enabled_keys();
            list.retain(|k| k != key);
            if on {
                list.push(key.into());
            }
            let mut change = Change::default();
            write(&mut change, &file, &list.iter().map(|k| format!("{k}\n")).collect::<String>())?;
            change.keep();
            Ok(())
        });
        if let Err(why) = done {
            return self.run.refuse(why);
        }
        self.run.report.ok(format!("{key} {}", if on { "will auto-start" } else { "won't auto-start" }));
        Ok(())
    }
}

pub fn user_id() -> String {
    // SAFETY: it takes nothing and can't fail.
    unsafe { libc::getuid() }.to_string()
}

/// `bindIp: 0.0.0.0`, `bindIp: ::`, `bindIpAll: true`
fn open_to_all(line: &str) -> bool {
    let line = line.trim_start();
    if let Some(v) = line.strip_prefix("bindIpAll:") {
        return v.trim_start().starts_with("true");
    }
    let addresses = |v: &str| v.split([',', '"', '\'', ' ', '[', ']']).any(|a| matches!(a.trim(), "0.0.0.0" | "*" | "::"));
    line.strip_prefix("bindIp:").is_some_and(|v| addresses(v.split('#').next().unwrap_or_default()))
}

/// The names between a start and an ending, in their order.
pub fn names_in(folder: &Path, start: &str, ending: &str) -> Vec<String> {
    let list = std::fs::read_dir(folder).map(|l| l.flatten().filter_map(|f| f.file_name().into_string().ok()).collect::<Vec<_>>());
    let mut names: Vec<String> = list.unwrap_or_default().iter().filter(|n| !n.starts_with('.')).filter_map(|n| n.strip_prefix(start)?.strip_suffix(ending).map(str::to_string)).collect();
    names.sort();
    names
}

pub fn answers(port: u16) -> bool {
    // A test says itself what answers: other programs of this computer can have the same port.
    if let Some(ports) = crate::processes::test_folder().map(|t| t.join("system/ports")).filter(|p| p.is_dir()) {
        return ports.join(port.to_string()).exists();
    }
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).is_ok()
}

pub fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while !done() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

/// Logs and pid files from the time when nginx ran as root. The user can't write them, but may replace them.
pub fn own_files(home: &Path) {
    let me = user_id();
    for folder in ["logs", "run"] {
        let list = output_of("find", &[&home.join(folder).to_string_lossy(), "-type", "f", "!", "-user", &me]);
        for file in list.lines() {
            let new = format!("{file}.new");
            // The end of a log is enough; it can be very large.
            let copied = std::fs::File::open(file).and_then(|mut from| {
                use std::io::{Seek, SeekFrom};
                let size = from.metadata()?.len();
                from.seek(SeekFrom::Start(size.saturating_sub(20_000_000)))?;
                std::io::copy(&mut from, &mut std::fs::File::create(&new)?)
            });
            match copied {
                Ok(_) => drop(std::fs::rename(&new, file)),
                // nginx could not write it either, and would not start.
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => drop(std::fs::remove_file(file)),
                Err(_) => drop(std::fs::remove_file(&new)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mongodb_for_everybody() {
        for open in ["  bindIp: 0.0.0.0", "bindIpAll: true", "  bindIp: 127.0.0.1,::", "bindIp: \"*\"", "  bindIp: [127.0.0.1, 0.0.0.0]"] {
            assert!(open_to_all(open), "{open}");
        }
        for own in ["  bindIp: 127.0.0.1, ::1", "# bindIp: 0.0.0.0", "bindIpAll: false", "  bindIp: 127.0.0.1 # not 0.0.0.0", "port: 27017"] {
            assert!(!open_to_all(own), "{own}");
        }
    }
}
