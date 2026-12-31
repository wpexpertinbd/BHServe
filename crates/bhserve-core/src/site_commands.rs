//! `site …`, `secure`, `unsecure`, `resecure`: what the user says, checked, and everything around the change of the files
//! (`site_change.rs`, `certs.rs`).

use crate::app_commands::App;
use crate::commands::Work;
use crate::follow::{authority, mac_trusts, Trust};
use crate::linux;
use crate::programs::{Done, Failed};
use crate::report::print;
use crate::settings::php_key;
use crate::site::database_name;
use crate::site_change::{not_yours, valid_name, valid_root};
use crate::unix::site_list;
use std::io::Write;
use std::path::Path;
use std::process::Command;

const MAC: bool = cfg!(target_os = "macos");

/// What `site add` is told.
struct New<'a> {
    name: &'a str,
    root: &'a str,
    php: &'a str,
    server: &'a str,
    kind: &'a str,
    https: &'a str,
}
impl<'a> New<'a> {
    fn read(words: &[&'a str]) -> Result<New<'a>, String> {
        let (name, mut rest) = words.split_first().ok_or("usage: bhserve site add <name> [--php 8.4] [--root path] [--server nginx|apache] [--type wordpress|php|laravel|others] [--https on|off]")?;
        let mut new = New { name, root: "", php: "", server: "", kind: "others", https: "" };
        while let Some((flag, more)) = rest.split_first() {
            let field = match *flag {
                "--php" => &mut new.php,
                "--root" => &mut new.root,
                "--server" => &mut new.server,
                "--type" => &mut new.kind,
                "--https" => &mut new.https,
                _ => return Err(format!("unknown flag: {flag}")),
            };
            let (value, more) = more.split_first().ok_or_else(|| format!("{flag} needs a value"))?;
            *field = value;
            rest = more;
        }
        if !matches!(new.https, "" | "on" | "off") {
            return Err("--https must be on or off".into());
        }
        valid_name(name)?;
        if !new.root.is_empty() {
            valid_root(new.root)?;
        }
        if !matches!(new.kind, "wordpress" | "php" | "laravel" | "others") {
            return Err("--type must be wordpress|php|laravel|others".into());
        }
        if new.server == "openlitespeed" {
            new.server = "ols";
        }
        Ok(new)
    }
}

/// What `site rm` is told.
#[derive(Default)]
struct Gone<'a> {
    name: &'a str,
    purge: bool,
    /// What the user saw before they said yes.
    path: Option<&'a str>,
    database: Option<&'a str>,
}
impl<'a> Gone<'a> {
    fn read(words: &[&'a str]) -> Result<Gone<'a>, String> {
        let mut gone = Gone::default();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            match *word {
                "--purge" => gone.purge = true,
                "--expect-path" => gone.path = Some(words.next().copied().unwrap_or_default()),
                "--expect-db" => gone.database = Some(words.next().copied().unwrap_or_default()),
                _ if word.starts_with("--") => return Err(format!("unknown flag: {word}")),
                _ => gone.name = word,
            }
        }
        if gone.name.is_empty() {
            return Err("usage: bhserve site rm <name> [--purge]".into());
        }
        valid_name(gone.name)?;
        if !gone.purge && (gone.path.is_some() || gone.database.is_some()) {
            return Err("--expect-path and --expect-db only go with --purge — nothing was deleted".into());
        }
        Ok(gone)
    }
}

impl Work<'_> {
    pub fn site(&mut self, words: &[&str]) -> Done {
        match words {
            [] | ["list" | "ls"] => { print(site_list(self.ctx).as_bytes()); Ok(()) }
            ["add", rest @ ..] => self.site_add(rest),
            ["rm" | "remove", rest @ ..] => self.site_remove(rest),
            ["plan", rest @ ..] => match rest.iter().rfind(|w| **w != "--json") {
                Some(name) => self.site_plan(name),
                None => self.run.refuse("usage: bhserve site plan <name> --json"),
            },
            ["php", name, version] => self.site_php(name, version),
            ["php", ..] => self.run.refuse("usage: bhserve site php <name> <8.4|php@8.4>"),
            ["root", name, folder] => self.site_root(name, folder),
            ["root", ..] => self.run.refuse("usage: bhserve site root <name> <path>"),
            ["server", name, server] => self.site_server(name, server),
            ["server", ..] => self.run.refuse(format!("usage: bhserve site server <name> <nginx|apache{}>", if MAC { "" } else { "|ols" })),
            [verb @ ("enable" | "disable"), name] => self.site_change(name, &["site", verb, name]),
            ["enable" | "disable", ..] => self.run.refuse("usage: bhserve site {enable|disable} <name>"),
            ["subdomain", rest @ ..] => self.subdomain(rest),
            _ => self.wrong_words("site"),
        }
    }

