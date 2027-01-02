//! A change of files with everything that has to follow it: the `next` lines of its report (see `report.rs`).

use crate::commands::{answers, until, Work};
use crate::extensions::without_library;
use crate::processes::{all_output, everything, succeeds, Listen};
use crate::programs::{Done, Failed};
use crate::report::{quietly, Report};
use crate::site::SiteFile;
use crate::unix::php_label;
use crate::{files, get, half, settings};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");

/// Linux: what a command of several steps has to remember.
#[derive(Default)]
pub(crate) struct Meanwhile {
    /// OpenLiteSpeed has to know a site before nginx sends visitors there.
    pub later: bool,
    /// A site is being added: a name that could not be set up must not keep it from its database and HTTPS.
    pub go_on: bool,
    /// How the last change of nginx ended then.
    pub web_failed: bool,
    /// This computer does not trust our certificates, although it was asked to.
    pub untrusted: bool,
    /// The first setup runs: names that no site has yet are there on purpose.
    pub setup: bool,
}

impl Work<'_> {
    /// One change, whole or not at all, and what has to follow it.
    pub fn files(&mut self, words: &[&str]) -> Done {
        self.planned(words).map(|_| ())
    }
    /// The same. The answer is the plan, where that is what was asked for.
    pub fn planned(&mut self, words: &[&str]) -> Result<Report, Failed> {
        self.show();
        let (good, report) = half::run(self.ctx, &self.run.computer, &self.mkcert(), words);
        if good {
            self.reread();
        }
        let plan = report.plans();
        self.run.report = report;
        let followed = self.follow();
        if good { followed.map(|()| plan) } else { Err(Failed) }
    }
    pub fn mkcert(&self) -> String {
        self.state.program("mkcert")
    }
    /// The settings can be others now.
    pub fn reread(&mut self) {
        if let Ok(config) = settings::read(&self.ctx.home) {
            self.state.config = config;
        }
    }

    /// Print what was said since the last time, and do in between what has to happen there.
    pub fn follow(&mut self) -> Done {
        let mut done = Ok(());
        for (mut said, next) in std::mem::take(&mut self.run.report).steps() {
            said.show();
            let Some(next) = next else { continue };
            if self.next(&next.split(' ').collect::<Vec<_>>()).is_err() {
                self.run.report.no(format!("the change is saved, but this did not work: {next}"));
                done = Err(Failed);
            }
            self.show();
        }
        done
    }
    pub fn show(&mut self) {
        let _ = self.follow();
    }
    /// Do it without a word.
    pub fn quiet<T>(&mut self, what: impl FnOnce(&mut Self) -> T) -> T {
        self.show();
        quietly(|| {
            let done = what(self);
            self.show();
            done
        })
    }

    /// Where the answer does not matter, the next start tries it again and says why it does not work.
    fn next(&mut self, words: &[&str]) -> Done {
        match words {
            ["reload", "nginx"] => return self.web_reload(),
            ["restart", "nginx"] => return self.web_restart(),
            ["names", site] => return self.names_changed(site),
            ["tld", tld] => return self.ending_changed(tld),
            ["reload", "apache"] => return self.step(|w| w.run.apache_reload()),
            ["start", "apache"] => return self.apache_started(),
            ["php", key] => self.php_ready(key),
            ["web"] => { let _ = self.quiet(Work::web_now); }
            _ => return Err(Failed),
        }
        Ok(())
    }

    // ── servers ─────────────────────────────────────────────────────────────

    /// The version a site uses has its settings, and runs.
    pub fn php_ready(&mut self, key: &str) {
        let _ = self.php_write(key);
        let _ = self.quiet(|w| w.php_start(key));
    }
    /// That it runs needs no word. Why it does not is said by a second try.
    pub fn apache_started(&mut self) -> Done {
        self.quiet(Work::apache_start).or_else(|_| self.apache_start())
    }
    /// nginx has read its files, whether it ran or not.
    pub fn web_now(&mut self) -> Done {
        if !self.state.is_running_now("nginx") {
            return self.nginx_start();
        }
        if MAC { self.step(|w| w.run.nginx_reload()) } else { self.web_follows() }
    }
    /// After a change of a site. On macOS one that does not run stays so.
    pub fn web_reload(&mut self) -> Done {
        if MAC {
            // The app says so where it always restarts nginx after this: once is enough.
            let later = std::env::var("BHSERVE_NGINX_DEFERRED").is_ok_and(|v| v == "1");
            return if later || !self.state.is_running_now("nginx") { Ok(()) } else { self.step(|w| w.run.nginx_reload()) };
        }
        if self.meanwhile.later {
            return Ok(());
        }
        let done = self.web_follows();
        self.meanwhile.web_failed = done.is_err();
        if self.meanwhile.go_on { Ok(()) } else { done }
    }
    /// For a new certificate. After a mere reload, connections that are open still get the old one for a minute.
    fn web_restart(&mut self) -> Done {
        let named = if MAC { Ok(()) } else { self.names() };
        let again = self.quiet(|w| w.all_or_one("restart", "nginx"));
        if again.is_err() {
            self.run.report.warn("restart nginx (bhserve restart nginx)");
        }
        named.and(again)
    }

    // ── names ───────────────────────────────────────────────────────────────

    /// The file of a site, switched on or off.
    pub fn site_file(&self, name: &str) -> Option<PathBuf> {
        // It becomes part of a path.
        crate::site_change::valid_name(name).ok()?;
        let folder = self.ctx.home.join("nginx/sites");
        [format!("{name}.conf"), format!("{name}.conf.disabled")].iter().map(|f| folder.join(f)).find(|f| f.is_file())
    }
    pub fn site_says(&self, name: &str) -> Option<SiteFile> {
        self.site_file(name).and_then(files::text).map(|t| SiteFile::parse(&t))
    }
    /// A site has a name more or less.
    fn names_changed(&mut self, name: &str) -> Done {
        let Some(site) = self.site_says(name) else { return Ok(()) };
        let mut certified = Ok(());
        if site.secure {
            if self.state.is_installed("mkcert") {
                certified = self.files(&["cert", "names", name]);
            } else {
                certified = self.run.refuse(format!("mkcert not installed — HTTPS aliases need: bhserve resecure {}", site.domain));
            }
        }
        let apache = if site.server == "apache" { self.step(|w| w.run.apache_reload()) } else { Ok(()) };
        let done = if site.secure { self.web_restart() } else { self.web_reload() };
        done.and(apache).and(certified)
    }
    /// All sites have another ending.
    fn ending_changed(&mut self, tld: &str) -> Done {
        if !MAC {
            let named = self.names();
            let served = if self.state.site_texts().is_ok_and(|all| all.iter().any(|(_, t)| t.contains("server=ols"))) { self.tell_ols() } else { Ok(()) };
            return named.and(served);
        }
        // The app does it by itself, with its own question.
        if in_app() || !self.state.is_installed("dnsmasq") {
            return Ok(());
        }
        self.dns_start().inspect_err(|_| self.run.report.warn(format!("*.{tld} does not open yet — run: bhserve dns")))
    }

    // ── downloads ───────────────────────────────────────────────────────────

    /// Something from the internet, for the user's own folders. It prints by itself, as it goes.
    pub fn get(&mut self, words: &[&str]) -> Done {
        self.show();
        let prefix = &self.run.computer.prefix;
        let places = if MAC { vec![format!("{prefix}/bin/fnm")] } else { vec![format!("{prefix}/usr/local/bin/fnm"), format!("{prefix}/usr/bin/fnm")] };
        let fnm = places.iter().find(|f| Path::new(f).is_file()).or(places.first()).cloned().unwrap_or_default();
        get::run(&self.ctx.home, &fnm, words).or_else(|why| self.run.refuse(why))
    }

    // ── databases after an update ───────────────────────────────────────────

    /// Its tables of its own must be of the new version too.
    pub fn database_upgraded(&mut self) {
        let bin = Path::new(&self.run.computer.prefix).join("bin");
        let Some((name, program)) = ["mariadb-upgrade", "mysql_upgrade"].iter().map(|n| (*n, bin.join(n))).find(|(_, p)| p.is_file()) else { return };
        let by_hand = program.display();
        if !["mariadb", "mysql"].iter().any(|k| self.state.is_installed(k) && self.state.service_runs(k)) {
            return self.run.report.warn(format!("database not running — once it's up, run: {by_hand}"));
        }
        if !until(Duration::from_secs(60), || self.database_answers()) {
            return self.run.report.warn(format!("database didn't accept connections within 60s — once it's up, run: {by_hand}"));
        }
        self.run.report.info(format!("running {name} (migrate system tables to the new version)…"));
        self.show();
        let runs = |args: &[&str]| {
            let mut c = Command::new(&program);
            c.args(args).stdin(Stdio::null());
            crate::processes::ask(c, Duration::from_secs(1800), Listen::ToEndWithErrors, everything).1
        };
        if runs(&[]) || runs(&["-u", "root"]) {
            self.run.report.ok(format!("{name} complete — databases ready"));
        } else {
            self.run.report.warn(format!("{name} reported issues — run it manually: {by_hand}"));
        }
    }

    // ── MongoDB ─────────────────────────────────────────────────────────────

    /// The PHP for the terminal of this version.
    fn php_program(&self, key: &str) -> PathBuf {
        if MAC {
            return self.state.program(key).into();
        }
        Path::new(&format!("{}/usr/bin", self.run.computer.prefix)).join(format!("php{}", php_label(key)))
    }
    fn php_has_mongo(&self, key: &str) -> bool {
        let mut c = if MAC { Command::new(self.php_program(key)) } else { Command::new(self.state.php_server(key)) };
        if MAC {
            c.env("PHP_INI_SCAN_DIR", format!("{}:", self.php_folder(key).display()));
        }
        c.arg("-m").stderr(Stdio::null());
        all_output(c).0.lines().any(|l| l.trim().eq_ignore_ascii_case("mongodb"))
    }
    /// What talks to MongoDB: a PHP that can, the folder with its settings, and our own small program for it. The default
    /// version first.
    pub fn mongo_words(&self) -> Option<Vec<String>> {
        let default = self.state.default_php();
        let mut all = self.php_rows();
        all.sort_by_key(|k| *k != default);
        let key = all.into_iter().find(|k| self.php_program(k).is_file() && self.php_has_mongo(k))?;
        let settings = if MAC { self.php_folder(&key).to_string_lossy().into_owned() } else { String::new() };
        Some(vec![self.php_program(&key).to_string_lossy().into_owned(), settings, self.brought("mongo-admin.php")])
    }

    pub fn php_mongodb(&mut self, version: &str) -> Done {
        if version == "all" {
            for key in self.php_rows() {
                let _ = self.mongo_for(&key);
            }
            return Ok(());
        }
        let key = self.state.php_named(version);
        if !self.state.is_installed(&key) {
            return self.run.refuse(format!("{key} is not installed"));
        }
        self.mongo_for(&key)
    }
    /// This version of PHP can use MongoDB.
    pub fn mongo_for(&mut self, key: &str) -> Done {
        if self.mongo_added(key)? && self.state.php_running(key) {
            let _ = self.quiet(|w| w.all_or_one("restart", key));
        }
        Ok(())
    }
    /// The same without a restart. Is it new?
    pub fn mongo_added(&mut self, key: &str) -> Result<bool, Failed> {
        if self.php_has_mongo(key) {
            return Ok(false);
        }
        let number = crate::packages::php_number(&self.state.program(key));
        let added = if !MAC {
            self.asked(&[vec!["package".into(), "install".into(), format!("php-mongodb@{}", php_label(key))]])
        } else if number.split_once('.').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).is_none_or(|v: (u32, u32)| v < (8, 1)) {
            self.run.report.warn(format!("{key}: PHP's MongoDB extension needs PHP 8.1 or newer"));
            return Err(Failed);
        } else {
            let bin = self.php_program(key).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let prefix = self.run.computer.prefix.clone();
            self.get(&["php-mongodb", &number, &bin, php_label(key), &prefix])
        };
        if !self.php_has_mongo(key) {
            // Never leave a PHP behind that warns at every start. What else is in the file is the user's.
            let ini = self.php_folder(key).join("20-mongodb.ini");
            if let Some(text) = files::text(&ini) {
                let rest = without_library(&text, "mongodb");
                let _ = if rest.trim().is_empty() { std::fs::remove_file(&ini) } else { std::fs::write(&ini, rest) };
            }
            let log = if MAC && added.is_err() { format!(" — see {}/logs/php-mongodb-build.log", self.run.home_text) } else { String::new() };
            self.run.report.warn(format!("couldn't add MongoDB to {key}{log}"));
            return Err(Failed);
        }
        self.run.report.ok(format!("PHP {} can use MongoDB", if number.is_empty() { php_label(key) } else { &number }));
        Ok(true)
    }

    /// After its installation: the default PHP and Adminer can use it.
    pub fn mongo_setup(&mut self) {
        let key = self.state.default_php();
        if self.state.is_installed(&key) {
            let _ = self.mongo_for(&key);
        }
        if let Some(site) = self.site_says("adminer").filter(|_| self.ctx.home.join("apps/adminer").is_dir()) {
            if self.quiet(|w| w.adminer_files("install")).is_err() {
                self.run.report.warn("couldn't add MongoDB to Adminer — click Update / reinstall for Adminer");
            }
            if site.php != key && self.state.is_installed(&site.php) {
                let _ = self.mongo_for(&site.php);
            }
        }
        self.run.report.info("connect with: mongodb://127.0.0.1:27017 (other PHP versions: bhserve php mongodb <version>)");
        self.show();
    }
    /// It keeps the old format of its data until told otherwise, and then refuses the update after this one.
    pub fn mongo_upgraded(&mut self) {
        if !answers(27017) && !self.state.service_runs("mongodb") {
            return;
        }
        if self.quiet(Work::mongo_answers).is_err() || !self.database_quietly(&["mongo-series"]) {
            self.run.report.warn("MongoDB runs, but its data stays in the older format for now");
        }
    }
}

