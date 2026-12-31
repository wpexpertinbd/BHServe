//! What only Linux needs in the commands of `commands.rs` and `packages.rs`: packages of the system, the names in
//! /etc/hosts, the browsers' trust in our certificates, OpenLiteSpeed, start with the computer, and the first setup.
//!
//! nginx, Apache and PHP always run as the user. What needs the administrator is a task of `bhserve-admin` (`admin.rs`);
//! here is decided which tasks, so that one command asks once.

use crate::admin::{self, task, Event, Not, Task};
use crate::change::Change;
use crate::commands::{answers, names_in, own_files, until, user_id, Work};
use crate::half::nginx_complaint;
use crate::processes::{all_output, birth_text, output_of, succeeds};
use crate::programs::{Done, Failed};
use crate::sites::write;
use crate::unix::{self, is_root, php_label, system_file};
use crate::site::SiteFile;
use crate::site_change::for_ols;
use crate::{fetch, files, settings};
use bhserve_admin::{ports, signature::signature_ok, tasks};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");
const DNSMASQ: &str = "/etc/dnsmasq.d/bhserve.conf";
const RESOLVED: &str = "/etc/systemd/resolved.conf.d/bhserve.conf";
const AUTHORITIES: &str = "/usr/local/share/ca-certificates";
const RELEASES: &str = "https://github.com/wpexpertinbd/BHServe/releases";
/// Set while the first setup runs: names that no site has yet are there on purpose.
const SETUP: &str = "BHSERVE_SETUP";
/// The number of the program the user started: all its helpers are one command.
pub const BY: &str = "BHSERVE_BY";

/// Is this a command of this file, here?
pub fn known(words: &[&str]) -> bool {
    !MAC && matches!(words,
        ["install" | "update" | "uninstall" | "bootstrap" | "_admin", _, ..] | ["bootstrap" | "self-update" | "self_update" | "selfupdate"]
        | ["php"] | ["php", "status"] | ["php", "ioncube"] | ["php", "ioncube", _]
        | ["helper"] | ["helper", "status" | "install" | "uninstall"] | ["loginitem"] | ["loginitem", "enable" | "disable" | "status"]
        | ["dns"] | ["dns", "hosts" | "wildcard"] | ["_step", "names" | "trust" | "ols" | "web"])
}

/// What one command remembers about the administrator.
#[derive(Default)]
pub(crate) struct Asked {
    /// The user said no: the same command does not ask again.
    no: bool,
    /// How `ports on` ended.
    pub ports: Option<Result<(), Not>>,
    /// It is stopped only to be started again.
    pub again: bool,
    /// Linux: the administrator has put a new nginx in the place of the old one. This restart is done with it.
    pub web: bool,
    /// macOS: how `dns on` ended.
    pub dns: Option<bool>,
    /// Services that could not be started or stopped, to be told once.
    failed: Vec<String>,
}

impl Asked {
    pub fn gone_wrong(&self, key: &str) -> bool {
        self.failed.iter().any(|k| k == key)
    }
}

/// What systemd did, asked directly.
enum Direct {
    Good,
    /// There is no rule that lets this user do it.
    NotAllowed,
    Failed,
}