    // ── changing one ────────────────────────────────────────────────────────

    /// It is there, under a name that can be one.
    fn known_site(&mut self, name: &str) -> Done {
        if let Err(why) = valid_name(name) {
            return self.run.refuse(why);
        }
        if self.site_file(name).is_some() { Ok(()) } else { self.run.refuse(format!("no site '{name}'")) }
    }
    fn site_change(&mut self, name: &str, words: &[&str]) -> Done {
        self.known_site(name)?;
        self.with_ols(name, |w| w.files(words))
    }

    fn site_php(&mut self, name: &str, version: &str) -> Done {
        self.known_site(name)?;
        let key = php_key(version);
        if !crate::settings::is_php_key(&key) {
            return self.run.refuse(format!("unknown PHP version: {version}"));
        }
        if !self.state.is_installed(&key) {
            return self.run.refuse(format!("{key} not installed (bhserve install {key})"));
        }
        self.site_change(name, &["site", "php", name, &key])
    }
    fn site_root(&mut self, name: &str, folder: &str) -> Done {
        self.known_site(name)?;
        if !folder.starts_with('/') {
            return self.run.refuse("root must be an absolute path");
        }
        self.site_change(name, &["site", "root", name, folder])
    }

    fn subdomain(&mut self, words: &[&str]) -> Done {
        match words {
            ["list", name] => {
                self.known_site(name)?;
                match self.site_says(name).map(|s| s.aliases).unwrap_or_default() {
                    none if none.is_empty() => self.run.report.info(format!("no subdomains for {name}")),
                    all => self.print(&all.join("\n")),
                }
                Ok(())
            }
            [verb @ ("add" | "rm" | "remove"), name, host] => {
                let verb = if *verb == "add" { "add" } else { "rm" };
                self.site_change(name, &["site", "subdomain", verb, name, host])
            }
            ["add" | "rm" | "remove", _] => self.run.refuse(format!("usage: bhserve site subdomain {} <site> <label-or-host>", words.first().unwrap_or(&"add"))),
            _ => self.run.refuse("usage: bhserve site subdomain {list|add|rm} <site> [label-or-host]"),
        }
    }

    fn site_server(&mut self, name: &str, server: &str) -> Done {
        self.known_site(name)?;
        match server {
            "nginx" | "apache" => {
                if server == "apache" && !self.state.is_installed("httpd") {
                    return self.run.refuse("apache needs httpd — bhserve install httpd");
                }
                let was = self.is_ols(name);
                let done = self.files(&["site", "server", name, server]);
                // The change can be saved although something after it went wrong.
                if was && !self.is_ols(name) { self.tell_ols().and(done) } else { done }
            }
            "ols" | "openlitespeed" if !MAC => self.site_to_ols(name),
            _ => self.run.refuse(if MAC { "server must be nginx or apache" } else { "server must be nginx, apache or ols" }),
        }
    }

    // ── OpenLiteSpeed (Linux) ───────────────────────────────────────────────

    // nginx stays in front (names, HTTPS) and passes these sites on to it. Its own files belong to the administrator and
    // are made from the list of our sites.

    fn is_ols(&self, name: &str) -> bool {
        !MAC && self.site_says(name).is_some_and(|s| s.server == "ols")
    }
    pub fn tell_ols(&mut self) -> Done {
        self.ols_sites().inspect_err(|_| self.run.report.no("OpenLiteSpeed still has its old settings — try again: bhserve start ols"))
    }
    fn ols_there(&mut self) -> Done {
        if !self.state.is_installed("openlitespeed") {
            self.linux(&["install", "openlitespeed"]).or_else(|_| self.run.refuse("OpenLiteSpeed install failed"))?;
        }
        Ok(())
    }
    /// It has to know the site before nginx sends visitors there.
    fn site_to_ols(&mut self, name: &str) -> Done {
        self.ols_there()?;
        let before = self.site_says(name).map(|s| s.server).unwrap_or_default();
        self.meanwhile.later = true;
        let changed = self.files(&["site", "server", name, "ols"]);
        let told = if changed.is_ok() { self.tell_ols() } else { Ok(()) };
        let back = told.is_err() && before != "ols" && self.quiet(|w| w.files(&["site", "server", name, &before])).is_ok();
        self.meanwhile.later = false;
        if changed.is_err() {
            return self.run.refuse(format!("{name} stays as it is"));
        }
        if back {
            return self.run.refuse(format!("{name} stays on {before}"));
        }
        told?;
        self.web_reload()
    }
    /// What else changes such a site: its server has the list of names, folders and PHP versions too.
    fn with_ols(&mut self, name: &str, change: impl FnOnce(&mut Self) -> Done) -> Done {
        let was = self.is_ols(name);
        let before = self.state.site_texts().ok();
        let done = change(self);
        // What it saved counts here too when something after it went wrong. And when nothing was left to save,
        // OpenLiteSpeed may still have the old settings from a time when it could not be told.
        if (was || self.is_ols(name)) && (done.is_ok() || before != self.state.site_texts().ok()) {
            return self.tell_ols().and(done);
        }
        done
    }

