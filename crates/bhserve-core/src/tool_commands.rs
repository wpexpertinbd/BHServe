//! phpMyAdmin, Adminer, Mailpit and the tunnels to the internet; and the settings and the first files of BHServe itself.

use crate::commands::Work;
use crate::files;
use crate::processes::all_output;
use crate::programs::Done;
use crate::report::print;
use crate::settings;
use crate::site_change::valid_name;
use crate::unix::{php_label, system_file};
use crate::web_files::{index_is_ours, is_adminer, remove_adminer, remove_phpmyadmin};
use std::path::Path;
use std::process::{Command, Stdio};

const MAC: bool = cfg!(target_os = "macos");

impl Work<'_> {
    // ── BHServe itself ──────────────────────────────────────────────────────

    pub fn init(&mut self) -> Done {
        let home = self.run.home_text;
        self.run.report.title(&format!("Initializing BHServe at {home}"));
        self.files(&["init"])?;
        self.run.report.ok(format!("directories ready under {home}"));
        Ok(())
    }
    pub fn settings(&mut self, words: &[&str]) -> Done {
        match words {
            [] | ["show"] => match std::fs::read(settings::file(&self.ctx.home)) {
                Ok(text) => { print(&text); Ok(()) }
                Err(e) => self.run.refuse(format!("{} can't be read: {e}", settings::file(&self.ctx.home).display())),
            },
            ["set", key, value] => self.files(&["config", "set", key, value]),
            ["set", ..] => self.run.refuse("usage: bhserve config set <key> <value>"),
            _ => self.wrong_words("config"),
        }
    }

    // ── phpMyAdmin and Adminer ──────────────────────────────────────────────

    pub fn web_tool(&mut self, name: &str, words: &[&str]) -> Done {
        let adminer = name == "adminer";
        let how = match words {
            [] | ["install"] => "install",
            ["update"] => "update",
            ["uninstall" | "rm"] => return self.web_tool_gone(name),
            _ => return self.wrong_words(if adminer { "adminer" } else { "pma" }),
        };
        self.is_ours(name)?;
        if adminer { self.adminer_files(how)? } else { self.phpmyadmin_files(how)? }
        let php = self.php_with_mysqli();
        self.quiet(|w| w.php_ready(&php));
        if adminer && self.state.is_installed("mongodb") {
            let _ = self.php_mongodb(&php);
        }
        let folder = self.ctx.home.join("apps").join(name).to_string_lossy().into_owned();
        self.files(&["site", "put", name, "nginx", &php, &folder])?;
        let domain = self.domain(name);
        self.tool_https(&domain);
        let r = &mut self.run.report;
        r.title(if adminer { "Adminer ready" } else { "phpMyAdmin ready" });
        r.info(format!("URL  : https://{domain}"));
        if adminer {
            r.info("login: automatic (MariaDB/MySQL, PostgreSQL and MongoDB)");
        } else {
            r.info("login: automatic (root)");
            r.info("uploads allowed up to 2GB");
        }
        self.web_reload()
    }
    /// A site of the user that merely has the tool's name is not ours to change or delete.
    fn is_ours(&mut self, name: &str) -> Done {
        let Some(site) = self.site_says(name) else { return Ok(()) };
        if Path::new(&site.root) == self.ctx.home.join("apps").join(name) || (name == "mailpit" && site.server == "proxy") {
            return Ok(());
        }
        self.run.refuse(format!("the site '{name}' is your own ({}) — rename or remove it under Sites first", site.root))
    }
    fn phpmyadmin_files(&mut self, how: &str) -> Done {
        self.get(&["phpmyadmin", how])?;
        let (socket, template) = (self.socket(), self.brought("adminer-login.php"));
        self.files(&["tool", "phpmyadmin", &socket, &template])
    }
    pub fn adminer_files(&mut self, how: &str) -> Done {
        let folder = self.ctx.home.join("apps/adminer");
        // Before 2.0.1 index.php was Adminer itself: first it gets its new name.
        if is_adminer(&folder.join("index.php")) && !folder.join("adminer.php").is_file() {
            let _ = self.adminer_login();
        }
        self.get(&["adminer", how, self.with_mongo()])?;
        if !index_is_ours(&folder.join("index.php")) {
            self.run.report.warn(format!("{} is your own page, so it stays — Adminer is adminer.php beside it, without the automatic login", folder.join("index.php").display()));
        }
        self.adminer_login().or_else(|_| self.run.refuse(format!("couldn't write Adminer's login files in {}", folder.display())))
    }
    fn with_mongo(&self) -> &'static str {
        if self.state.is_installed("mongodb") { "mongo" } else { "no" }
    }
    pub fn adminer_login(&mut self) -> Done {
        let (socket, template, postgres) = (self.socket(), self.brought("adminer-login.php"), self.postgres_login());
        self.files(&["tool", "adminer", &socket, &template, &postgres, self.with_mongo()])
    }
    /// The default version, which has what phpMyAdmin, Adminer and WordPress need to open a database.
    fn php_with_mysqli(&mut self) -> String {
        let key = self.state.default_php();
        if MAC || !self.state.is_installed(&key) {
            return key;
        }
        let mut c = Command::new(self.state.php_server(&key));
        c.arg("-m").stderr(Stdio::null());
        if all_output(c).0.lines().any(|l| l.trim().eq_ignore_ascii_case("mysqli")) {
            return key;
        }
        let added = self.asked(&[vec!["package".into(), "install".into(), format!("php-mysql@{}", php_label(&key))]]);
        if added.is_err() || (self.state.php_running(&key) && self.all_or_one("restart", &key).is_err()) {
            self.run.report.warn(format!("{key} can't open MySQL databases yet: phpMyAdmin, Adminer and WordPress need its extension mysqli"));
        }
        key
    }
    /// A refusal ends only this, not the setup of the tool.
    fn tool_https(&mut self, domain: &str) {
        if !self.state.is_installed("mkcert") {
            self.run.report.info(format!("install mkcert for HTTPS on {domain} (bhserve install mkcert)"));
        } else if self.quiet(|w| w.secure(domain)).is_ok() {
            self.run.report.ok(format!("secured: https://{domain}"));
        } else {
            self.run.report.warn(format!("could not auto-secure {domain} (run: bhserve secure {domain})"));
        }
    }

    /// The site and our own copy. Databases are never touched.
    fn web_tool_gone(&mut self, name: &str) -> Done {
        let title = if name == "adminer" { "Adminer" } else { "phpMyAdmin" };
        self.is_ours(name)?;
        if self.site_file(name).is_some() && self.quiet(|w| w.site(&["rm", name])).is_err() {
            return self.run.refuse(format!("couldn't remove {title}'s site"));
        }
        let folder = self.ctx.home.join("apps").join(name);
        // Not while an update brings the user's files into it.
        let _one = files::lock(&self.ctx.home, &format!("get-{name}.lock"));
        match if name == "adminer" { remove_adminer(&folder) } else { remove_phpmyadmin(&folder) } {
            Ok(false) => {}
            Ok(true) => self.run.report.warn(format!("left your other files in {}", folder.display())),
            Err(why) => return self.run.refuse(why),
        }
        self.run.report.ok(format!("{title} uninstalled (your databases are untouched)"));
        Ok(())
    }

    // ── Mailpit ─────────────────────────────────────────────────────────────

    pub fn mailpit(&mut self) -> Done {
        if !self.state.is_installed("mailpit") {
            return self.run.refuse("mailpit not installed — bhserve install mailpit");
        }
        self.is_ours("mailpit")?;
        // Linux: its program alone is not enough, systemd has to know it.
        if !MAC && !system_file("/etc/systemd/system/mailpit.service").is_file() {
            self.asked(&[vec!["package".into(), "install".into(), "mailpit".into()]])?;
        }
        let started = self.quiet(|w| w.service_start("mailpit"));
        self.quiet(|w| w.enable("mailpit", true))?;
        self.files(&["site", "proxy", "mailpit", "8025"])?;
        let domain = self.domain("mailpit");
        self.tool_https(&domain);
        // PHP's mail() goes there from now on.
        for key in self.state.php_pools() {
            let _ = self.quiet(|w| w.php_write(&key));
        }
        if started.is_err() {
            let _ = self.web_reload();
            return self.run.refuse("Mailpit is set up, but did not start — try: bhserve start mailpit");
        }
        self.run.report.title("Mailpit ready");
        self.run.report.info(format!("URL : https://{domain}   (SMTP 127.0.0.1:1025 · UI 127.0.0.1:8025)"));
        self.run.report.info("PHP mail() now delivers to Mailpit (restart pools already done)");
        self.web_reload()
    }

    // ── tunnels ─────────────────────────────────────────────────────────────

    /// The first one gets its program by itself.
    pub fn tunnel_start(&mut self, name: &str) -> Done {
        if let Err(why) = valid_name(name) {
            return self.run.refuse(why);
        }
        if !Path::new(&self.run.computer.cloudflared).is_file() && (self.cloudflared().is_err() || !Path::new(&self.run.computer.cloudflared).is_file()) {
            return self.run.refuse("cloudflared install failed");
        }
        self.step(|w| w.run.tunnel_start(name))
    }
    pub fn tunnel_stop(&mut self, name: &str) -> Done {
        if let Err(why) = valid_name(name) {
            return self.run.refuse(why);
        }
        self.step(|w| w.run.tunnel_stop(name))
    }
}