impl Work<'_> {
    pub fn linux(&mut self, words: &[&str]) -> Done {
        match words {
            ["install", keys @ ..] => self.linux_install(keys),
            ["update", keys @ ..] => self.linux_update(keys),
            ["uninstall", keys @ ..] => self.linux_uninstall(keys),
            ["php", "ioncube", rest @ ..] => self.linux_ioncube(rest.first().copied().unwrap_or("all")),
            ["php", ..] => self.linux_php_versions(),
            ["helper", "install"] => self.without_password(),
            ["helper", "uninstall"] => self.asked(&[task(&["ports", "off"])]),
            ["helper", ..] => {
                if unix::linux_without_password() {
                    self.run.report.ok("password-less control: on (start and stop never ask)");
                } else {
                    self.run.report.info("password-less control: off (the first start asks for your password once and sets it up)");
                }
                Ok(())
            }
            ["loginitem", "enable"] => self.with_the_computer(true),
            ["loginitem", "disable"] => self.with_the_computer(false),
            ["loginitem", ..] => {
                self.print(if starts_with_computer() { "enabled" } else { "disabled" });
                Ok(())
            }
            ["dns", "wildcard"] => self.all_names(),
            ["dns", ..] => self.names_of_sites(),
            ["_step", "names"] => self.names(),
            ["_step", "trust"] => self.trust(),
            ["_step", "ols"] => self.ols_sites(),
            ["_step", ..] => self.web_follows(),
            ["_admin", words @ ..] => {
                let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
                self.asked(&[words])
            }
            ["bootstrap", options @ ..] => self.first_setup(options),
            _ => self.self_update(),
        }
    }

    // ── the administrator ───────────────────────────────────────────────────

    /// One question for all of these tasks. What they say is shown as it comes.
    fn ask(&mut self, all: &[Task]) -> Result<(), Not> {
        self.ask_with(all, None, &mut |e| if let Event::Text(t) = e { admin::show(t) })
    }
    fn asked(&mut self, all: &[Task]) -> Done {
        self.ask(all).map_err(|_| Failed)
    }
    fn ask_with(&mut self, all: &[Task], input: Option<std::fs::File>, hear: &mut dyn FnMut(Event)) -> Result<(), Not> {
        if all.is_empty() {
            return Ok(());
        }
        self.show();
        // An installation takes minutes, and somebody may think long about the password: nobody waits for us meanwhile.
        self.run.lock = None;
        if self.said_no() {
            return Err(Not::Declined);
        }
        let done = admin::with(all, input, hear);
        if done == Err(Not::Declined) {
            self.permit.no = true;
            let _ = std::fs::write(self.no_file(), command_now());
        }
        done
    }
    /// Which of them were done. What they say is only shown when it is needed: this command has its own words.
    pub fn ask_each(&mut self, all: &[Task], shown: bool) -> Vec<bool> {
        let mut good = vec![false; all.len()];
        let mut said = Vec::new();
        let done = self.ask_with(all, None, &mut |e| match e {
            Event::Text(t) if shown => admin::show(t),
            Event::Text(t) => said.extend_from_slice(t),
            Event::Ended(n, ok) => if let Some(g) = n.checked_sub(1).and_then(|n| good.get_mut(n)) { *g = ok },
            Event::Begins(_) => {}
        });
        if done == Err(Not::Declined) {
            admin::show(&said);
        }
        // A single one has no beginning and end of its own.
        if let [one] = good.as_mut_slice() {
            *one = done.is_ok();
        }
        good
    }

    fn no_file(&self) -> PathBuf {
        self.ctx.home.join("run/said-no")
    }
    /// The user closed the window already, in this program or in another part of the same command.
    fn said_no(&mut self) -> bool {
        self.permit.no = self.permit.no || files::text(self.no_file()).is_some_and(|t| t == command_now());
        self.permit.no
    }

    /// From now on nginx may use its ports and the user may start and stop the databases. Asked once per command.
    fn ports_on(&mut self) -> Result<(), Not> {
        if let Some(done) = self.permit.ports {
            return done;
        }
        let done = self.ask(&[task(&["ports", "on"])]);
        self.permit.ports = Some(done);
        done
    }
    /// Where the system refuses the setting, the administrator changes the nginx that runs for a new one, now: `web` says
    /// that nothing is left to do for it.
    pub fn linux_may_start_again(&mut self) -> bool {
        if !unix::linux_ports_refused() {
            match self.ports_on() {
                Ok(()) if !self.state.needs_root_ports() => return true,
                Ok(()) | Err(Not::PortsRefused) => {}
                Err(_) => return false,
            }
        }
        self.permit.web = self.web_with_admin().is_ok();
        self.permit.web
    }
    fn web_with_admin(&mut self) -> Done {
        if !self.usual_folder() {
            return self.run.refuse("this system lets nobody but the administrator open ports below 1024, and that only works with BHServe's usual folder (~/.bhserve) — choose other ports in the settings (8080 and 8443, say)");
        }
        if let Err(why) = self.nginx_files() {
            return self.run.refuse(why);
        }
        self.asked(&[task(&["web", "start"])])
    }
    /// Would `ports on` change anything here, and nothing else? It also ends what an old version runs as root: for that
    /// there is `end_servers_of_root`, which brings it back.
    fn can_be_set_up(&self) -> bool {
        unix::servers_of_root(&self.ctx.home).is_empty() && !(is_root() || unix::linux_without_password() || unix::linux_of_another() || unix::linux_ports_refused())
    }

    fn without_password(&mut self) -> Done {
        if is_root() {
            return self.run.refuse("root needs no password and may use every port already");
        }
        let was = self.end_servers_of_root(true)?;
        let done = self.ports_on();
        let back = self.start_again(&was);
        match done {
            Ok(()) | Err(Not::PortsRefused) if back.is_err() => back,
            Ok(()) => Ok(()),
            Err(Not::PortsRefused) => {
                self.run.report.info("databases start and stop without a password now; nginx still asks at every start");
                Ok(())
            }
            Err(_) => Err(Failed),
        }
    }

    // ── what a version up to 2.6 started as root ────────────────────────────

    /// Only the administrator can end them; from now on they run as the user. What comes back is what ran.
    /// `stays`: nginx has to come back after it, so its settings have to be good now.
    pub fn end_servers_of_root(&mut self, stays: bool) -> Result<Vec<String>, Failed> {
        let was = unix::servers_of_root(&self.ctx.home);
        if was.is_empty() {
            return Ok(was);
        }
        if stays && was.iter().any(|k| k == "nginx") {
            if let Some(why) = nginx_complaint(&self.ctx.home, &self.run.computer.nginx) {
                self.run.report.no(why);
                return self.run.refuse("a site's nginx config has an error — fix it first; until then everything runs on as it is").map(|()| was);
            }
        }
        self.run.report.info("nginx, Apache and PHP run as you from now on, not as the administrator any more — this needs your password once");
        let _ = self.ports_on();
        self.state.processes = crate::processes::Processes::now();
        let left = unix::servers_of_root(&self.ctx.home);
        if !left.is_empty() {
            self.run.report.no(format!("still running as the administrator, so nothing was changed: {}", left.join(" ")));
            return Err(Failed);
        }
        own_files(&self.ctx.home);
        Ok(was)
    }
    pub fn start_again(&mut self, keys: &[String]) -> Done {
        let mut all = Ok(());
        for key in keys {
            let done = match key.as_str() {
                "nginx" => self.nginx_start(),
                "httpd" => self.apache_start(),
                _ => self.php_start(key),
            };
            if done.is_err() {
                self.run.report.no(format!("{key} did not start again — bhserve start {key}"));
                all = done;
            }
        }
        self.show();
        all
    }

    // ── starting and stopping ───────────────────────────────────────────────

    /// nginx where this user may not listen on its ports yet. None: nothing stands in the way of a usual start.
    pub fn nginx_with_admin(&mut self) -> Option<Done> {
        if !self.state.needs_root_ports() {
            return None;
        }
        if !unix::linux_ports_refused() && !self.state.is_running_now("nginx") {
            match self.ports_on() {
                Ok(()) if !self.state.needs_root_ports() => return None,
                Ok(()) | Err(Not::PortsRefused) => {}
                Err(_) => return Some(Err(Failed)),
            }
        }
        if self.state.is_running_now("nginx") {
            return None; // which says so
        }
        Some(self.web_with_admin())
    }

    /// systemd, where this user may; as root always.
    fn direct(&self, action: &str, key: &str) -> Direct {
        if key == "openlitespeed" || key == "dnsmasq" {
            return Direct::NotAllowed; // not in the rule
        }
        match self.state.control(action, key) {
            (_, true) => Direct::Good,
            // sudo's own words, before systemd was ever asked. No words: sudo is not there.
            (said, false) if said.trim().is_empty() || said.starts_with("sudo") => Direct::NotAllowed,
            _ => Direct::Failed,
        }
    }
    /// OpenLiteSpeed gets the list of its sites first. Without any that ends it, so it is started after.
    fn service_tasks(&mut self, action: &str, key: &str) -> Result<Vec<Task>, String> {
        let one = task(&["service", action, key]);
        if key != "openlitespeed" || action != "start" {
            return Ok(vec![one]);
        }
        let sites = self.ols_task()?;
        Ok(if sites.len() > 2 { vec![sites] } else { vec![sites, one] })
    }

    /// Several at once, and one question for those that need it. Who failed is told when its turn comes.
    pub fn control_all(&mut self, action: &str, keys: &[String]) {
        let mut asking = Vec::new();
        for key in keys {
            match self.direct(action, key) {
                Direct::Good => {}
                Direct::NotAllowed => asking.push(key.clone()),
                Direct::Failed => self.permit.failed.push(key.clone()),
            }
        }
        let (mut all, mut whose) = (Vec::new(), Vec::new());
        for key in asking {
            match self.service_tasks(action, &key) {
                Ok(tasks) => {
                    whose.extend(tasks.iter().map(|_| key.clone()));
                    all.extend(tasks);
                }
                Err(why) => {
                    self.run.report.warn(format!("{key}: {why}"));
                    self.permit.failed.push(key);
                }
            }
        }
        let good = self.ask_each(&all, false);
        self.permit.failed.extend(whose.into_iter().zip(good).filter(|(_, good)| !good).map(|(k, _)| k));
    }

    /// Everything "start all" needs the administrator for, before it starts: one question, not one per server.
    pub fn allow_start(&mut self, nginx: bool, services: &[String]) {
        let down: Vec<String> = services.iter().filter(|k| !self.state.service_runs(k)).cloned().collect();
        let ports = nginx && self.state.needs_root_ports();
        if self.can_be_set_up() && (ports || !down.is_empty()) {
            let _ = self.ports_on();
        }
        self.control_all("start", &down);
    }

    pub fn linux_control(&mut self, action: &str, key: &str) -> Done {
        if !self.permit.gone_wrong(key) {
            let mut done = self.direct(action, key);
            // The first start sets it up for all that follow; a stop alone is not worth a change of the system.
            if matches!(done, Direct::NotAllowed) && action != "stop" && key != "openlitespeed" && self.can_be_set_up() && matches!(self.ports_on(), Ok(()) | Err(Not::PortsRefused)) {
                done = self.direct(action, key);
            }
            if matches!(done, Direct::NotAllowed) {
                let all = match self.service_tasks(action, key) {
                    Ok(all) => all,
                    Err(why) => return self.run.refuse(format!("{key}: {why}")),
                };
                done = if self.ask_each(&all, false).iter().all(|good| *good) { Direct::Good } else { Direct::Failed };
            }
            if matches!(done, Direct::Good) || (action == "stop" && !self.permit.no && until(Duration::from_secs(5), || !self.state.service_runs(key))) {
                return Ok(());
            }
            self.permit.failed.push(key.into());
        }
        if self.permit.no {
            return self.run.refuse(format!("{key} {action}: the administrator's approval is missing"));
        }
        let unit = tasks::unit(key).unwrap_or(key);
        self.run.refuse(format!("{key} {action} failed — see: journalctl -u {unit}"))
    }

    /// OpenLiteSpeed and dnsmasq.
    pub fn linux_other(&mut self, action: &str, word: &str) -> Done {
        let key = if word == "ols" { "openlitespeed" } else { word };
        if !self.state.is_installed(key) {
            return self.run.refuse(format!("{key} is not installed — bhserve install {key}"));
        }
        self.linux_control(action, key)?;
        self.run.report.ok(format!("{key} {action}"));
        Ok(())
    }

    /// After a change of a site: its name leads here, and nginx knows it.
    fn web_follows(&mut self) -> Done {
        let was = self.end_servers_of_root(true)?;
        let back = self.start_again(&was);
        let named = self.names().and(back);
        if self.state.is_running_now("nginx") {
            self.step(|w| w.run.nginx_reload())?;
            // It answers from the old settings for a moment: a site opened at once got another site's certificate.
            std::thread::sleep(Duration::from_millis(500));
        } else if self.nginx_start().is_err() {
            self.run.report.warn("start nginx to serve the site (bhserve start nginx)");
            return Err(Failed);
        }
        named
    }

    // ── names ───────────────────────────────────────────────────────────────

    /// What has to change so that the names of all sites lead to this computer.
    fn name_tasks(&self, more: &[String]) -> Result<Vec<Task>, String> {
        let mut want: Vec<String> = more.to_vec();
        for (_, text) in self.state.site_texts()? {
            want.extend(server_names(&text));
        }
        want.sort();
        want.dedup();
        let hosts = files::text(system_file("/etc/hosts")).unwrap_or_default();
        let have = hosts_names(&hosts);
        let differs = if std::env::var_os(SETUP).is_some() { want.iter().any(|n| !have.contains(n)) } else { want != have };
        let mut all = Vec::new();
        if differs {
            all.push(std::iter::once("names".to_string()).chain(want).collect());
        }
        // DNS for all names was made for another ending.
        let tld = self.state.setting("tld", "test");
        if files::text(system_file(DNSMASQ)).is_some_and(|t| !t.contains(&format!("address=/{tld}/"))) {
            all.push(task(&["dns", "on", &tld]));
        }
        Ok(all)
    }
    fn names(&mut self) -> Done {
        match self.name_tasks(&[]) {
            Err(why) => {
                self.run.report.warn(format!("/etc/hosts was left as it is: {why}"));
                Err(Failed)
            }
            Ok(all) => self.asked(&all).inspect_err(|_| self.run.report.no("/etc/hosts does not have the names of your sites as they are now, so a new one won't open yet — try again with: bhserve dns")),
        }
    }

    fn names_of_sites(&mut self) -> Done {
        self.run.report.title("DNS: /etc/hosts mode (default)");
        let mut all = match self.name_tasks(&[]) {
            Ok(all) => all,
            Err(why) => return self.run.refuse(why),
        };
        if [DNSMASQ, RESOLVED].iter().any(|f| system_file(f).exists()) {
            all.retain(|t| t.first().is_some_and(|w| w != "dns"));
            all.push(task(&["dns", "off"]));
        }
        self.asked(&all)?;
        self.run.report.ok("all BHServe domains point to 127.0.0.1 via /etc/hosts");
        self.run.report.info(format!("for true wildcard *.{}: bhserve dns wildcard", self.state.setting("tld", "test")));
        Ok(())
    }
    fn all_names(&mut self) -> Done {
        let tld = self.state.setting("tld", "test");
        let mut all = Vec::new();
        if !self.state.is_installed("dnsmasq") {
            all.push(task(&["package", "install", "dnsmasq"]));
        }
        all.push(task(&["dns", "on", &tld]));
        self.asked(&all)?;
        self.run.report.info(format!("test:  getent hosts anything.{tld}"));
        Ok(())
    }

    // ── HTTPS ───────────────────────────────────────────────────────────────

    fn trust_tasks(&self) -> Vec<Task> {
        let mut all = Vec::new();
        if !Path::new("/usr/bin/certutil").is_file() {
            all.push(task(&["package", "install", "certutil"]));
        }
        if !system_trusts(authority().and_then(|f| tasks::certificate_in(&files::text(f)?))) {
            all.push(task(&["trust"]));
        }
        all
    }
    /// This computer and its browsers believe the certificates of our sites.
    fn trust(&mut self) -> Done {
        if !self.state.is_installed("mkcert") {
            return Ok(());
        }
        let all = self.trust_tasks();
        let asked = self.asked(&all);
        self.browsers(true).and(asked)
    }
    /// Browsers have lists of their own, in folders of the user.
    pub fn browsers(&mut self, told: bool) -> Done {
        let Some((file, pem)) = authority().and_then(|f| Some((f.clone(), files::bytes(&f).ok()?))) else { return Err(Failed) };
        if !Path::new("/usr/bin/certutil").is_file() {
            if told {
                self.run.report.warn("certutil missing — browsers won't trust *.test (sudo apt install libnss3-tools)");
            }
            return Err(Failed);
        }
        let sum: String = Sha256::digest(&pem).iter().take(6).map(|b| format!("{b:02x}")).collect();
        let (mut good, mut bad) = (0, 0);
        for folder in browser_folders(&user_home()) {
            let list = format!("sql:{}", folder.display());
            let there = folder.join("cert9.db").is_file() || (private_folder(&folder) && succeeds("certutil", &["-N", "--empty-password", "-d", &list]));
            if there && succeeds("certutil", &["-A", "-d", &list, "-t", "C,,", "-n", &format!("BHServe local CA {sum}"), "-i", &file.to_string_lossy()]) { good += 1 } else { bad += 1 }
        }
        if !told {
            return Ok(());
        }
        if bad > 0 {
            self.run.report.warn(format!("{bad} browser profile(s) could not be updated"));
        }
        if good == 0 {
            return Err(Failed);
        }
        self.run.report.ok("HTTPS certificates trusted by this computer's browsers (reopen a browser that is already running)");
        Ok(())
    }

    // ── OpenLiteSpeed ───────────────────────────────────────────────────────

    /// `ols sites` with all of its sites: name, names in the browser, folder, PHP.
    fn ols_task(&mut self) -> Result<Task, String> {
        if !self.usual_folder() {
            return Err("OpenLiteSpeed only works with BHServe's usual folder (~/.bhserve)".into());
        }
        let mut all = task(&["ols", "sites"]);
        for (name, text) in self.state.site_texts()? {
            let site = SiteFile::parse(&text);
            if site.server != "ols" {
                continue;
            }
            let names: Vec<String> = std::iter::once(site.domain).chain(site.aliases).filter(|n| tasks::is_domain(n)).collect();
            // One it can't take must not keep the others from working.
            match for_ols(&name, &names, &site.root, &site.php, &self.state.default_php()) {
                Ok(one) => all.extend(one),
                Err(why) => self.run.report.warn(format!("{name}: {why}")),
            }
        }
        Ok(all)
    }
    fn ols_sites(&mut self) -> Done {
        if !self.state.is_installed("openlitespeed") {
            return Ok(());
        }
        match self.ols_task() {
            Ok(all) => self.asked(&[all]),
            Err(why) => self.run.refuse(format!("OpenLiteSpeed was left as it is: {why}")),
        }
    }
    /// The administrator's half only knows `~/.bhserve`: nobody can lead it to another folder.
    fn usual_folder(&self) -> bool {
        self.ctx.home == user_home().join(".bhserve")
    }

    // ── packages ────────────────────────────────────────────────────────────

    /// The names that can be done; the others are told.
    fn wanted(&mut self, keys: &[&str], installed: bool) -> (Vec<String>, bool) {
        let mut good = true;
        let mut all = Vec::new();
        for key in keys {
            if !self.state.is_known(key) {
                self.run.report.warn(format!("unknown service: {key}{}", if installed { "" } else { " (skipped)" }));
                good &= !installed;
            } else if installed && !self.state.is_installed(key) {
                self.run.report.warn(format!("{key} not installed"));
                good = false;
            } else {
                all.push(key.to_string());
            }
        }
        (all, good)
    }

    fn linux_install(&mut self, keys: &[&str]) -> Done {
        // MariaDB and MySQL can't be there both, and MongoDB is only for those who want it.
        let mysql = self.state.is_installed("mysql");
        let everything: Vec<String> = self.state.keys().into_iter().filter(|k| k != "mysql" && k != "mongodb" && !(k == "mariadb" && mysql)).collect();
        let keys: Vec<&str> = if keys == ["all"] { everything.iter().map(String::as_str).collect() } else { keys.to_vec() };
        let (mut keys, _) = self.wanted(&keys, false);
        keys.retain(|key| {
            // Its server knows the user by name, or else has to be told.
            let known = !key.starts_with("postgresql@") || succeeds("psql", &["-qAtc", "select 1", "postgres"]);
            let done = self.state.is_installed(key) && known;
            if done {
                self.run.report.ok(format!("{key} already installed"));
            }
            !done
        });
        let mut all: Vec<Task> = keys.iter().map(|k| task(&["package", "install", k])).collect();
        let trust = keys.iter().any(|k| k == "mkcert");
        if trust {
            all.push(task(&["trust"]));
        }
        let good = self.ask_each(&all, true);
        self.look_again();
        let mut done = Ok(());
        if trust && good.last() != Some(&true) {
            self.run.report.no("this computer does not trust BHServe's certificates yet, so browsers will warn — try again with: bhserve secure <site>");
            done = Err(Failed);
        }
        for (key, good) in keys.iter().zip(&good) {
            if !good || !self.state.is_installed(key) {
                if *good {
                    self.run.report.no(format!("{key} did not install (its program is missing)"));
                }
                done = Err(Failed);
                continue;
            }
            done = self.installed(key).and(done);
        }
        done
    }
    /// The user's half of an installation.
    fn installed(&mut self, key: &str) -> Done {
        if key.starts_with("php@") {
            let chosen = settings::php_key(&self.state.setting("default_php", "8.5"));
            if !self.state.is_installed(&chosen) {
                self.old(&["config", "set", "default_php", key], false);
                self.reread();
                self.run.report.info(format!("default PHP set to {}", php_label(key)));
            }
        }
        match key {
            "mkcert" => self.browsers(true),
            "mongodb" => {
                self.show();
                if self.old(&["_next", "mongo-setup"], true) { Ok(()) } else { Err(Failed) }
            }
            _ => Ok(()),
        }
    }
    fn reread(&mut self) {
        if let Ok(config) = settings::read(&self.ctx.home) {
            self.state.config = config;
        }
    }

    fn linux_update(&mut self, keys: &[&str]) -> Done {
        let everything: Vec<String> = self.state.installed_rows().into_iter().map(|(k, _)| k).collect();
        let keys: Vec<&str> = if keys == ["all"] { everything.iter().map(String::as_str).collect() } else { keys.to_vec() };
        let (keys, known) = self.wanted(&keys, true);
        let rows = self.state.installed_rows();
        let role = |key: &str| rows.iter().find(|(k, _)| k == key).map(|(_, r)| *r).unwrap_or_default();
        let runs: Vec<bool> = keys.iter().map(|k| match role(k) {
            "php" => self.state.php_running(k),
            "web" if k != "openlitespeed" => self.state.is_running_now(k),
            "db" | "cache" | "mail" => self.state.service_runs(k),
            _ => false,
        }).collect();
        let mut all: Vec<Task> = keys.iter().map(|k| task(&["package", "update", k])).collect();
        // The databases of the system start again by themselves; these two do not.
        let again: Vec<(usize, &String)> = keys.iter().enumerate().filter(|(i, k)| runs.get(*i) == Some(&true) && matches!(k.as_str(), "mailpit" | "mongodb")).collect();
        all.extend(again.iter().map(|(_, k)| task(&["service", "restart", k])));
        let good = self.ask_each(&all, true);
        self.look_again();
        let mut done = if known { Ok(()) } else { Err(Failed) };
        for (i, key) in keys.iter().enumerate() {
            if good.get(i) != Some(&true) {
                done = Err(Failed);
                continue;
            }
            let started = match role(key) {
                _ if runs.get(i) != Some(&true) => true,
                "php" | "web" => self.all_or_one("restart", key).is_ok(),
                _ => again.iter().position(|(n, _)| *n == i).is_none_or(|n| good.get(keys.len() + n) == Some(&true)),
            };
            if !started {
                self.run.report.no(format!("{key} was updated, but did not start again"));
                done = Err(Failed);
            }
        }
        done
    }

    fn linux_uninstall(&mut self, keys: &[&str]) -> Done {
        let (keys, _) = self.wanted(keys, true);
        let mut stopped = Vec::new();
        // What still belongs to root can't be stopped by the user. The rest of it comes back at once.
        let of_root = unix::servers_of_root(&self.ctx.home);
        let was = if keys.iter().any(|k| of_root.contains(k)) { self.end_servers_of_root(!keys.iter().any(|k| k == "nginx"))? } else { Vec::new() };
        let (going, staying): (Vec<String>, Vec<String>) = was.into_iter().partition(|k| keys.contains(k));
        let back = self.start_again(&staying);
        stopped.extend(going);
        for key in &keys {
            // Ours end here; those of the system are ended by their packages.
            let runs = if key.starts_with("php@") { self.state.php_running(key) } else { matches!(key.as_str(), "nginx" | "httpd") && self.state.is_running_now(key) };
            if runs {
                if self.stop_one(key).is_err() {
                    let _ = self.start_again(&stopped);
                    return self.run.refuse(format!("nothing was uninstalled: {key} does not stop"));
                }
                stopped.push(key.clone());
            }
        }
        let all: Vec<Task> = keys.iter().map(|k| task(&["package", "remove", k])).collect();
        let good = self.ask_each(&all, true);
        self.look_again();
        // Still there: it runs again as before.
        stopped.retain(|k| self.state.is_installed(k));
        let again = self.start_again(&stopped);
        if good.iter().all(|g| *g) { back.and(again) } else { Err(Failed) }
    }

    // ── PHP ─────────────────────────────────────────────────────────────────

    fn linux_php_versions(&mut self) -> Done {
        self.run.report.title("PHP versions");
        for key in self.php_rows() {
            let label = php_label(&key).to_string();
            let mut c = Command::new(self.state.program(&key));
            c.arg("-v").stderr(std::process::Stdio::null());
            let ioncube = if all_output(c).0.to_lowercase().contains("ioncube") {
                "loaded"
            } else if system_file(&format!("/etc/php/{label}/fpm/conf.d/00-bhserve-ioncube.ini")).is_file() {
                "yes"
            } else {
                "no"
            };
            self.run.report.ok(format!("{key:<10} PHP {label}   ionCube: {ioncube}"));
        }
        Ok(())
    }

    fn linux_ioncube(&mut self, target: &str) -> Done {
        let versions: Vec<String> = self.php_rows().iter().filter(|k| target == "all" || target == *k || target == php_label(k)).map(|k| php_label(k).to_string()).collect();
        if versions.is_empty() {
            return self.run.refuse(format!("no such PHP is installed: {target}"));
        }
        self.asked(&[["ioncube".to_string()].into_iter().chain(versions.iter().cloned()).collect()])?;
        for v in &versions {
            // An older version put a loader there that Linux can't load.
            let _ = std::fs::remove_file(self.ctx.home.join(format!("php/conf.d/{v}/00-ioncube.ini")));
        }
        self.run.report.info("restart PHP-FPM to load it: bhserve restart all  (verify: bhserve php status)");
        Ok(())
    }

    // ── start with the computer ─────────────────────────────────────────────

    fn with_the_computer(&mut self, on: bool) -> Done {
        if on && !self.usual_folder() {
            return self.run.refuse(format!("only the usual folder can start with the computer: {}", user_home().join(".bhserve").display()));
        }
        self.asked(&[task(&["boot", if on { "on" } else { "off" }])])?;
        self.at_the_login(on)
    }
    /// The icon in the bar at the login, and no unit of the user from before 1.0.50, which would start everything twice.
    fn at_the_login(&mut self, on: bool) -> Done {
        let config = user_home().join(".config");
        succeeds("systemctl", &["--user", "disable", "bhserve.service"]);
        for old in ["systemd/user/bhserve.service", "systemd/user/default.target.wants/bhserve.service"] {
            let _ = std::fs::remove_file(config.join(old));
        }
        let file = config.join("autostart/com.biswashost.bhserve-tray.desktop");
        if on {
            let mut change = Change::default();
            if let Err(why) = write(&mut change, &file, TRAY) {
                return self.run.refuse(why);
            }
            change.keep();
            self.run.report.ok("tray will appear at login");
        } else if let Err(e) = std::fs::remove_file(&file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return self.run.refuse(format!("{} can't be removed: {e}", file.display()));
            }
        }
        Ok(())
    }

    // ── BHServe itself ──────────────────────────────────────────────────────

    fn self_update(&mut self) -> Done {
        self.run.report.title("Checking for the latest BHServe release…");
        self.show();
        let now = output_of("dpkg-query", &["-W", "-f=${Status}|${Version}", "bhserve"]);
        let (whole, now) = now.split_once('|').map_or((false, ""), |(s, v)| (s.ends_with(" ok installed"), v.trim()));
        // The feed, not the API: that one allows 60 questions an hour for everybody behind one address.
        let feed = match fetch::text(&format!("{RELEASES}.atom")) {
            Ok(feed) => feed,
            Err(why) => return self.run.refuse(format!("couldn't reach GitHub ({why}) — try again later, or download from {RELEASES}")),
        };
        let Some(latest) = newest(&feed) else { return self.run.refuse(format!("no Linux release found — see {RELEASES}")) };
        self.run.report.info(format!("installed: {}    latest: {latest}", if now.is_empty() { "unknown" } else { now }));
        // The version alone is not enough: a package whose installation broke off has it too.
        if whole && numbers(now) >= numbers(&latest) {
            self.run.report.ok(format!("already up to date ({now})"));
            return Ok(());
        }
        self.run.report.title(&format!("Downloading + installing {latest}…"));
        self.show();
        let name = format!("bhserve_{latest}_{}.deb", output_of("dpkg", &["--print-architecture"]).trim());
        match self.download(&latest, &name) {
            Ok((package, signature, _work)) => self.ask_with(&[task(&["update", &name, &signature])], Some(package), &mut |e| if let Event::Text(t) = e { admin::show(t) }).map_err(|_| Failed),
            Err(why) => self.run.refuse(why),
        }
    }
    /// The administrator's half checks the signature of what it gets; here it saves a question for nothing.
    fn download(&self, version: &str, name: &str) -> Result<(std::fs::File, String, fetch::Work), String> {
        let work = fetch::Work::new(&self.ctx.home, "update")?;
        let from = format!("{RELEASES}/download/linux-v{version}/{name}");
        let (package, letters) = (work.0.join("bhserve.deb"), work.0.join("bhserve.deb.sig"));
        fetch::file(&from, &package, fetch::As::BHServe)?;
        fetch::file(&format!("{from}.sig"), &letters, fetch::As::BHServe)?;
        let signature = files::text(&letters).unwrap_or_default().trim().to_string();
        let mut file = std::fs::File::open(&package).map_err(|e| e.to_string())?;
        let mut sum = Sha256::new();
        std::io::copy(&mut file, &mut sum).map_err(|e| e.to_string())?;
        if !signature_ok(name, &sum.finalize().into(), &signature) {
            return Err("the download is not signed by BiswasHost — nothing was installed".into());
        }
        std::io::Seek::rewind(&mut file).map_err(|e| e.to_string())?;
        Ok((file, signature, work))
    }

    // ── the first setup ─────────────────────────────────────────────────────

    /// Everything the administrator has to do comes first, with one question. The window shows how far it is from the lines
    /// `@@step KEY run|ok|fail` in logs/setup.log.
    fn first_setup(&mut self, options: &[&str]) -> Done {
        let o = match Options::read(options) {
            Ok(o) => o,
            Err(why) => return self.run.refuse(why),
        };
        let log = self.ctx.home.join("logs/setup.log");
        let _ = std::fs::remove_file(&log);
        std::env::set_var(SETUP, "1");
        // apt removes the one when the other comes.
        let has = |k: &str| self.state.is_installed(k);
        let (db, kept) = match o.db {
            "mariadb" if has("mysql") => ("mysql", Some("MySQL")),
            "mysql" if has("mariadb") => ("mariadb", Some("MariaDB")),
            db => (db, None),
        };
        let php = if o.php == "auto" { self.best_php() } else { o.php.to_string() };
        let tld = self.state.setting("tld", "test");
        let more: Vec<String> = o.tools.iter().map(|t| format!("{t}.{tld}")).collect();

        // key, its tasks, whether the user's half comes later
        let mut parts: Vec<(&str, Vec<Task>, bool)> = vec![("web", vec![task(&["package", "install", "nginx"])], false)];
        if let Some((_, web, _)) = parts.first_mut() {
            if o.web == "apache" {
                web.push(task(&["package", "install", "httpd"]));
            }
            match self.name_tasks(&more) {
                Ok(names) => web.extend(names),
                Err(why) => return self.run.refuse(why),
            }
        }
        parts.push(("php", vec![task(&["package", "install", &php])], false));
        if db != "none" {
            parts.push(("db", vec![task(&["package", "install", db])], false));
        }
        let mut https = vec![task(&["package", "install", "mkcert"])];
        https.extend(self.trust_tasks());
        parts.push(("https", https, true));
        if !is_root() {
            parts.push(("nopassword", vec![task(&["ports", "on"])], false));
        }
        if o.tools.contains(&"mailpit") {
            parts.push(("mailpit", vec![task(&["package", "install", "mailpit"])], true));
        }
        // Another folder can't start with the computer: said at its step, all else is done.
        let boot = self.usual_folder() && (o.boot || starts_with_computer());
        if boot {
            parts.push(("boot", vec![task(&["boot", if o.boot { "on" } else { "off" }])], true));
        }

        let Ok(screen) = Screen::into_file(&log) else { return self.run.refuse(format!("{} can't be written", log.display())) };
        // The app waits for a log that is not the one from before, even if all goes the same way again.
        println!("@@setup {} {}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis()));
        if let Some(kept) = kept {
            println!("{kept} is already installed — keeping it");
        }
        let mut steps = Steps { screen, failed: Vec::new() };
        let owner: Vec<usize> = parts.iter().enumerate().flat_map(|(i, (_, tasks, _))| tasks.iter().map(move |_| i)).collect();
        let all: Vec<Task> = parts.iter().flat_map(|(_, tasks, _)| tasks.clone()).collect();
        let last = |n: usize| owner.get(n) != owner.get(n + 1);
        let first = |n: usize| n == 0 || owner.get(n - 1) != owner.get(n);
        let mut begun = false;
        // Only what was said to be done is done: the administrator's half can end in the middle.
        let mut left: Vec<usize> = parts.iter().map(|(_, tasks, _)| tasks.len()).collect();
        let mut told = vec![false; parts.len()];
        let asked = self.ask_with(&all, None, &mut |e| match e {
            // Before the first one begins, only a refusal has something to say.
            Event::Text(t) if begun => admin::show(t),
            Event::Text(t) => steps.screen.say(t),
            Event::Begins(n) => {
                begun = true;
                if let Some((key, ..)) = owner.get(n - 1).filter(|_| first(n - 1)).and_then(|i| parts.get(*i)) {
                    steps.begin(key);
                }
            }
            Event::Ended(n, good) => {
                let Some((i, (key, _, later))) = owner.get(n - 1).and_then(|i| Some((*i, parts.get(*i)?))) else { return };
                let (Some(left), Some(told)) = (left.get_mut(i), told.get_mut(i)) else { return };
                *left -= usize::from(good && *left > 0);
                if last(n - 1) && (*left > 0 || !later) {
                    *told = true;
                    steps.end(key, *left == 0);
                }
            }
        });
        if !begun {
            steps.screen.back();
            return asked.map_err(|_| Failed);
        }
        for (((key, ..), left), told) in parts.iter().zip(&left).zip(&told) {
            if *left > 0 && !told {
                steps.end(key, false);
            }
        }
        self.permit.ports = Some(if steps.failed.iter().any(|k| k == "nopassword") { asked } else { Ok(()) });
        self.look_again();
        self.reread();

        // From here on everything is the user's.
        let done = |steps: &Steps, key: &str| !steps.failed.iter().any(|k| k == key);
        if done(&steps, "web") {
            let on = o.web != "apache" || self.enable("httpd", true).is_ok();
            let good = self.old_now(&["config", "set", "default_web", o.web]) && on;
            self.not_saved(&mut steps, "web", good);
        }
        if done(&steps, "php") {
            let on = self.enable(&php, true).is_ok();
            let good = self.old_now(&["config", "set", "default_php", &php]) && on;
            self.not_saved(&mut steps, "php", good);
        }
        if db != "none" && done(&steps, "db") {
            let good = self.enable(db, true).is_ok(); // "start all" starts MySQL only when it was chosen
            self.not_saved(&mut steps, "db", good);
        }
        self.reread();
        if done(&steps, "https") {
            let good = self.browsers(true).is_ok();
            self.finish(&mut steps, "https", good);
        }
        steps.begin("start");
        let good = self.all_running(o.web, &php, db);
        self.finish(&mut steps, "start", good);
        for (key, words) in [("phpmyadmin", ["pma", "install"]), ("adminer", ["adminer", "install"])] {
            if o.tools.contains(&key) {
                steps.begin(key);
                let good = self.old_now(&words);
                self.finish(&mut steps, key, good);
            }
        }
        if o.tools.contains(&"mailpit") && done(&steps, "mailpit") {
            let good = self.old_now(&["mailpit", "setup"]);
            self.finish(&mut steps, "mailpit", good);
        }
        if boot && done(&steps, "boot") {
            let good = self.at_the_login(o.boot).is_ok() && self.old_now(&["config", "set", "autostart", if o.boot { "true" } else { "false" }]);
            self.finish(&mut steps, "boot", good);
        } else if o.boot && !boot {
            steps.begin("boot");
            self.run.report.no("only BHServe's usual folder (~/.bhserve) can start with the computer");
            self.finish(&mut steps, "boot", false);
        }
        steps.screen.back();
        if !steps.failed.is_empty() {
            return self.run.refuse("some steps failed — see Logs › setup.log");
        }
        self.run.report.ok("BHServe is ready — add your first site");
        Ok(())
    }
    /// The step was called done when its packages were there. It was not, when its settings could not be saved.
    fn not_saved(&mut self, steps: &mut Steps, key: &str, good: bool) {
        if !good {
            self.finish(steps, key, false);
        }
    }
    fn finish(&mut self, steps: &mut Steps, key: &str, good: bool) {
        self.show();
        steps.end(key, good);
    }
    fn old_now(&mut self, words: &[&str]) -> bool {
        self.show();
        self.old(words, true)
    }
    fn all_running(&mut self, web: &str, php: &str, db: &str) -> bool {
        let _ = self.all_or_one("start", "all");
        self.state.processes = crate::processes::Processes::now();
        let port = settings::port(&self.state.config, "http_port", 80);
        // Only "does it take a connection": the page for unknown names gives none on purpose.
        let why = if !(self.state.is_running_now("nginx") && until(Duration::from_secs(3), || answers(port))) {
            "the web server is not answering".to_string()
        } else if web == "apache" && !self.state.is_running_now("httpd") {
            "Apache is not running".into()
        } else if !self.state.php_running(php) {
            format!("{php} is not running")
        } else if db != "none" && !self.state.service_runs(db) {
            format!("{db} is not running")
        } else {
            return true;
        };
        self.run.report.no(why);
        false
    }
    /// The one that is there, else the best this system has a package of.
    fn best_php(&self) -> String {
        let chosen = settings::php_key(&self.state.setting("default_php", "8.5"));
        if self.state.is_installed(&chosen) {
            return chosen;
        }
        let packaged = |v: &str| output_of("apt-cache", &["policy", &format!("php{v}-fpm")]).lines().any(|l| l.trim_start().strip_prefix("Candidate: ").is_some_and(|c| c.starts_with(|d: char| d.is_ascii_digit())));
        let best = [php_label(&chosen), "8.5", "8.4", "8.3", "8.2"].into_iter().find(|v| packaged(v));
        format!("php@{}", best.unwrap_or("8.5"))
    }
}

