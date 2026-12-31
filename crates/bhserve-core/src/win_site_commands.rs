//! `site …` on Windows, and the web tools that are served like sites: phpMyAdmin, Adminer, Mailpit.

use crate::change::Change;
use crate::fetch::rename;
use crate::files;
use crate::report::print;
use crate::site::database_name;
use crate::win_commands::{info, ok, title, unknown, warn, Done, Work};
use crate::win_get;
use crate::win_plan::same_folder;
use crate::win_processes::remove;
use crate::win_rules::Vhost;
use crate::win_run::{make_folder, one, Run};
use crate::win_sites::{change, delete_folder, Site};
use crate::win_words::{adminer_logins, values, Removal};
use crate::win_db;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Adminer's first page, the same on all systems.
const ADMINER_LOGIN: &str = include_str!("../../../engine/adminer-login.php");

impl Work<'_> {
    pub fn change(&mut self, words: &[&str]) -> Done {
        self.follow(change(self.ctx, words))
    }

    pub fn site(&mut self, words: &[&str]) -> Done {
        let at = |i: usize| words.get(i).copied().unwrap_or_default();
        match at(0) {
            "" | "list" | "ls" => self.status(),
            "add" => {
                let [php, root, server, kind, https] = values(words.get(2..).unwrap_or_default(), [("php", ""), ("root", ""), ("server", ""), ("type", "others"), ("https", "")]);
                match (at(1), https) {
                    (name, _) if name.trim().is_empty() => Err("usage: bhserve site add <name> [--php 8.4] [--root path] [--https on|off]".into()),
                    // Not said: a certificate that is there is used.
                    (name, "") => self.new_site(name, php, root, server, kind, "keep"),
                    (name, "on" | "off") => self.new_site(name, php, root, server, kind, https),
                    _ => Err("--https must be on or off".into()),
                }
            }
            "rm" | "remove" => {
                let Removal { all, folder, database } = Removal::read(words.get(2..).unwrap_or_default())?;
                // What the user was shown and agreed to; without it nothing is compared.
                let agreed = |a: Option<&str>| a.map(|a| format!("={a}")).unwrap_or_default();
                let (what, data) = if all { ("files", "database") } else { ("", "") };
                self.change(&["site", "remove", at(1), what, data, &agreed(folder), &agreed(database)])
            }
            "plan" => self.site_plan(at(1), words.contains(&"--json")),
            what @ ("php" | "root" | "server") => self.change(&["site", what, at(1), at(2)]),
            what @ ("enable" | "disable") => self.change(&["site", what, at(1)]),
            "subdomain" => match at(1) {
                "" | "list" | "ls" => {
                    let site = Run::new(self.ctx).site(at(2)).ok_or_else(|| format!("no such site: {}", at(2)))?;
                    print(site.v.aliases.iter().map(|a| format!("{a}\n")).collect::<String>().as_bytes());
                    Ok(())
                }
                "add" => self.change(&["site", "subdomain-add", at(2), at(3)]),
                "rm" | "remove" => self.change(&["site", "subdomain-remove", at(2), at(3)]),
                _ => unknown(),
            },
            _ => unknown(),
        }
    }

    /// `https`: on, off, or keep.
    fn new_site(&mut self, name: &str, php: &str, root: &str, server: &str, kind: &str, https: &str) -> Done {
        self.change(&["site", "add", name, php, root, server, kind, https])?;
        let r = Run::new(self.ctx);
        let site = r.site(name).ok_or_else(|| format!("no such site: {name}"))?;
        let project = r.record(name).map(|r| r.project).filter(|p| !p.is_empty()).unwrap_or(site.v.root);
        let provided = if matches!(kind, "php" | "laravel" | "wordpress") { self.provide(name, kind, &project) } else { Ok(()) };
        let domain = site.v.domain;
        if https == "on" {
            if let Err(why) = self.secure(&domain) {
                warn(format!("HTTPS is not on: {why} (the site works over http)"));
            }
        }
        title(format!("Site '{name}' added"));
        info(format!("url    : {}://{domain}", self.scheme(&domain)));
        info(format!("root   : {project}"));
        info(format!("php    : {}   server: {}   type: {kind}", site.v.php, site.v.kind));
        provided?;
        if site.v.kind == "apache" && !Run::new(self.ctx).apache_running() {
            return Err("the site is there, but Apache does not run, so it can't be opened yet".into());
        }
        Ok(())
    }
    pub fn scheme(&self, domain: &str) -> &'static str {
        if Run::new(self.ctx).certificate(domain)[0].is_file() { "https" } else { "http" }
    }

    /// A database for the site, from a server that is installed and started for it. And WordPress itself.
    fn provide(&mut self, name: &str, kind: &str, project: &str) -> Done {
        let r = Run::new(self.ctx);
        // One that is there already can have its database somewhere else.
        let without = || if kind == "wordpress" && !Path::new(project).join("wp-load.php").exists() { Err("WordPress is not installed: it needs a database".to_string()) } else { Ok(()) };
        if !["mariadb", "mysql"].iter().any(|e| r.is_installed(e)) {
            if let Err(why) = self.install("mariadb") {
                warn(why);
            }
        }
        if r.mysql_engine().is_none() {
            let engine = r.database_to_start(&r.chosen()).or_else(|| r.database_to_start(&["mariadb".into(), "mysql".into()])).unwrap_or("mariadb");
            let (mut said, started) = one(self.ctx, &[engine, "start"]);
            said.show();
            if let Err(why) = started {
                warn(format!("database server unavailable ({why}) — start one from the Services page, then create the DB"));
                return without();
            }
        }
        r.mysql_ready(Duration::from_secs(20));
        let database = database_name(name);
        if let Err(why) = self.follow(win_db::change(self.ctx, "", &["site-new", name, &database])) {
            warn(format!("could not create database '{database}': {why}"));
            return without();
        }
        if kind == "wordpress" && !Path::new(project).join("wp-load.php").exists() {
            title("Downloading WordPress (latest)");
            win_get::wordpress(&self.ctx.home, Path::new(project), &database).map_err(|why| format!("the site is there, but WordPress could not be downloaded: {why}"))?;
            ok("WordPress installed — open the site to finish setup (title + admin user)");
        }
        Ok(())
    }

    /// What `site rm --purge` would delete.
    fn site_plan(&mut self, name: &str, as_json: bool) -> Done {
        if name.is_empty() || name.starts_with("--") {
            return Err("usage: bhserve site plan <name> [--json]".into());
        }
        let (mut said, done) = change(self.ctx, &["site", "plan", name]);
        let of = |part: &str| said.planned(part);
        let (path, path_why, kind, database, database_why) = (of("path"), of("path_why"), of("kind"), of("database"), of("database_why"));
        said.show();
        done?;
        print(if as_json {
            let v = json!({
                "name": name,
                "files": { "path": path, "delete": !path.is_empty(), "kind": kind, "reason": path_why },
                // On Windows BHServe never makes a database user for a site.
                "database": { "name": database, "engine": "mysql", "delete": !database.is_empty(), "user": false, "reason": database_why },
            });
            format!("{v}\n")
        } else {
            let or = |what: String, stays: String| if what.is_empty() { stays } else { what };
            format!("  files    : {}\n  database : {}\n", or(path, format!("stay — {path_why}")), or(database, format!("stays — {database_why}")))
        }.as_bytes());
        Ok(())
    }

    // ── phpMyAdmin and Adminer ──────────────────────────────────────────────

    pub fn web_tool(&mut self, tool: &str, verb: &str) -> Done {
        if !matches!(verb, "" | "install" | "update" | "uninstall" | "rm") {
            return Err(format!("usage: bhserve {tool} [install|update|uninstall]"));
        }
        let folder = self.tool_folder(tool);
        self.require_ours(tool, &folder)?;
        if matches!(verb, "uninstall" | "rm") {
            return self.remove_web_tool(tool, &folder);
        }
        if tool == "adminer" { self.adminer(&folder, verb == "update")? } else { self.phpmyadmin(&folder, verb == "update")? };
        if self.has_mkcert() {
            if let Err(why) = self.secure(&self.domain(tool)) {
                warn(format!("https not enabled for {tool}: {why} (served over http)"));
            }
        }
        Ok(())
    }
    fn tool_folder(&self, tool: &str) -> PathBuf {
        Path::new(&Run::new(self.ctx).set.sites_root).join(tool)
    }
    /// A site of this name that the user made is his.
    fn require_ours(&self, tool: &str, folder: &Path) -> Done {
        let site = Run::new(self.ctx).site(tool);
        if site.is_some_and(|s| !same_folder(&s.v.root, &folder.to_string_lossy())) {
            return Err(format!("the site '{tool}' is your own — change it under Sites"));
        }
        Ok(())
    }

    /// `renew`: always a new copy. The one in use is replaced only when the download is good.
    fn phpmyadmin(&mut self, folder: &Path, renew: bool) -> Done {
        if renew || !folder.join("index.php").is_file() {
            title(if renew { "Downloading phpmyadmin (latest)" } else { "Downloading phpMyAdmin (latest, all-languages)" });
            win_get::phpmyadmin(self.ctx, folder)?;
            ok(if renew { "phpmyadmin is up to date".into() } else { format!("phpMyAdmin: {}", folder.display()) });
        }
        if Run::new(self.ctx).mysql_engine().is_none() {
            warn("database not running — start it so phpMyAdmin can log in: bhserve start mariadb");
        }
        self.new_site("phpmyadmin", "", &folder.to_string_lossy(), "", "others", "keep")
    }
    fn adminer(&mut self, folder: &Path, renew: bool) -> Done {
        let there = is_adminer(&folder.join("adminer.php")) || is_adminer(&folder.join("index.php"));
        if !there && folder.join("index.php").exists() {
            return Err(format!("{} holds your own files — nothing was changed", folder.display()));
        }
        if renew || !there {
            title(if renew { "Downloading adminer (latest)" } else { "Downloading Adminer" });
            make_folder(Some(folder))?;
            win_get::adminer(&self.ctx.home, &folder.join("adminer.php"))?;
            // Its version must match: it is made again below.
            remove(&folder.join("mongo.php"));
            ok(if renew { "adminer is up to date".into() } else { format!("adminer: {}", folder.display()) });
        }
        self.adminer_login(folder)?;
        self.new_site("adminer", "", &folder.to_string_lossy(), "nginx", "others", "keep")?;
        if Run::new(self.ctx).is_installed("mongodb") {
            self.mongo_setup();
        }
        Ok(())
    }
    /// Our Adminer is in its folder (before 2.0 its page was index.php).
    pub fn has_adminer(&self) -> bool {
        let folder = self.tool_folder("adminer");
        ["adminer.php", "index.php"].iter().any(|f| is_adminer(&folder.join(f)))
    }
    /// The page that logs in by itself, and which logins it offers. Files that are right are left alone.
    fn adminer_login(&self, folder: &Path) -> Done {
        let (index, adminer) = (folder.join("index.php"), folder.join("adminer.php"));
        if !adminer.is_file() {
            if !is_adminer(&index) {
                return Ok(());
            }
            rename(&index, &adminer)?;
        }
        let r = Run::new(self.ctx);
        let mongo = r.is_installed("mongodb") && folder.join("mongo.php").is_file();
        let logins = adminer_logins(&r.home("config/bhserve.json").to_string_lossy(), mongo);
        let mut both = Change::default();
        for (file, text) in [(folder.join("bhserve-login.php"), logins.as_str()), (index, ADMINER_LOGIN)] {
            both.write(&file, text).map_err(|e| format!("could not write {}: {e}", file.display()))?;
        }
        both.keep();
        Ok(())
    }
    /// Before everything starts: an older page, or another folder of BHServe, is put right.
    pub fn heal_adminer(&self) {
        let folder = self.tool_folder("adminer");
        if Run::new(self.ctx).site("adminer").is_none() || !self.has_adminer() {
            return;
        }
        if let Err(why) = self.require_ours("adminer", &folder).and_then(|()| self.adminer_login(&folder)) {
            warn(format!("adminer login: {why}"));
        }
    }
    /// The part that shows MongoDB, when it is not there.
    pub fn adminer_mongo(&self) {
        let folder = self.tool_folder("adminer");
        if folder.join("mongo.php").is_file() || !folder.join("adminer.php").is_file() {
            return;
        }
        if let Err(why) = win_get::adminer_mongo(&self.ctx.home, &folder) {
            warn(format!("Adminer's MongoDB part: {why} — the other databases work"));
        }
    }

    /// The site, and the files we downloaded. A folder that can be a project of the user's stays, databases always.
    fn remove_web_tool(&mut self, tool: &str, folder: &Path) -> Done {
        let r = Run::new(self.ctx);
        if r.site(tool).is_some() {
            self.change(&["site", "remove", tool, "", ""])?;
        }
        if tool == "phpmyadmin" {
            let site = Site { name: tool.into(), v: Vhost { root: folder.to_string_lossy().into_owned(), ..Vhost::default() }, on: true };
            if folder.join("config.sample.inc.php").is_file() && !r.plan(&site)?.path.is_empty() {
                delete_folder(folder).map_err(|e| format!("could not delete all of {}: {e}", folder.display()))?;
            }
        } else if self.has_adminer() {
            let all = ["index.php", "adminer.php", "bhserve-login.php", "mongo.php"].map(|f| folder.join(f));
            all.iter().for_each(|f| remove(f));
            let left: Vec<String> = all.iter().filter(|f| f.exists()).map(|f| f.display().to_string()).collect();
            if !left.is_empty() {
                return Err(format!("the site is gone, but a program still uses these files, delete them later: {}", left.join(", ")));
            }
            // Only when nothing else is in it.
            let _ = std::fs::remove_dir(folder);
        }
        if folder.is_dir() {
            warn(format!("left your other files in {}", folder.display()));
        }
        ok(format!("{tool} uninstalled (your databases are untouched)"));
        Ok(())
    }

    // ── Mailpit ─────────────────────────────────────────────────────────────

    pub fn mailpit(&mut self) -> Done {
        if !Run::new(self.ctx).is_installed("mailpit") {
            title("Installing Mailpit");
            win_get::install(self.ctx, "mailpit", "", &mut || Ok(()))?;
            ok("mailpit installed");
        }
        let (mut said, started) = one(self.ctx, &["mailpit", "start"]);
        said.show();
        started?;
        ok("mailpit running — SMTP :1025, UI :8025");
        self.change(&["site", "proxy", "mailpit", "8025"])?;
        title("Mailpit ready");
        info(format!("url    : http://{}   (or http://127.0.0.1:8025)", self.domain("mailpit")));
        info("SMTP   : 127.0.0.1:1025  — point php sendmail/SMTP here");
        Ok(())
    }
}

/// The downloaded page says so in its first lines.
fn is_adminer(file: &Path) -> bool {
    files::bytes(file).is_ok_and(|b| String::from_utf8_lossy(b.get(..2000).unwrap_or(&b)).contains("adminer.org"))
}
