//! More whole commands (see `commands.rs`). On macOS: installing, updating and removing through Homebrew, ionCube, and
//! opening BHServe at login; Linux does these in `linux.rs`. On both: php.ini, and the list of tunnels.

use crate::change::Change;
use crate::commands::Work;
use crate::extensions::{complaint, is_list, is_loaded, without_library, NEEDED};
use crate::processes::{all_output, ask, everything, succeeds, Listen};
use crate::programs::{is_name, Done, Failed};
use crate::report::print;
use crate::sites::write;
use crate::unix::{is_program, php_label, State};
use crate::{files, get, settings, versions};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");
const LOGIN: &str = "com.biswashost.bhserve.login";
/// As ionCube calls it.
const CPU: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86-64" };

/// Is this a command of this file, here?
pub fn known(words: &[&str]) -> bool {
    match words {
        ["php", "ini", "path" | "reload"] | ["php", "ini", "path" | "reload", _] | ["tunnel"] | ["tunnel", "list" | "status"] | ["tunnel", "url", _] => true,
        ["install" | "update" | "uninstall", _, ..] | ["php"] | ["php", "status"] | ["php", "ioncube"] | ["php", "ioncube", _] => MAC,
        ["loginitem"] | ["loginitem", "enable" | "disable" | "status"] => MAC,
        _ => false,
    }
}

/// What Homebrew had before a change: what was broken already is not ours to repair.
struct Before {
    broken: BTreeSet<String>,
    /// Service, and which version of it was in use.
    kegs: BTreeMap<String, Option<PathBuf>>,
}