    // ── a new one ───────────────────────────────────────────────────────────

    fn site_add(&mut self, words: &[&str]) -> Done {
        let new = match New::read(words) {
            Ok(new) => new,
            Err(why) => return self.run.refuse(why),
        };
        let name = new.name;
        let to_ols = !MAC && new.server == "ols";
        if to_ols {
            self.ols_there()?;
        }
        // One for OpenLiteSpeed begins on nginx (database, HTTPS, first page) and changes over.
        self.meanwhile.go_on = true;
        let added = self.site_added(&new, to_ols);
        self.meanwhile.go_on = false;
        added?;
        // It tells nginx once more.
        let done = if to_ols { self.site_to_ols(name) } else if self.meanwhile.web_failed { Err(Failed) } else { Ok(()) };
        if self.meanwhile.untrusted {
            let domain = self.domain(name);
            return self.run.refuse(format!("the site is there, but this computer does not trust its HTTPS certificate yet, so browsers will warn — approve the question and try again: bhserve secure {domain}"));
        }
        done
    }
    pub fn domain(&self, name: &str) -> String {
        format!("{name}.{}", self.state.setting("tld", "test"))
    }

    fn site_added(&mut self, new: &New, on_nginx: bool) -> Done {
        let name = new.name;
        let domain = self.domain(name);
        let root = if new.root.is_empty() { format!("{}/{name}", self.state.setting("sites_root", &format!("{}/BHServe/www", crate::half::user_home()))) } else { new.root.to_string() };
        let server = if on_nginx { "nginx".into() } else if new.server.is_empty() { self.state.setting("default_web", "nginx") } else { new.server.to_string() };
        let php = if new.php.is_empty() { self.state.default_php() } else { php_key(new.php) };
        // Laravel is served from <project>/public.
        let served = if new.kind == "laravel" { format!("{root}/public") } else { root.clone() };
        if !matches!(server.as_str(), "nginx" | "apache") {
            return self.run.refuse("--server must be nginx or apache");
        }
        if server == "apache" && !self.state.is_installed("httpd") {
            return self.run.refuse("apache backend needs httpd — bhserve install httpd");
        }
        if std::fs::create_dir_all(&served).is_err() {
            return self.run.refuse(not_yours(&served));
        }
        self.first_page(Path::new(&served));
        self.php_ready(&php);
        let https = if new.https == "off" { "off" } else { "on" };
        self.files(&["site", "add", name, &server, &php, https, &root, &served])?;
        if server == "apache" {
            let _ = self.quiet(|w| if w.state.is_running_now("httpd") { w.step(|w| w.run.apache_reload()) } else { w.apache_start() });
        }
        let r = &mut self.run.report;
        r.title(&format!("Site '{name}' added"));
        r.info(format!("domain : http://{domain}"));
        r.info(format!("root   : {root}"));
        if served != root {
            r.info(format!("vhost  : {served}"));
        }
        r.info(format!("php    : {php}   server: {server}   type: {}", new.kind));
        self.show();
        self.provide(name, new.kind, &root);
        if https == "on" {
            self.https_by_itself(&domain);
        }
        self.web_reload()
    }
    fn first_page(&mut self, folder: &Path) {
        if ["index.php", "index.html"].iter().any(|f| folder.join(f).exists()) {
            return;
        }
        let made = std::fs::OpenOptions::new().write(true).create_new(true).open(folder.join("index.php")).and_then(|mut f| f.write_all(FIRST_PAGE.as_bytes()));
        if made.is_err_and(|e| e.kind() != std::io::ErrorKind::AlreadyExists) {
            self.run.report.warn(format!("you may not write in {}: no start page was made", folder.display()));
        }
    }
    /// A database, and WordPress. The site is there either way.
    fn provide(&mut self, name: &str, kind: &str, root: &str) {
        if kind == "others" {
            return;
        }
        let database = database_name(name);
        if self.database_ready().is_err() {
            return self.run.report.warn(format!("no database server that BHServe can use — install or start MariaDB, then create the database '{database}' yourself"));
        }
        let made = self.database(&["site-new", name, &database]);
        if kind == "wordpress" {
            if made.is_err() {
                self.run.report.warn("WordPress is not installed: it needs a database");
            } else {
                let _ = self.get(&["wordpress", root, &database]);
            }
        }
        self.show();
    }