/// What the first setup is told.
struct Options<'a> {
    web: &'a str,
    php: &'a str,
    db: &'a str,
    tools: Vec<&'a str>,
    boot: bool,
}
impl<'a> Options<'a> {
    fn read(words: &[&'a str]) -> Result<Options<'a>, String> {
        let mut o = Options { web: "nginx", php: "auto", db: "mariadb", tools: vec!["phpmyadmin"], boot: true };
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let mut value = || words.next().copied().unwrap_or_default();
            match *word {
                "--web" => o.web = value(),
                "--php" => o.php = value(),
                "--db" => o.db = value(),
                "--tools" => o.tools = value().split(',').filter(|t| !t.is_empty()).collect(),
                "--no-boot" => o.boot = false,
                _ => return Err(format!("unknown flag: {word}")),
            }
        }
        if !matches!(o.web, "nginx" | "apache") {
            return Err("--web must be nginx or apache".into());
        }
        if !matches!(o.db, "mariadb" | "mysql" | "none") {
            return Err("--db must be mariadb, mysql or none".into());
        }
        if o.php != "auto" && !o.php.strip_prefix("php@").is_some_and(tasks::is_php) {
            return Err("--php must be auto or php@X.Y".into());
        }
        if !o.tools.iter().all(|t| matches!(*t, "phpmyadmin" | "adminer" | "mailpit")) {
            return Err("invalid --tools".into());
        }
        Ok(o)
    }
}

/// While the setup runs, everything that is said goes into its log. The screen gets one line per step.
struct Screen {
    /// Where the output went before.
    real: Option<std::fs::File>,
    errors: Option<std::fs::File>,
}
impl Screen {
    fn into_file(log: &Path) -> std::io::Result<Screen> {
        use std::os::fd::{AsFd, AsRawFd};
        let file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
        file.set_len(0)?; // the one from before could not be deleted
        let real = std::io::stdout().as_fd().try_clone_to_owned()?;
        let errors = std::io::stderr().as_fd().try_clone_to_owned()?;
        for to in [1, 2] {
            // SAFETY: both numbers are open for the whole call; 1 and 2 are the ones every program has.
            if unsafe { libc::dup2(file.as_raw_fd(), to) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(Screen { real: Some(real.into()), errors: Some(errors.into()) })
    }
    fn say(&mut self, text: &[u8]) {
        if let Some(real) = &mut self.real {
            let _ = std::io::Write::write_all(real, text);
        }
    }
    fn back(&mut self) {
        use std::os::fd::AsRawFd;
        for (from, to) in [(self.real.take(), 1), (self.errors.take(), 2)] {
            if let Some(from) = from {
                // SAFETY: as above.
                unsafe { libc::dup2(from.as_raw_fd(), to) };
            }
        }
    }
}
struct Steps {
    screen: Screen,
    failed: Vec<String>,
}
impl Steps {
    fn begin(&mut self, key: &str) {
        println!("@@step {key} run");
    }
    fn end(&mut self, key: &str, good: bool) {
        println!("@@step {key} {}", if good { "ok" } else { "fail" });
        if !good {
            self.failed.push(key.into());
        }
        let line = if good { format!("  \x1b[32m✓\x1b[0m {key}\n") } else { format!("  \x1b[31m✗\x1b[0m {key}\n") };
        self.screen.say(line.as_bytes());
    }
}

const TRAY: &str = "[Desktop Entry]
Type=Application
Name=BHServe (tray)
Comment=Show the BHServe tray icon at login
Exec=bhserve-gui --background
Icon=com.biswashost.bhserve
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Development;
";

fn starts_with_computer() -> bool {
    succeeds("systemctl", &["is-enabled", "bhserve.service"])
}
fn user_home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_default().into()
}
/// The command the user gave: a number can come again, its beginning can't.
fn command_now() -> String {
    let by = std::env::var(BY).ok().and_then(|b| b.parse().ok()).unwrap_or_else(std::process::id);
    format!("{} {by} {}", user_id(), birth_text(by).trim())
}

/// Every name nginx answers for: of all blocks in the file.
fn server_names(text: &str) -> Vec<String> {
    let lines = text.lines().filter_map(|l| l.trim_start().strip_prefix("server_name")).filter(|l| l.starts_with(char::is_whitespace));
    let names = lines.flat_map(|l| l.split(';').next().unwrap_or_default().split_whitespace()).map(str::to_lowercase);
    names.filter(|n| tasks::is_domain(n)).collect()
}
/// The names in our part of /etc/hosts.
fn hosts_names(text: &str) -> Vec<String> {
    let ours = text.lines().skip_while(|l| *l != ports::HOSTS_BEGIN).skip(1).take_while(|l| *l != ports::HOSTS_END);
    let mut names: Vec<String> = ours.filter_map(|l| l.strip_prefix("127.0.0.1 ")).map(str::to_string).collect();
    names.sort();
    names
}

/// The certificate authority mkcert made for this user.
fn authority() -> Option<PathBuf> {
    Some(user_home().join(".local/share/mkcert/rootCA.pem")).filter(|f| f.is_file())
}
fn system_trusts(certificate: Option<Vec<u8>>) -> bool {
    let Some(certificate) = certificate else { return false };
    let folder = system_file(AUTHORITIES);
    names_in(&folder, "", ".crt").iter().any(|n| files::text(folder.join(format!("{n}.crt"))).and_then(|t| tasks::certificate_in(&t)).as_ref() == Some(&certificate))
}
fn private_folder(folder: &Path) -> bool {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder).is_ok()
}
/// Where the browsers of this user keep whom they trust.
fn browser_folders(home: &Path) -> Vec<PathBuf> {
    let used = |f: &PathBuf| f.join("cert9.db").is_file();
    let each = |folder: PathBuf| -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect();
        all.sort();
        all
    };
    // Chrome, Chromium, Edge, Brave
    let mut found: Vec<PathBuf> = [".pki/nssdb", ".local/share/pki/nssdb"].iter().map(|f| home.join(f)).filter(used).collect();
    if found.is_empty() {
        // Not opened yet: it takes this one when it is there.
        found.push(home.join(".pki/nssdb"));
    }
    let mut more = Vec::new();
    for app in each(home.join("snap")) {
        more.extend([".pki/nssdb", ".local/share/pki/nssdb"].map(|f| app.join("current").join(f)));
    }
    for app in each(home.join(".var/app")) {
        more.extend([".pki/nssdb", "data/pki/nssdb"].map(|f| app.join(f)));
    }
    for firefox in [".mozilla", ".config/mozilla", "snap/firefox/common/.mozilla", "snap/firefox/common/.config/mozilla", ".var/app/org.mozilla.firefox/.mozilla", ".var/app/org.mozilla.firefox/config/mozilla"] {
        more.extend(each(home.join(firefox).join("firefox")));
    }
    found.extend(more.into_iter().filter(used));
    found
}

fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}
/// Only a version is taken from the answer, never an address.
fn newest(feed: &str) -> Option<String> {
    let versions = feed.split("/releases/tag/linux-v").skip(1).filter_map(|t| t.split_once('"')).map(|(v, _)| v);
    versions.filter(|v| fetch::is_version(v) && v.split('.').count() == 3).max_by_key(|v| numbers(v)).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_a_site() {
        let text = "server {\n  server_name Shop.test www.shop.test;\n  # server_name old.test;\n}\nserver {\n\tserver_name _ *.x.test api.shop.test ; }\nserver_name_in_redirect off;\n";
        assert_eq!(server_names(text), ["shop.test", "www.shop.test", "api.shop.test"]);
    }

    #[test]
    fn names_in_the_system() {
        let text = format!("127.0.0.1 localhost\n127.0.0.1 mine\n{}\n127.0.0.1 b.test\n127.0.0.1 a.test\n{}\n127.0.0.1 other\n", ports::HOSTS_BEGIN, ports::HOSTS_END);
        assert_eq!(hosts_names(&text), ["a.test", "b.test"]);
        assert!(hosts_names("127.0.0.1 localhost\n").is_empty());
    }

    #[test]
    fn the_newest_release() {
        let link = |v: &str| format!("<link href=\"https://github.com/x/y/releases/tag/{v}\"/>");
        let feed = ["linux-v2.9.0", "linux-v2.10.1", "win-v3.0.0", "linux-v9", "v4.0.0", "linux-v2.10.0", "linux-v8.0.0-beta"].map(link).concat();
        assert_eq!(newest(&feed).as_deref(), Some("2.10.1"));
        assert_eq!(newest("nothing"), None);
        assert!(numbers("2.10.0") > numbers("2.9.9"));
    }

    #[test]
    fn what_the_setup_is_told() {
        let o = Options::read(&["--web", "apache", "--php", "php@8.4", "--db", "none", "--tools", "adminer,mailpit", "--no-boot"]).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!((o.web, o.php, o.db, o.boot), ("apache", "php@8.4", "none", false));
        assert_eq!(o.tools, ["adminer", "mailpit"]);
        for bad in [["--web", "iis"], ["--php", "8.4"], ["--php", "php@5.6"], ["--db", "oracle"], ["--tools", "x"], ["--what", "x"], ["--web", ""]] {
            assert!(Options::read(&bad).is_err(), "{bad:?}");
        }
        assert!(Options::read(&["--tools", ""]).is_ok_and(|o| o.tools.is_empty() && o.boot && o.php == "auto"));
    }

    #[test]
    fn where_browsers_look() {
        let home = std::env::temp_dir().join(format!("bhserve-nss-{}", std::process::id()));
        assert_eq!(browser_folders(&home), [home.join(".pki/nssdb")], "nothing there yet: the one Chrome will take");
        let used = [".local/share/pki/nssdb", "snap/chromium/current/.pki/nssdb", ".mozilla/firefox/a.default", ".var/app/org.mozilla.firefox/.mozilla/firefox/b"].map(|f| home.join(f));
        for f in &used {
            std::fs::create_dir_all(f).and_then(|()| std::fs::write(f.join("cert9.db"), "")).unwrap_or_else(|e| unreachable!("{e}"));
        }
        assert!(std::fs::create_dir_all(home.join(".mozilla/firefox/empty")).is_ok());
        assert_eq!(browser_folders(&home), used);
        assert!(std::fs::remove_dir_all(&home).is_ok());
    }

    #[test]
    fn only_here() {
        for words in [&["install", "redis"][..], &["bootstrap"], &["_step", "web"], &["_admin", "trust"], &["dns"], &["helper", "install"], &["self-update"]] {
            assert_eq!(known(words), !MAC, "{words:?}");
        }
        for words in [&["install"][..], &["_step", "x"], &["_admin"], &["dns", "x"], &["php", "mongodb"], &["update"]] {
            assert!(!known(words), "{words:?}");
        }
    }
}