impl Work<'_> {
    pub fn packages(&mut self, words: &[&str]) -> Done {
        match words {
            ["install", keys @ ..] => self.install(keys),
            ["update", "all"] => self.update_all(),
            ["update", keys @ ..] => self.update(keys),
            ["uninstall", keys @ ..] => self.uninstall(keys),
            ["php", "ini", what, rest @ ..] => self.php_settings(what, rest.first().copied().unwrap_or("default")),
            ["php", "ioncube", rest @ ..] => self.ioncube(rest.first().copied().unwrap_or("all")),
            ["php", ..] => self.php_versions(),
            ["tunnel", "url", name] => {
                let url = is_name(name).then(|| files::text(self.ctx.home.join(format!("run/tunnel-{name}.url")))).flatten();
                self.print(url.unwrap_or_default().trim());
                Ok(())
            }
            ["tunnel", ..] => self.tunnels(),
            ["loginitem", "enable"] => self.at_login(true),
            ["loginitem", "disable"] => self.at_login(false),
            ["loginitem", ..] => {
                self.print(if login_file().is_some_and(|f| f.is_file()) { "enabled" } else { "disabled" });
                Ok(())
            }
            _ => Err(Failed),
        }
    }

    /// Something a script reads: only this.
    pub fn print(&mut self, text: &str) {
        self.show();
        if !text.is_empty() {
            print(format!("{text}\n").as_bytes());
        }
    }

    // ── Homebrew ────────────────────────────────────────────────────────────

    fn no_brew(&mut self) -> Done {
        if self.state.has_brew() { Ok(()) } else { self.run.refuse("Homebrew not found — install from https://brew.sh") }
    }

    /// Homebrew with its own words on the screen.
    fn brew_shown(&mut self, args: &[&str]) -> bool {
        self.show();
        self.state.brew(args).status().is_ok_and(|s| s.success())
    }
    /// The last lines it said, once it is done.
    fn brew_short(&mut self, args: &[&str]) -> bool {
        self.show();
        let (said, good) = ask(self.state.brew(args), Duration::from_secs(3600), Listen::ToEndWithErrors, everything);
        let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
        for line in lines.iter().skip(lines.len().saturating_sub(3)) {
            self.run.report.info(line);
        }
        self.show();
        good
    }
    /// None: Homebrew could not say.
    fn outdated(&self) -> Option<Vec<String>> {
        let (said, good) = ask(self.state.brew(&["outdated", "--quiet", "--formula"]), Duration::from_secs(300), Listen::ToEnd, everything);
        good.then(|| said.lines().map(|l| short(l.trim()).to_string()).collect())
    }

    /// What is installed has changed.
    pub fn look_again(&mut self) {
        self.state = State::new(self.ctx, std::mem::take(&mut self.state.config));
        self.run.computer = crate::programs::Computer::of(&self.state);
    }

    fn before(&self) -> Before {
        let kegs = self.state.installed_rows().into_iter().map(|(k, _)| { let keg = self.state.keg(&k); (k, keg) }).collect();
        Before { broken: broken(Path::new(&self.run.computer.prefix)), kegs }
    }

    fn install(&mut self, keys: &[&str]) -> Done {
        self.no_brew()?;
        let mut before = None;
        let mut good = true;
        // MongoDB is big and only for those who want it: on its own request only.
        let all: Vec<String> = if keys == ["all"] { self.state.keys().into_iter().filter(|k| k != "mongodb").collect() } else { keys.iter().map(|k| k.to_string()).collect() };
        for key in &all {
            if !self.state.is_known(key) {
                self.run.report.warn(format!("unknown service: {key} (skipped)"));
                continue;
            }
            if self.state.is_installed(key) {
                self.run.report.ok(format!("{key} already installed"));
                continue;
            }
            if before.is_none() {
                self.show();
                before = Some(self.before());
            }
            let mut formula = self.state.formula(key);
            self.run.report.title(&format!("Installing {key}  (brew install {formula})"));
            // It comes from its makers' own tap, and Homebrew loads such formulae only once they are trusted: these two.
            if key == "mongodb" {
                if !self.brew_shown(&["tap", "mongodb/brew"]) {
                    self.run.report.no("couldn't add MongoDB's Homebrew tap");
                    good = false;
                    continue;
                }
                let _ = all_output(self.state.brew(&["trust", "--formula", "mongodb/brew/mongodb-community", "mongodb/brew/mongodb-database-tools"]));
                formula = format!("mongodb/brew/{formula}");
            }
            // Judged by what is there, not by its exit code: it also fails when only the last step does, the links. BHServe
            // uses each package's own folder.
            self.brew_shown(&["install", &formula]);
            self.look_again();
            if self.state.is_installed(key) {
                self.run.report.ok(format!("{key} installed"));
                if key == "mongodb" {
                    self.mongo_setup();
                } else if key.starts_with("php") {
                    self.php_complete(key);
                }
            } else {
                self.run.report.no(format!("brew install {formula} failed"));
                good = false;
            }
        }
        if let Some(mut before) = before {
            self.repair(&mut before);
            self.restart_changed(&mut before);
        }
        if good { Ok(()) } else { Err(Failed) }
    }

    fn update(&mut self, keys: &[&str]) -> Done {
        self.no_brew()?;
        let _ = ask(self.state.brew(&["update"]), Duration::from_secs(600), Listen::ToEndWithErrors, everything);
        let mut before = self.before();
        let mut good = true;
        for key in keys {
            if !self.state.is_known(key) {
                self.run.report.warn(format!("unknown service: {key}"));
            } else if !self.state.is_installed(key) {
                self.run.report.warn(format!("{key} not installed"));
            } else {
                good &= self.update_one(key, &mut before).is_ok();
            }
        }
        self.restart_changed(&mut before);
        if good { Ok(()) } else { Err(Failed) }
    }

    fn update_all(&mut self) -> Done {
        self.run.report.title("Updating all installed services → latest stable");
        let keys: Vec<String> = self.state.installed_rows().into_iter().map(|(k, _)| k).collect();
        self.no_brew()?;
        self.show();
        let _ = ask(self.state.brew(&["update"]), Duration::from_secs(600), Listen::ToEndWithErrors, everything);
        let mut before = self.before();
        let failed: Vec<&String> = keys.iter().filter(|k| self.update_one(k, &mut before).is_err()).collect();
        self.restart_changed(&mut before);
        if failed.is_empty() {
            self.run.report.ok("all services updated to latest stable");
            return Ok(());
        }
        let failed: Vec<&str> = failed.into_iter().map(String::as_str).collect();
        self.run.refuse(format!("not updated: {}", failed.join(" ")))
    }

    fn update_one(&mut self, key: &str, before: &mut Before) -> Done {
        let formula = self.state.formula(key);
        self.run.report.title(&format!("Updating {key} → latest stable  (brew upgrade {formula})"));
        let good = self.brew_short(&["upgrade", &formula]);
        self.look_again();
        self.repair(before);
        if key.starts_with("php") {
            self.php_complete(key); // before it starts again
        }
        self.changed(key);
        before.kegs.insert(key.into(), self.state.keg(key));
        // It also fails over a side matter (a link, another package): only "still outdated" is a failed update. When it can't
        // even say that, the update counts as failed too.
        if !good && self.outdated().is_none_or(|old| old.iter().any(|f| f == short(&formula))) {
            return self.run.refuse(format!("{key} was not updated (Homebrew's message is above)"));
        }
        Ok(())
    }

    fn uninstall(&mut self, keys: &[&str]) -> Done {
        self.no_brew()?;
        let mut good = true;
        for key in keys {
            if !self.state.is_known(key) {
                self.run.report.warn(format!("unknown service: {key}"));
                continue;
            }
            if !self.state.is_installed(key) {
                self.run.report.warn(format!("{key} not installed"));
                continue;
            }
            let formula = self.state.formula(key);
            self.run.report.title(&format!("Uninstalling {key}  (brew uninstall {formula})"));
            self.show();
            if self.stop_one(key).is_err() {
                self.run.report.no(format!("{key} was not uninstalled: it could not be stopped"));
                good = false;
                continue;
            }
            if self.brew_shown(&["uninstall", &formula]) {
                self.run.report.ok(format!("{key} uninstalled"));
            } else {
                self.run.report.no("uninstall failed (a dependency may need it)");
                good = false;
            }
            self.look_again();
        }
        if good { Ok(()) } else { Err(Failed) }
    }

    /// Installing or updating one package can move a library to a new version, and Homebrew does not always bring along
    /// everything that used the old one. Repaired: updated, or the same version installed again when there is no newer one.
    fn repair(&mut self, before: &mut Before) {
        let prefix = PathBuf::from(&self.run.computer.prefix);
        // A repair can move a library that yet another package needs.
        for _ in 0..3 {
            let hurt: Vec<String> = broken(&prefix).difference(&before.broken).cloned().collect();
            if hurt.is_empty() {
                return;
            }
            self.run.report.title(&format!("Repairing packages this change broke: {}", hurt.join(" ")));
            let old = self.outdated().unwrap_or_default();
            for name in hurt.iter().filter(|n| old.contains(n)) {
                self.brew_short(&["upgrade", name]);
            }
            let still = broken(&prefix);
            for name in hurt.iter().filter(|n| still.contains(*n)) {
                self.brew_short(&["reinstall", name]);
            }
            let still = broken(&prefix);
            self.look_again();
            for name in hurt {
                if still.contains(&name) {
                    self.run.report.warn(format!("couldn't repair {name} — try: brew reinstall {name}"));
                    before.broken.insert(name);
                    continue;
                }
                self.run.report.ok(format!("{name} repaired"));
                // The same version installed again also needs a restart: forget the one we noted.
                for (key, keg) in &mut before.kegs {
                    if short(&self.state.formula(key)) == name {
                        *keg = None;
                    }
                }
            }
            self.show();
        }
    }

    /// The services that Homebrew replaced along the way.
    fn restart_changed(&mut self, before: &mut Before) {
        for (key, keg) in std::mem::take(&mut before.kegs) {
            if self.state.is_installed(&key) && self.state.keg(&key) != keg {
                self.run.report.info(format!("{key} was updated along with it"));
                self.changed(&key);
            }
        }
    }

    /// A new version is on the disk: one that runs starts again with it.
    fn changed(&mut self, key: &str) {
        self.show();
        let role = self.state.installed_rows().into_iter().find(|(k, _)| k == key).map(|(_, r)| r).unwrap_or_default();
        let runs = match role {
            "php" => self.state.php_running(key),
            "web" => self.state.is_running_now(key),
            "db" | "cache" | "mail" => self.state.service_runs(key),
            _ => false,
        };
        if runs && self.all_or_one("restart", key).is_err() {
            self.run.report.warn(format!("{key} didn't restart — start it again under Services to use the new version"));
        }
        let version = versions::of(&[PathBuf::from(self.state.program(key))]).pop().unwrap_or_default();
        self.run.report.ok(format!("{key} now {version}"));
        match key {
            "mariadb" | "mysql" => self.database_upgraded(),
            "mongodb" => self.mongo_upgraded(),
            _ => {}
        }
        self.show();
    }

    /// The usual set, on a Mac with nothing yet.
    pub fn core_stack(&mut self) -> Done {
        if !self.state.has_brew() {
            return self.run.refuse("Homebrew required first — install from https://brew.sh");
        }
        self.init()?;
        self.run.report.title("Installing core services");
        self.install(&["nginx", "php@8.5", "mariadb", "mkcert", "dnsmasq", "mailpit"])?;
        self.run.report.ok("core stack installed — add a site, then 'bhserve dns' + Start All");
        Ok(())
    }

    /// The program that opens a site to the internet.
    pub fn cloudflared(&mut self) -> Done {
        if !MAC {
            let program = &self.run.computer.cloudflared;
            if is_program(Path::new(program)) && succeeds(program, &["--version"]) {
                self.run.report.ok("cloudflared already installed");
                return Ok(());
            }
            return self.get(&["cloudflared"]);
        }
        if Path::new(&self.run.computer.prefix).join("bin/cloudflared").is_file() {
            self.run.report.ok("cloudflared already installed");
            return Ok(());
        }
        self.no_brew()?;
        self.run.report.title("Installing cloudflared");
        self.brew_shown(&["install", "cloudflared"]);
        if !Path::new(&self.run.computer.prefix).join("bin/cloudflared").is_file() {
            return self.run.refuse("install failed");
        }
        self.run.report.ok("cloudflared installed");
        Ok(())
    }

    // ── PHP ─────────────────────────────────────────────────────────────────

    fn php_settings(&mut self, what: &str, version: &str) -> Done {
        let key = self.state.php_named(version);
        if !self.state.is_known(&key) {
            return self.run.refuse(format!("unknown php version: {version}"));
        }
        if !self.state.is_installed(&key) {
            return self.run.refuse(format!("{key} not installed"));
        }
        if what == "path" {
            return match self.php_ini_file(&key) {
                Ok(file) => { self.print(&file.to_string_lossy()); Ok(()) }
                Err(why) => self.run.refuse(why),
            };
        }
        if !self.state.php_running(&key) {
            self.run.report.info(format!("{key} not running — changes apply on next start"));
            return Ok(());
        }
        // One of root (from a version up to 2.6) can't be stopped by the user; the others that ended with it come back.
        let was = self.end_servers_of_root(true)?;
        let others: Vec<String> = was.into_iter().filter(|k| *k != key).collect();
        let back = self.start_again(&others);
        if self.step(|w| w.run.php_stop(&key)).is_err() || self.php_start(&key).is_err() {
            return self.run.refuse(format!("{key} did not start again — check the php.ini you saved"));
        }
        self.run.report.ok(format!("php-fpm {key} reloaded"));
        back
    }

    /// The file the program that serves the sites uses. The command-line PHP can have another one (Debian: cli/ and fpm/).
    fn php_ini_file(&self, key: &str) -> Result<PathBuf, String> {
        let server = self.state.php_server(key);
        // Debian's belongs to root and is shared with PHP outside BHServe: there it is a copy of our own.
        let own = self.ctx.home.join(format!("php/ini/{}/php.ini", php_label(key)));
        if !MAC && own.is_file() {
            return Ok(own);
        }
        let info = php_info(&server).ok_or_else(|| format!("{key} does not say which php.ini it uses — nothing was changed"))?;
        let says = |what: &str| info.lines().find_map(|l| l.strip_prefix(what)).filter(|p| p.starts_with('/')).map(PathBuf::from);
        let used = says("Loaded Configuration File => ");
        let (file, from) = match (used, MAC) {
            (Some(file), true) => return Ok(file),
            (used, false) => (own, used),
            (None, true) => {
                let folder = says("Configuration File (php.ini) Path => ").ok_or_else(|| format!("{key} does not say where its php.ini belongs"))?;
                // The makers' example, or else what another version has.
                let examples = ["php.ini-development", "php.ini-production"].map(|n| folder.join(n));
                let others = self.state.installed_rows().into_iter().filter(|(k, r)| *r == "php" && k != key);
                let from = examples.into_iter().find(|f| f.is_file()).or_else(|| {
                    others.filter_map(|(k, _)| php_info(&self.state.php_server(&k))?.lines().find_map(|l| l.strip_prefix("Loaded Configuration File => ")).map(PathBuf::from)).find(|f| f.is_file())
                });
                (folder.join("php.ini"), from)
            }
        };
        let text = match from {
            // Once ours is there it is the one that counts, so it must not start without the settings in use now.
            Some(from) => std::fs::read(&from).map_err(|e| format!("{} can't be read — nothing was changed: {e}", from.display()))?,
            None => format!("; php.ini for {key} in BHServe\n; Add your settings below.\n").into_bytes(),
        };
        let _one = files::lock(&self.ctx.home, "files.lock").map_err(|e| format!("another change of BHServe can't be waited for: {e}"))?;
        if !file.is_file() {
            let mut change = Change::default();
            change.write_bytes(&file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))?;
            change.keep();
        }
        Ok(file)
    }

    pub fn php_rows(&self) -> Vec<String> {
        self.state.installed_rows().into_iter().filter(|(_, r)| *r == "php").map(|(k, _)| k).collect()
    }
    /// Where BHServe switches extensions on. (Linux: apt does it.)
    pub fn php_folder(&self, key: &str) -> PathBuf {
        self.ctx.home.join("php/conf.d").join(php_label(key))
    }

    fn php_versions(&mut self) -> Done {
        self.run.report.title("PHP versions");
        for key in self.php_rows() {
            let folder = self.php_folder(&key);
            let ioncube = if self.php_says(&key, "-v").to_lowercase().contains("ioncube php loader") {
                "loaded"
            } else if folder.join("00-ioncube.ini").is_file() {
                "yes"
            } else {
                "no"
            };
            let version = php_number(&self.state.program(&key));
            self.run.report.ok(format!("{key:<10} PHP {version}   ionCube: {ioncube}"));
        }
        Ok(())
    }

    /// What this PHP says with BHServe's own settings, as its workers have them: `-m` or `-v`.
    fn php_says(&self, key: &str, word: &str) -> String {
        let mut c = Command::new(self.state.program(key));
        c.args(["-d", "display_errors=1", "-d", "display_startup_errors=1", "-d", "html_errors=0", word]);
        c.env("PHP_INI_SCAN_DIR", format!("{}:", self.php_folder(key).display())).stderr(Stdio::null());
        all_output(c).0
    }
    /// What sites need and this PHP lacks, after its installation or update: extensions Homebrew has in files of their own
    /// (where its settings folder is gone, nothing loads them), ionCube, and MongoDB's when that is installed. An older
    /// BHServe did not look. Never a reason to say that PHP was not installed or updated.
    fn php_complete(&mut self, key: &str) {
        let before = self.php_says(key, "-m");
        if !is_list(&before) {
            self.run.report.warn(format!("{key} can't say which extensions it has: {}", complaint(&before, "")));
            return;
        }
        let folder = self.php_folder(key);
        let formula = self.state.formula(key);
        let files = Path::new(&self.run.computer.prefix).join("opt").join(short(&formula)).join("lib/php");
        let kinds: Vec<PathBuf> = std::fs::read_dir(files).into_iter().flatten().flatten().map(|f| f.path()).collect();
        for name in NEEDED.into_iter().chain(["opcache"]).filter(|n| !is_loaded(&before, n)) {
            let Some(library) = kinds.iter().map(|k| k.join(format!("{name}.so"))).find(|f| f.is_file()) else { continue };
            // Behind 00: ionCube must be the first.
            let file = folder.join(format!("10-{name}.ini"));
            let mut change = Change::default();
            let rest = without_library(&files::text(&file).unwrap_or_default(), name);
            if let Err(why) = write(&mut change, &file, &format!("{}extension=\"{}\"\n{rest}", if name == "opcache" { "zend_" } else { "" }, library.display())) {
                self.run.report.warn(format!("{key}: {why}"));
                continue;
            }
            // Not kept: it goes back to what it was.
            let said = self.php_says(key, "-m");
            if is_loaded(&said, name) {
                change.keep();
                self.run.report.ok(format!("{key} has {name} now"));
            } else {
                self.run.report.warn(format!("{key} can't load {name}: {}", complaint(&said, name)));
            }
        }
        let number = php_number(&self.state.program(key));
        if !is_loaded(&before, "ioncube") && get::ioncube_loaders(&self.ctx.home, CPU).is_ok() && self.loader(&number).is_file() {
            self.ioncube_on(key, &number);
        }
        if self.state.is_installed("mongodb") && number.split_once('.').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).is_some_and(|v: (u32, u32)| v >= (8, 1)) {
            let _ = self.mongo_added(key); // it starts again after all of this
        }
        self.show();
    }
    fn loader(&self, number: &str) -> PathBuf {
        self.ctx.home.join(format!("ioncube/ioncube/ioncube_loader_mac_{number}.so"))
    }
    fn ioncube_on(&mut self, key: &str, number: &str) -> bool {
        // 00: it must be the first of its kind that PHP loads.
        let file = self.php_folder(key).join("00-ioncube.ini");
        let rest = without_library(&files::text(&file).unwrap_or_default(), "ioncube_loader");
        let mut change = Change::default();
        match write(&mut change, &file, &format!("zend_extension=\"{}\"\n{rest}", self.loader(number).display())) {
            Ok(()) => {
                // Not kept: it goes back to what it was.
                let said = self.php_says(key, "-m");
                if is_list(&said) && !is_loaded(&said, "ioncube") {
                    self.run.report.warn(format!("{key} can't load ionCube: {}", complaint(&said, "ioncube")));
                    return false;
                }
                change.keep();
                self.run.report.ok(format!("ionCube configured for {key} (PHP {number})"));
                true
            }
            Err(why) => {
                self.run.report.warn(format!("{key}: {why}"));
                false
            }
        }
    }

    /// The loader for each version, or for one of them.
    fn ioncube(&mut self, target: &str) -> Done {
        if let Err(why) = get::ioncube_loaders(&self.ctx.home, CPU) {
            return self.run.refuse(why);
        }
        let loaders = self.ctx.home.join("ioncube/ioncube");
        let mut there: Vec<String> = std::fs::read_dir(&loaders).map(|l| {
            l.flatten().filter_map(|f| f.file_name().into_string().ok()?.strip_prefix("ioncube_loader_mac_")?.strip_suffix(".so").map(str::to_string)).filter(|v| !v.contains("_ts")).collect()
        }).unwrap_or_default();
        there.sort();
        let mut any = false;
        for key in self.php_rows() {
            if !(target == "all" || target == key || target == php_label(&key)) {
                continue;
            }
            let version = php_number(&self.state.program(&key));
            if !self.loader(&version).is_file() {
                self.run.report.warn(format!("{key}: ionCube has no macOS loader for PHP {version} on this Mac (available: {}). For ionCube-encoded apps (Blesta/WHMCS), set the site to one of those versions.", there.join(" ")));
                continue;
            }
            any |= self.ioncube_on(&key, &version);
        }
        if !any {
            return self.run.refuse("ionCube was not switched on for any PHP");
        }
        self.run.report.info("restart PHP-FPM to load it: bhserve restart all  (verify: bhserve php status)");
        Ok(())
    }

    // ── the rest ────────────────────────────────────────────────────────────

    fn tunnels(&mut self) -> Done {
        let run = self.ctx.home.join("run");
        for name in crate::commands::names_in(&run, "tunnel-", ".pid") {
            if self.state.processes.server(&run.join(format!("tunnel-{name}.pid")), "cloudflared") {
                let url = files::text(run.join(format!("tunnel-{name}.url"))).unwrap_or_default();
                self.print(&format!("  {name:<16} {}", url.trim()));
            }
        }
        Ok(())
    }

    /// macOS: open BHServe, hidden, when the user logs in.
    fn at_login(&mut self, on: bool) -> Done {
        let Some(file) = login_file() else { return self.run.refuse("your home folder is not known") };
        let me = crate::commands::user_id();
        succeeds("launchctl", &["bootout", &format!("gui/{me}/{LOGIN}")]);
        if on {
            let mut change = Change::default();
            if let Err(why) = write(&mut change, &file, LOGIN_ITEM) {
                return self.run.refuse(why);
            }
            change.keep();
            succeeds("launchctl", &["bootstrap", &format!("gui/{me}"), &file.to_string_lossy()]);
            succeeds("launchctl", &["enable", &format!("gui/{me}/{LOGIN}")]);
            // The one of versions before 2.0.
            succeeds("launchctl", &["bootout", &format!("gui/{me}/com.biswashost.bhserve.helper")]);
        } else if let Err(e) = std::fs::remove_file(&file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return self.run.refuse(format!("{} can't be removed: {e}", file.display()));
            }
        }
        self.run.report.ok(if on { "start-at-login enabled" } else { "start-at-login disabled" });
        Ok(())
    }
}