    // ── removing one ────────────────────────────────────────────────────────

    fn site_plan(&mut self, name: &str) -> Done {
        if let Err(why) = valid_name(name) {
            return self.run.refuse(why);
        }
        let plan = self.planned(&["site", "plan", name])?;
        let text = |part: &str| serde_json::Value::from(plan.planned(part));
        let there = |part: &str| !plan.planned(part).is_empty();
        self.print(&format!(
            "{{\"name\":\"{name}\",\"files\":{{\"path\":{},\"delete\":{},\"kind\":{},\"reason\":{}}},\"database\":{{\"name\":{},\"engine\":\"mysql\",\"delete\":{},\"user\":false,\"reason\":{}}}}}",
            text("path"), there("path"), text("kind"), text("path_why"), text("db"), there("db"), text("db_why")
        ));
        Ok(())
    }

    fn site_remove(&mut self, words: &[&str]) -> Done {
        let gone = match Gone::read(words) {
            Ok(gone) => gone,
            Err(why) => return self.run.refuse(why),
        };
        self.with_ols(gone.name, |w| w.site_removed(&gone))
    }
    fn site_removed(&mut self, gone: &Gone) -> Done {
        let name = gone.name;
        if gone.purge {
            self.site_purged(gone)?;
        }
        // An app also has settings and a running program.
        for kind in [App::Node, App::Python] {
            if self.ctx.home.join(kind.folder()).join(format!("{name}.json")).is_file() {
                return self.app_removed(kind, name);
            }
        }
        self.files(&["site", "forget", name])?;
        self.run.report.ok(format!("removed vhost for {name}"));
        if !gone.purge {
            self.run.report.info("(site files + database left in place)");
        }
        let done = self.web_reload();
        let _ = self.step(|w| w.run.apache_reload());
        done
    }
    /// First what can fail: the site stays until its database and files are really gone.
    fn site_purged(&mut self, gone: &Gone) -> Done {
        let plan = self.planned(&["site", "plan-purge", gone.name])?;
        let (path, database) = (plan.planned("path"), plan.planned("db"));
        if gone.path.is_some_and(|p| p != path) || gone.database.is_some_and(|d| d != database) {
            return self.run.refuse("nothing was deleted: this site changed since you confirmed. Open Remove again and check what will be deleted");
        }
        if database.is_empty() {
            self.run.report.info(format!("database: {}", plan.planned("db_why")));
        } else {
            self.database(&["site-drop", gone.name, &database])?;
        }
        if path.is_empty() {
            self.run.report.info(format!("files: {}", plan.planned("path_why")));
            return Ok(());
        }
        // The plan is made once more there: it may have changed while the database was deleted.
        self.files(&["site", "delete-folder", gone.name, &path, &plan.planned("path_id")]).inspect_err(|_| {
            if !database.is_empty() {
                self.run.report.info(format!("its database '{database}' is already deleted"));
            }
        })
    }

    // ── HTTPS ───────────────────────────────────────────────────────────────