/// The app started this program: there is no terminal, and the app has its own words for some things.
pub fn in_app() -> bool {
    std::env::var("BHSERVE_GUI").is_ok_and(|v| v == "1")
}

/// The certificate authority of this user's mkcert, if it was made already.
pub fn authority(mkcert: &str) -> Option<PathBuf> {
    let mut c = Command::new(mkcert);
    c.arg("-CAROOT").stderr(Stdio::null());
    let (folder, good) = all_output(c);
    Some(PathBuf::from(folder.trim()).join("rootCA.pem")).filter(|f| good && f.is_absolute() && f.is_file())
}

/// macOS: this user's programs believe the certificates of our sites. In a terminal `mkcert -install` does it, with sudo;
/// an app has no terminal, so there it is the user's own keychain, with macOS' own window.
pub fn mac_trusts(mkcert: &str) -> Trust {
    if !MAC || !in_app() || crate::unix::is_root() {
        return Trust::NotAsked;
    }
    // Any certificate makes the authority.
    let made = authority(mkcert).or_else(|| {
        let folder = std::env::temp_dir().join(format!("bhserve-ca-{}", std::process::id()));
        std::fs::create_dir_all(&folder).ok()?;
        let mut c = Command::new(mkcert);
        c.arg("-cert-file").arg(folder.join("c.pem")).arg("-key-file").arg(folder.join("k.pem")).arg("bhserve.test").stderr(Stdio::null());
        let _ = all_output(c);
        for file in ["c.pem", "k.pem"] {
            let _ = std::fs::remove_file(folder.join(file));
        }
        let _ = std::fs::remove_dir(&folder);
        authority(mkcert)
    });
    let Some(file) = made.map(|f| f.to_string_lossy().into_owned()) else { return Trust::NotAsked };
    if succeeds("security", &["verify-cert", "-c", &file]) {
        return Trust::NotAsked;
    }
    let keychain = format!("{}/Library/Keychains/login.keychain-db", half::user_home());
    if succeeds("security", &["add-trusted-cert", "-r", "trustRoot", "-k", &keychain, &file]) { Trust::Now } else { Trust::Refused }
}
#[derive(PartialEq)]
pub enum Trust {
    /// It did already, or there is somebody else to do it.
    NotAsked,
    Now,
    Refused,
}