const LOGIN_ITEM: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.biswashost.bhserve.login</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/open</string>
    <string>-a</string>
    <string>/Applications/BHServe.app</string>
    <string>--args</string>
    <string>--background</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
</dict>
</plist>
"#;

fn login_file() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join("Library/LaunchAgents").join(format!("{LOGIN}.plist")))
}

/// "shivammathur/php/php@8.0" is php@8.0 to Homebrew's folders.
fn short(formula: &str) -> &str {
    formula.rsplit('/').next().unwrap_or(formula)
}

fn php_info(server: &Path) -> Option<String> {
    let mut c = Command::new(server);
    c.arg("-i").stderr(Stdio::null());
    let (said, good) = all_output(c);
    good.then_some(said)
}
/// 8.5
pub fn php_number(php: &str) -> String {
    let mut c = Command::new(php);
    // Its warnings go where its answers go.
    c.args(["-d", "error_reporting=0", "-d", "display_errors=0", "-r", "echo PHP_MAJOR_VERSION.'.'.PHP_MINOR_VERSION;"]).stderr(Stdio::null());
    let said = all_output(c).0;
    said.lines().map(str::trim).rfind(|l| settings::is_php_key(&format!("php@{l}"))).unwrap_or_default().to_string()
}

/// Packages with a program or library that needs a file of another package which is not there.
fn broken(prefix: &Path) -> BTreeSet<String> {
    // Without Apple's tools, asking only opens the window that installs them.
    if !succeeds("xcode-select", &["-p"]) {
        return BTreeSet::new();
    }
    let kegs: BTreeSet<PathBuf> = std::fs::read_dir(prefix.join("opt")).map(|l| l.flatten().filter_map(|k| k.path().canonicalize().ok()).collect()).unwrap_or_default();
    let mut programs = Vec::new();
    for keg in kegs {
        for part in ["bin", "sbin", "lib", "libexec"] {
            collect(&keg.join(part), &mut programs, 0);
        }
    }
    let mut said = String::new();
    for some in programs.chunks(200) {
        let mut c = crate::processes::system("otool");
        c.arg("-L").args(some).stderr(Stdio::null());
        said.push_str(&ask(c, Duration::from_secs(120), Listen::ToEnd, everything).0);
        said.push('\n');
    }
    missing(&said, prefix, |p| Path::new(p).exists())
}