    pub fn https(&mut self, verb: &str, domain: &str) -> Done {
        match verb {
            "unsecure" => {
                self.run.report.title(&format!("Removing HTTPS from {domain}"));
                self.files(&["cert", "remove", domain])?;
                self.run.report.ok(format!("unsecured: http://{domain}"));
                return Ok(());
            }
            "resecure" => self.run.report.title(&format!("Reinstalling HTTPS for {domain}")),
            _ => {}
        }
        self.secure(domain)
    }
    pub fn secure(&mut self, domain: &str) -> Done {
        if !self.state.is_installed("mkcert") {
            return self.run.refuse("mkcert not installed — run: bhserve install mkcert");
        }
        let mkcert = self.mkcert();
        if MAC {
            self.run.report.title(&format!("Provisioning trusted cert for {domain}"));
            self.show();
        }
        let trusted = if MAC { mac_trusts(&mkcert) } else if self.trust().is_ok() { Trust::Now } else { Trust::Refused };
        if MAC && trusted == Trust::Now {
            self.run.report.ok("HTTPS certificates trusted on this Mac");
        }
        if !MAC {
            // mkcert would ask for the administrator by itself, in its own way.
            if linux::authority().is_none() {
                return self.run.refuse("HTTPS needs the administrator's approval once — try again");
            }
            self.run.report.title(&format!("Provisioning trusted cert for {domain}"));
        } else if authority(&mkcert).is_none() {
            self.run.report.warn("local CA not installed yet — running 'mkcert -install' (will prompt for sudo/keychain)");
            self.show();
            if !Command::new(&mkcert).arg("-install").status().is_ok_and(|s| s.success()) {
                return self.run.refuse("mkcert -install failed");
            }
        }
        self.files(&["cert", "new", domain])?;
        if trusted == Trust::Refused {
            return self.run.refuse(if MAC {
                format!("https://{domain} works, but this Mac does not trust its certificate yet, so browsers will warn. Reinstall HTTPS for the site and approve the macOS password window.")
            } else {
                format!("https://{domain} works, but this computer does not trust its certificate yet, so browsers will warn — approve the question and try again: bhserve secure {domain}")
            });
        }
        self.run.report.ok(format!("secured: https://{domain}"));
        Ok(())
    }
    /// A new site has it from the start, where that needs no question. Not having it is no reason to have no site.
    fn https_by_itself(&mut self, domain: &str) {
        if !self.state.is_installed("mkcert") {
            return;
        }
        if !MAC && (self.quiet(Work::trust).is_err() || linux::authority().is_none()) {
            self.meanwhile.untrusted = true;
        }
        let there = authority(&self.mkcert()).is_some();
        if there && self.quiet(|w| w.files(&["cert", "site", domain])).is_ok() {
            self.run.report.ok("HTTPS enabled (mkcert)");
        } else {
            self.run.report.info(format!("https: bhserve secure {domain}"));
        }
        self.show();
    }
}

/// The same on all systems. `fetch.rs` knows it by its first line: WordPress may take its place.
pub const FIRST_PAGE: &str = r#"<?php // BHServe default page - replace this index.php with your own site. ?>
<!doctype html>
<html lang='en'>
<head>
<meta charset='utf-8'>
<meta name='viewport' content='width=device-width, initial-scale=1'>
<title>Welcome to Your New Site!</title>
<style>
  body { font-family:Arial, sans-serif; margin:0; padding:0; display:flex; justify-content:center; align-items:center; min-height:100vh; background-color:#f8f8f8; }
  .container { max-width:600px; width:90%; padding:32px 20px; background:#fff; border-radius:10px; box-shadow:0 4px 8px rgba(0,0,0,.1); text-align:center; }
  h1 { color:#20a53a; margin:0 0 6px; }
  h3 { color:#555; font-weight:normal; }
  ul { list-style-type:none; padding:0; }
  ul li { margin:10px 0; font-size:16px; color:#444; }
  code { background:#eef7ee; color:#20a53a; padding:1px 6px; border-radius:4px; }
</style>
</head>
<body>
  <div class='container'>
    <h1>🎉 Congratulations!<br>Your website is live now!</h1>
    <h3>This default page has been automatically generated.</h3>
    <ul>
      <li>Your site's <code>index.php</code> file is located in the root directory.</li>
      <li>Feel free to modify, delete, or replace this page to customize your site!</li>
    </ul>
  </div>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_a_new_site() {
        let new = New::read(&["shop", "--php", "8.4", "--type", "laravel", "--server", "openlitespeed", "--root", "/a b"]).ok();
        assert!(new.is_some_and(|n| (n.name, n.php, n.kind, n.server, n.root) == ("shop", "8.4", "laravel", "ols", "/a b")));
        for bad in [&[][..], &["Shop"], &["shop", "--php"], &["shop", "--x", "1"], &["shop", "--https", "no"], &["shop", "--root", "a/b"], &["shop", "--type", "x"]] {
            assert!(New::read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn words_of_a_removal() {
        let gone = Gone::read(&["--purge", "shop", "--expect-path", "", "--expect-db", "shop"]).ok();
        assert!(gone.is_some_and(|g| g.purge && (g.name, g.path, g.database) == ("shop", Some(""), Some("shop"))));
        for bad in [&[][..], &["--purge"], &["shop", "--expect-db", "x"], &["shop", "--force"], &["../x", "--purge"]] {
            assert!(Gone::read(bad).is_err(), "{bad:?}");
        }
    }
}