fn collect(folder: &Path, all: &mut Vec<PathBuf>, deep: u8) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(list) = std::fs::read_dir(folder) else { return };
    for f in list.flatten() {
        // Not through links: they lead to other packages, or in circles.
        let Ok(kind) = f.file_type() else { continue };
        if kind.is_dir() && deep < 32 {
            collect(&f.path(), all, deep + 1);
        } else if kind.is_file() {
            let library = f.path().extension().is_some_and(|e| e == "dylib" || e == "so");
            if library || f.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                all.push(f.path());
            }
        }
    }
}

/// What `otool -L` says: a file with a colon, and below it, after a tab, what it needs.
fn missing(said: &str, prefix: &Path, there: impl Fn(&str) -> bool) -> BTreeSet<String> {
    let prefix = format!("{}/", prefix.display());
    let mut found = BTreeSet::new();
    let mut name = "";
    for line in said.lines() {
        let Some(needs) = line.strip_prefix('\t') else {
            // <prefix>/Cellar/<name>/<version>/lib/x.dylib:
            name = line.strip_prefix(&prefix).and_then(|l| l.split('/').nth(1)).unwrap_or_default();
            continue;
        };
        let needs = needs.split(" (compat").next().unwrap_or(needs);
        let Some(rest) = needs.strip_prefix(&prefix) else { continue };
        let own = ["opt", "Cellar"].iter().any(|d| rest.strip_prefix(d).and_then(|r| r.strip_prefix('/')).and_then(|r| r.split('/').next()) == Some(name));
        if !name.is_empty() && !own && !there(needs) {
            found.insert(name.to_string());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_is_gone() {
        let said = "/b/Cellar/rust/1.9/bin/rustc:\n\t/b/opt/llvm/lib/libLLVM.dylib (compatibility version 1.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n\
                    /b/Cellar/zstd/1.5/lib/libzstd.dylib:\n\t/b/opt/zstd/lib/libgone.dylib (compatibility version 1.0.0)\n\
                    /b/Cellar/curl/8/bin/curl:\n\t/b/opt/openssl@3/lib/libssl.dylib (compatibility version 3.0.0)\n";
        let found = missing(said, Path::new("/b"), |p| p.contains("openssl"));
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["rust"]);
        assert_eq!((short("shivammathur/php/php@8.0"), short("nginx")), ("php@8.0", "nginx"));
    }

    #[test]
    fn only_what_moved() {
        assert!(known(&["php", "ini", "path", "8.5"]) && known(&["tunnel"]) && !known(&["tunnel", "start", "shop"]) && !known(&["php", "mongodb"]) && !known(&["install"]));
        assert_eq!(known(&["install", "redis"]), MAC);
        assert_eq!(known(&["loginitem", "enable"]), MAC);
    }
}
