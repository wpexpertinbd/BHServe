//! Sites and settings on Windows: one change of their files, `site php shop 8.4`.
//!
//! It is checked by nginx and Apache before it stays; then the running servers load it. `next` lines are what has to follow
//! (win_follow.rs): PHP's start, and the names in Windows' hosts file, which needs the administrator.

use crate::change::Change;
use crate::fetch::Work;
use crate::report::Report;
use crate::site::{database_name, not_too_long, valid_host};
use crate::win_plan::{Known, Plan, Record};
use crate::win_processes::{ask, quiet};
use crate::win_rules::{api_paths, is_php_key, node_site, paths_in, php_key, php_port, python_site, right_types, sites, Settings, Vhost};
use crate::win_run::{app_port, make_folder, windows_folder, Run};
use crate::win_text::{crlf, App, Front};
use crate::windows::{known_folders, read, settings};
use crate::{files, Ctx};
use serde_json::{json, Map, Value};
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone)]
pub struct Site {
    pub name: String,
    pub v: Vhost,
    pub on: bool,
}
type Done = Result<(), String>;

impl Site {
    fn hosts(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for h in std::iter::once(&self.v.domain).chain(&self.v.aliases) {
            if !h.is_empty() && !v.contains(h) {
                v.push(h.clone());
            }
        }
        v
    }
    fn has(&self, host: &str) -> bool {
        self.hosts().iter().any(|h| h.eq_ignore_ascii_case(host))
    }
    fn is_php(&self) -> bool {
        matches!(self.v.kind.as_str(), "nginx" | "apache")
    }
    /// The same site under another domain ending, its subdomains too: shop.test + api.shop.test → shop.devbox +
    /// api.shop.devbox.
    fn moved(&self, tld: &str) -> Site {
        let mut new = self.clone();
        new.v.domain = format!("{}.{tld}", self.name);
        if new.v.domain != self.v.domain {
            let old = self.v.domain.strip_prefix(&self.name).filter(|o| o.starts_with('.')).unwrap_or_default();
            for a in &mut new.v.aliases {
                if let Some(start) = a.strip_suffix(old).filter(|_| !old.is_empty()) {
                    *a = format!("{start}.{tld}");
                }
            }
        }
        new
    }
}

pub fn valid_name(name: &str) -> Result<(), String> {
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let good = name.bytes().next().is_some_and(ok) && name.bytes().last().is_some_and(ok) && name.bytes().all(|b| ok(b) || b == b'-' || b == b'.');
    if good { Ok(()) } else { Err(format!("invalid site name '{name}' (lowercase letters, digits, hyphens, dots)")) }
}
/// It goes into the servers' files, where these characters end the value or mean something.
fn valid_root(root: &str) -> Result<PathBuf, String> {
    if root.trim().is_empty() || root.contains(|c: char| ";\"{}$".contains(c) || c.is_control()) {
        return Err(format!("invalid document root '{root}' (must not contain ; \" {{ }} $ or a newline)"));
    }
    std::path::absolute(root).map_err(|e| format!("invalid document root '{root}': {e}"))
}
fn say(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// One change, alone, and what it has to say.
pub fn change(ctx: &Ctx, words: &[&str]) -> (Report, Done) {
    let mut r = Run::new(ctx);
    // One at a time: two of them would each write files made from what the other is just changing. Always in this order.
    let one = files::lock(&ctx.home, "files.lock").map_err(|e| format!("another change of BHServe can't be waited for: {e}"));
    let done = one.and_then(|one| r.lock().map(|()| one)).and_then(|_one| {
        // The settings can have changed while we waited.
        r.set = settings(&ctx.home);
        r.change_sites(words)
    });
    (r.report, done)
}

impl Run {
    fn change_sites(&mut self, words: &[&str]) -> Done {
        match words {
            ["config", _, key, value] => return self.config_set(key, value),
            // By their domain: one that is no site's can have a certificate too.
            ["site", "secure", domain] => return self.secure(domain),
            ["site", "unsecure", domain] => return self.unsecure(domain),
            // An app of before can end in "-".
            ["site", _, name, ..] if name.ends_with('-') && self.is_app(name).is_some() => valid_name(name.trim_end_matches('-'))?,
            ["site", what, name, ..] => {
                valid_name(name)?;
                if matches!(*what, "add" | "app" | "proxy") {
                    not_too_long(name)?;
                }
            }
            _ => {}
        }
        match words {
            ["site", "add", name, php, root, server, kind, https] => self.add(name, php, root, server, kind, https),
            ["site", "app", name, kind, app] => self.app(name, kind, app),
            ["site", "proxy", name, port] => self.proxy(name, port),
            ["site", "php", name, php] => self.php(name, php),
            ["site", "root", name, root] => self.root(name, root),
            ["site", "server", name, server] => self.server(name, server),
            ["site", "enable", name] => self.switch(name, true),
            ["site", "disable", name] => self.switch(name, false),
            ["site", "subdomain-add", name, host] => self.subdomain(name, host, true),
            ["site", "subdomain-remove", name, host] => self.subdomain(name, host, false),
            ["site", "plan", name] => {
                let site = self.one(name)?;
                let p = self.plan(&site)?;
                self.report.plan("path", &p.path);
                self.report.plan("path_why", &p.path_why);
                self.report.plan("kind", if p.project { "project" } else { "root" });
                self.report.plan("database", &p.database);
                self.report.plan("database_why", &p.database_why);
                Ok(())
            }
            ["site", "remove", name, folder, database, agreed @ ..] => self.remove(name, !folder.is_empty(), !database.is_empty(), agreed),
            _ => Err("unknown command".into()),
        }
    }

    // ── reading ─────────────────────────────────────────────────────────────

    fn site_file(&self, name: &str, on: bool) -> PathBuf {
        self.home("nginx/sites").join(format!("{name}.conf{}", if on { "" } else { ".disabled" }))
    }
    fn apache_file(&self, name: &str) -> PathBuf {
        self.home("apache/sites").join(format!("{name}.conf"))
    }
    pub fn site(&self, name: &str) -> Option<Site> {
        let on = self.site_file(name, true).is_file();
        let text = read(self.site_file(name, on))?;
        let apache = read(self.apache_file(name)).unwrap_or_default();
        Some(Site { name: name.into(), v: Vhost::parse(&text, &apache), on })
    }
    fn one(&self, name: &str) -> Result<Site, String> {
        self.site(name).ok_or_else(|| format!("no such site: {name}"))
    }
    /// A PHP/HTML site: only these have a folder, a PHP version and a choice of web server.
    fn php_site(&mut self, name: &str) -> Result<Site, String> {
        let site = self.one(name)?;
        if site.is_php() { Ok(self.with_root(site)) } else { Err(format!("'{name}' is not a PHP site")) }
    }
    /// All of them, the switched-off ones too. A file that can't be read is an error: its names and folder are unknown.
    fn all_sites(&self) -> Result<Vec<Site>, String> {
        sites(&self.home("nginx/sites")).into_iter().map(|(name, file, _)| self.site(&name).ok_or_else(|| format!("{} can't be read", file.display()))).collect()
    }
    /// An old version could write a site without its folder. Served from sites-root\name again if that exists. (Only for
    /// serving: nothing is ever deleted by such a guess.)
    fn with_root(&mut self, mut site: Site) -> Site {
        let guess = Path::new(&self.set.sites_root).join(&site.name);
        if site.is_php() && site.v.root.is_empty() && guess.is_dir() {
            self.report.warn(format!("{}: document root was missing — restored to {}", site.name, guess.display()));
            site.v.root = say(&guess);
        }
        site
    }
    pub fn certificate(&self, domain: &str) -> [PathBuf; 2] {
        [format!("{domain}.pem"), format!("{domain}-key.pem")].map(|f| self.home("certs").join(f))
    }
    fn has_certificate(&self, domain: &str) -> bool {
        self.certificate(domain).iter().all(|f| f.is_file())
    }
    /// Is a name already the address of another site?
    fn require_free(&self, host: &str, site: &str) -> Done {
        match self.all_sites()?.iter().find(|s| s.name != site && s.has(host)) {
            Some(other) => Err(format!("{host} is already used by the site {}", other.name)),
            None => Ok(()),
        }
    }
    fn is_app(&self, name: &str) -> Option<&'static str> {
        [("node-sites", "Node"), ("py-sites", "Python")].into_iter().find(|(dir, _)| self.app_settings(dir, name).is_some()).map(|(_, kind)| kind)
    }

    // ── writing ─────────────────────────────────────────────────────────────

    fn front<'a>(&self, site: &'a Site, secure: bool) -> Front<'a> {
        Front { name: &site.name, domain: &site.v.domain, aliases: &site.v.aliases, secure }
    }
    pub fn apache_text(&self, site: &Site) -> String {
        let folder = self.php_exe(&self.set.php_version(&site.v.php)).and_then(|e| Some(say(e.parent()?))).unwrap_or_default();
        self.place().apache_site(&self.front(site, false), &site.v.root, &site.v.php, &folder)
    }
    /// The files of a site: path → content, None = this file has to go. The same kind of site with everything it had, so
    /// that no change can turn a Node or Apache site into something else.
    fn render(&self, site: &Site, secure: bool) -> Result<Vec<(PathBuf, Option<String>)>, String> {
        let (place, front, v) = (self.place(), self.front(site, secure), &site.v);
        let mut apache = None;
        let nginx = if v.kind.is_empty() {
            return Ok(Vec::new()); // not ours: leave it as it is
        } else if let Some(app) = self.app_settings("node-sites", &site.name) {
            let part = |k: &str| app.get(k).filter(|p| p.is_object()).map(app_port);
            let paths = api_paths(app.get("ApiPath").and_then(Value::as_str).unwrap_or("api"));
            place.node(&front, &App { port: part("Frontend").unwrap_or(0), backend: part("Backend").map(|p| (p, paths.as_str())) })
        } else if let Some(app) = self.app_settings("py-sites", &site.name) {
            place.python(&front, &App { port: app_port(&app), backend: None })
        } else if matches!(v.kind.as_str(), "node" | "python") {
            return Err(format!("the settings of the app '{}' can't be read — add it again", site.name));
        } else if v.kind == "proxy" {
            place.proxy(&front, v.port)
        } else {
            // Never an empty root: nginx refuses all of its files over one bad site.
            if v.root.trim().is_empty() {
                return Err(format!("site '{}' has no document root — fix it with:  bhserve site root {} <folder>", site.name, site.name));
            }
            if v.kind == "apache" {
                apache = Some(self.apache_text(site));
                place.apache_front(&front, &v.root, &v.php)
            } else {
                place.php_site(&front, &v.root, &v.php, php_port(&self.set.php_version(&v.php)))
            }
        };
        Ok(vec![(self.site_file(&site.name, site.on), Some(nginx)), (self.site_file(&site.name, !site.on), None), (self.apache_file(&site.name), apache)])
    }
    fn put(&self, files: &[(PathBuf, Option<String>)]) -> Result<Change, String> {
        let mut c = Change::default();
        for (path, text) in files {
            let done = match text {
                Some(text) => c.write(path, &crlf(text)).map_err(|e| format!("could not write {}: {e}", path.display())),
                None => c.remove(path).map_err(|e| format!("could not delete {}: {e}", path.display())),
            };
            if let Err(why) = done {
                return Err(why + &not_put_back(&c.undo()));
            }
        }
        Ok(c)
    }
    /// What nginx and Apache each say about their files as they are now.
    fn servers_say(&self, apache: bool) -> [Done; 2] {
        let nginx = self.nginx_files().and_then(|()| self.nginx_test()).map_err(|e| format!("nginx refuses it:\n{e}"));
        [nginx, if apache { self.apache_test().map_err(|e| format!("apache refuses it:\n{e}")) } else { Ok(()) }]
    }
    /// Write files as one change that nginx and Apache accept, or none of it. `before`: the settings the sites had until
    /// now, when those change too. The result is undone when it is dropped without `keep`.
    fn checked(&mut self, files: &[(PathBuf, Option<String>)], before: Option<Settings>) -> Result<Change, String> {
        let apache = files.iter().any(|(p, t)| t.is_some() && p.parent() == Some(&self.home("apache/sites")));
        self.checked_by(|r| r.put(files), apache, before)
    }
    fn checked_by(&mut self, write: impl Fn(&Self) -> Result<Change, String>, apache: bool, before: Option<Settings>) -> Result<Change, String> {
        let mut change = write(self)?;
        let after = self.servers_say(apache);
        let why = after.iter().filter_map(|a| a.as_ref().err()).cloned().collect::<Vec<_>>().join("\n");
        if why.is_empty() {
            return Ok(change);
        }
        // Was it broken before? Then this change is not the reason, and it may be the one that repairs it.
        let left = change.undo();
        if !left.is_empty() {
            return Err(why + &not_put_back(&left));
        }
        let new = before.map(|b| std::mem::replace(&mut self.set, b));
        // Each for itself: a broken nginx file is no reason to take a wrong one for Apache.
        if self.servers_say(apache).iter().zip(&after).any(|(was, now)| was.is_ok() && now.is_err()) {
            return Err(format!("nothing was changed, {why}"));
        }
        if let Some(new) = new {
            self.set = new;
        }
        for line in why.lines().filter(|l| !l.trim().is_empty()) {
            self.report.warn(line);
        }
        self.nginx_files()?;
        write(self)
    }
    fn write_site(&mut self, site: &Site) -> Result<Change, String> {
        let files = self.render(site, self.has_certificate(&site.v.domain))?;
        self.checked(&files, None)
    }

    /// Let the running servers use the new files. A changed certificate needs a full restart of nginx: after a reload its
    /// old workers keep showing the previous one on open connections.
    fn load(&mut self, restart: bool) -> Done {
        if !self.nginx_running() {
            return Ok(());
        }
        if restart { self.nginx_restart() } else { self.nginx_reload() }.map(|_| ())
    }
    fn load_apache(&mut self) -> Done {
        self.apache_reload().map(|_| ())
    }
    /// It leaves a running Apache alone, so a further site has to be loaded: its requests got the first site's pages until then.
    fn start_apache(&mut self) -> Result<String, String> {
        if self.apache_running() { self.apache_reload() } else { self.apache_start() }
    }
    /// nginx is needed to see the new site: start it when it is off.
    fn load_or_start(&mut self) -> Done {
        if self.nginx_running() {
            return self.load(false);
        }
        match self.nginx_start() {
            Ok(text) => self.report.ok(text),
            Err(why) => self.warn_lines(&why),
        }
        Ok(())
    }
    fn warn_lines(&mut self, why: &str) {
        why.lines().filter(|l| !l.trim().is_empty()).for_each(|l| self.report.warn(l));
    }
    fn hosts(&mut self, add: &[String], remove: &[String]) {
        for (word, names) in [("add", add), ("remove", remove)] {
            if !names.is_empty() {
                self.report.next(format!("hosts {word} {}", names.join(" ")));
            }
        }
    }

    // ── what BHServe made for a site ────────────────────────────────────────

    fn record_file(&self, name: &str) -> PathBuf {
        self.home("sites-meta").join(format!("{name}.json"))
    }
    /// None: nothing is known about it, so nothing is deleted.
    pub fn record(&self, name: &str) -> Option<Record> {
        let v: Value = serde_json::from_str(&read(self.record_file(name))?).ok()?;
        let get = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Some(String::new()),
            Some(v) => v.as_str().map(str::to_string),
        };
        Some(Record { project: get("Project")?, served: get("DocRoot")?, database: get("Database")?, engine: get("DbEngine")? })
    }
    pub fn write_record(&self, name: &str, r: &Record, change: &mut Change) -> Done {
        let v = json!({ "Project": r.project, "DocRoot": r.served, "Database": r.database, "DbEngine": r.engine });
        let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
        let file = self.record_file(name);
        change.write(&file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))
    }

    // ── adding ──────────────────────────────────────────────────────────────

    /// `https`: "off" = also without a certificate an earlier site of this name left behind.
    fn add(&mut self, name: &str, php: &str, root: &str, server: &str, kind: &str, https: &str) -> Done {
        if !matches!(kind, "wordpress" | "php" | "laravel" | "others") {
            return Err("--type must be wordpress|php|laravel|others".into());
        }
        if self.is_app(name).is_some() {
            return Err(format!("'{name}' is already the name of a Node or Python app"));
        }
        let domain = format!("{name}.{}", self.set.tld);
        self.require_free(&domain, name)?;
        let project = if root.trim().is_empty() { say(&Path::new(&self.set.sites_root).join(name)) } else { root.to_string() };
        let project = valid_root(&project)?;
        let server = if server.is_empty() { self.set.default_web.clone() } else { server.to_string() };
        self.known_server(&server)?;
        let php = self.php_choice(php)?;
        let served = if kind == "laravel" { project.join("public") } else { project.clone() };
        let before = self.site(name);
        make_folder(Some(&served))?;

        let v = Vhost {
            kind: server.clone(),
            domain: domain.clone(),
            aliases: before.as_ref().map(|s| s.v.aliases.clone()).unwrap_or_default(),
            root: say(&served),
            php: php.clone(),
            ..Vhost::default()
        };
        let site = Site { name: name.into(), v, on: true };
        let secure = https != "off" && self.has_certificate(&domain);
        let files = self.render(&site, secure)?;
        let mut change = self.checked(&files, None)?;
        if https == "off" {
            for f in self.certificate(&domain) {
                change.remove(&f).map_err(|e| format!("could not delete {}: {e}", f.display()))?;
            }
        }
        // What is recorded under this name is about an earlier site if no such site exists now.
        let mut record = before.as_ref().and_then(|_| self.record(name)).unwrap_or_default();
        (record.project, record.served) = (say(&project), say(&served));
        self.write_record(name, &record, &mut change)?;
        change.keep();
        self.report.ok(format!("site vhost: {}  (server={server})", self.site_file(name, true).display()));
        self.report.next(format!("php {}", self.set.php_version(&php)));

        // Serve it first, so that it works immediately; then its name.
        if server == "apache" {
            match self.start_apache() {
                Ok(text) => self.report.ok(text),
                Err(why) => self.warn_lines(&why),
            }
        } else if before.is_some_and(|b| b.v.kind == "apache") {
            self.load_apache()?;
        }
        self.load_or_start()?;
        self.report.next(format!("page {}", served.display()));
        self.hosts(&[domain], &[]);
        Ok(())
    }
    fn known_server(&self, server: &str) -> Done {
        match server {
            "nginx" => Ok(()),
            "apache" if self.m.find("apache", "httpd.exe").is_some() => Ok(()),
            "apache" => Err("apache backend needs httpd — install Apache from the Services page first".into()),
            _ => Err("the server must be nginx or apache".into()),
        }
    }
    /// "" is the default version: the site then follows it.
    fn php_choice(&self, php: &str) -> Result<String, String> {
        let key = match php.trim() {
            "" | "default" => self.set.default_php.clone(),
            php => php_key(php),
        };
        if is_php_key(&key) { Ok(key) } else { Err(format!("unknown PHP version '{php}'")) }
    }

    /// A Node or Python app. Adding an existing one is an edit: its old processes end first (they have the old command,
    /// folder and port, and a backend can be gone now), its subdomains stay.
    fn app(&mut self, name: &str, kind: &str, app: &str) -> Done {
        if name.contains('.') {
            return Err(format!("invalid name '{name}'"));
        }
        let (dir, other, app) = if kind == "node" { ("node-sites", "py-sites", node_site(app)) } else { ("py-sites", "node-sites", python_site(app)) };
        let app = app.ok_or("the settings of the app are not complete")?;
        let ports: Vec<i64> = if kind == "node" { ["Frontend", "Backend"].iter().filter_map(|k| app.get(k)).filter(|p| p.is_object()).map(app_port).collect() } else { vec![app_port(&app)] };
        if ports.is_empty() || ports.iter().any(|p| !(1..=65535).contains(p)) {
            return Err("a port is a number up to 65535".into());
        }
        let file = self.home(dir).join(format!("{name}.json"));
        let before = self.site(name);
        if before.is_some() && !file.is_file() {
            return Err(format!("there is already a site named '{name}'"));
        }
        if self.app_settings(other, name).is_some() {
            return Err(format!("'{name}' is already the name of another app"));
        }
        let mut site = before.unwrap_or_else(|| Site { name: name.into(), v: Vhost { domain: format!("{name}.{}", self.set.tld), ..Vhost::default() }, on: true });
        self.require_free(&site.v.domain, name)?;
        site.v.kind = kind.into();

        let mut change = Change::default();
        let text = serde_json::to_string_pretty(&app).map_err(|e| e.to_string())?;
        change.write(&file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))?;
        let vhost = self.write_site(&site)?;
        // Only now: when nginx refuses the new one, the old one goes on.
        if kind == "node" { self.node_stop(name)? } else { self.python_stop(name)? };
        vhost.keep();
        change.keep();
        self.report.ok(format!("{kind}-app vhost: {}", self.site_file(name, site.on).display()));
        self.load_or_start()?;
        self.hosts(&[site.v.domain], &[]);
        Ok(())
    }

    /// A web tool with a server of its own.
    fn proxy(&mut self, name: &str, port: &str) -> Done {
        let port = port.parse::<u16>().map_err(|_| format!("'{port}' is not a port number"))?;
        let before = self.site(name);
        if before.as_ref().is_some_and(|b| b.v.kind != "proxy") {
            return Err(format!("the site '{name}' is your own — change it under Sites"));
        }
        let domain = format!("{name}.{}", self.set.tld);
        self.require_free(&domain, name)?;
        let aliases = before.map(|b| b.v.aliases).unwrap_or_default();
        let site = Site { name: name.into(), v: Vhost { kind: "proxy".into(), domain: domain.clone(), aliases, php: "-".into(), port: port.into(), ..Vhost::default() }, on: true };
        self.write_site(&site)?.keep();
        self.report.ok(format!("site vhost: {name}.conf (proxy → :{port})"));
        self.load_or_start()?;
        self.hosts(&[domain], &[]);
        Ok(())
    }

    // ── changing ────────────────────────────────────────────────────────────

    fn php(&mut self, name: &str, php: &str) -> Done {
        let mut site = self.php_site(name)?;
        site.v.php = self.php_choice(php)?;
        self.write_site(&site)?.keep();
        self.report.next(format!("php {}", self.set.php_version(&site.v.php)));
        if site.v.kind == "apache" {
            self.load_apache()?;
        }
        self.load(false)?;
        self.report.ok(format!("{name} now on {}", site.v.php));
        Ok(())
    }

    fn root(&mut self, name: &str, root: &str) -> Done {
        let root = valid_root(root)?;
        let mut site = self.one(name)?;
        if !site.is_php() {
            return Err(format!("'{name}' is not a PHP site"));
        }
        make_folder(Some(&root))?;
        site.v.root = say(&root);
        self.write_site(&site)?.keep();
        if site.v.kind == "apache" {
            self.load_apache()?;
        }
        self.load(false)?;
        self.report.ok(format!("{name} root → {}", root.display()));
        Ok(())
    }

    fn server(&mut self, name: &str, server: &str) -> Done {
        self.known_server(server)?;
        let mut site = self.php_site(name)?;
        site.v.kind = server.into();
        let change = self.write_site(&site)?;
        if server == "apache" {
            // Not running: every page of the site would be an error, so it stays with nginx (`change` is undone).
            self.start_apache().map_err(|why| format!("{name} was not changed: {why}"))?;
        }
        change.keep();
        self.load(false)?;
        if server == "nginx" {
            self.load_apache()?;
        }
        self.report.ok(format!("{name} now served by {server}"));
        Ok(())
    }

    /// The file is the same, only its name says whether nginx takes it in.
    fn switch(&mut self, name: &str, on: bool) -> Done {
        let site = self.one(name)?;
        if site.on == on {
            self.report.ok(format!("{name} is already {}", if on { "enabled" } else { "disabled" }));
            return Ok(());
        }
        let (from, to) = (self.site_file(name, !on), self.site_file(name, on));
        let rename = |_: &Self| {
            let mut c = Change::default();
            c.rename(&from, &to).map(|()| c).map_err(|e| format!("{} can't be renamed: {e}", from.display()))
        };
        self.checked_by(rename, false, None)?.keep();
        self.load(false)?;
        self.report.ok(format!("{} {name}", if on { "enabled" } else { "disabled" }));
        Ok(())
    }

    fn subdomain(&mut self, name: &str, given: &str, add: bool) -> Done {
        let mut site = self.one(name)?;
        if site.v.kind.is_empty() {
            return Err(format!("the nginx file of '{name}' was not written by BHServe — change it by hand"));
        }
        let given = given.trim().to_lowercase();
        // One that is there can always go, whatever it ends in.
        let host = if !add && site.v.aliases.contains(&given) { given } else { self.subdomain_name(&site.v.domain, &given)? };
        let there = site.v.aliases.iter().any(|a| a.eq_ignore_ascii_case(&host));
        if add {
            if there {
                return Err(format!("{host} already exists on {name}"));
            }
            self.require_free(&host, name)?;
            site.v.aliases.push(host.clone());
        } else {
            if !there {
                return Err(format!("{host} is not a subdomain of {name}"));
            }
            site.v.aliases.retain(|a| !a.eq_ignore_ascii_case(&host));
        }
        let site = self.with_root(site);
        self.write_site(&site)?.keep();
        let secure = self.has_certificate(&site.v.domain);
        let mut certified = Ok(());
        if secure {
            certified = self.make_certificate(&site.v.domain, &site.v.aliases).map(Change::keep).map_err(|why| format!("the change is saved, but the certificate does not cover it: {why}"));
            if certified.is_ok() {
                self.report.ok(format!("certificate reissued for {}", site.hosts().join(" ")));
            }
        }
        if site.v.kind == "apache" {
            self.load_apache()?;
        }
        self.load(secure)?;
        if add {
            self.hosts(std::slice::from_ref(&host), &[]);
            self.report.ok(format!("subdomain added: {host} → {}", site.v.domain));
        } else {
            self.hosts(&[], std::slice::from_ref(&host));
            self.report.ok(format!("subdomain removed: {host}"));
        }
        certified
    }
    fn subdomain_name(&self, domain: &str, given: &str) -> Result<String, String> {
        let host = if given.contains('.') { given.to_string() } else { format!("{given}.{domain}") };
        if !host.ends_with(&format!(".{}", self.set.tld)) {
            return Err(format!("subdomain must end in .{}", self.set.tld));
        }
        if !valid_host(&host) || host.len() > 253 {
            return Err(format!("invalid subdomain '{given}'"));
        }
        if host == domain { Err("subdomain matches canonical domain".into()) } else { Ok(host) }
    }

    // ── https ───────────────────────────────────────────────────────────────

    /// mkcert's own authority was made and is trusted already (bhserve.exe does that first: it needs the administrator).
    /// Until the new one is complete the site has its old one, and without `keep` it gets that back.
    fn make_certificate(&self, domain: &str, aliases: &[String]) -> Result<Change, String> {
        let mkcert = self.m.find("mkcert", "mkcert.exe").ok_or("mkcert not installed — run: bhserve install mkcert")?;
        if let Some(bad) = std::iter::once(domain).chain(aliases.iter().map(String::as_str)).find(|n| !valid_host(n)) {
            return Err(format!("invalid domain '{bad}'"));
        }
        let work = Work::new(&self.m.home, "certificate")?;
        let mut c = quiet(&mkcert);
        c.current_dir(&work.0).args(["-cert-file", "cert.pem", "-key-file", "key.pem", domain]).args(aliases);
        let said = ask(c, "", Duration::from_secs(120));
        let new = ["cert.pem", "key.pem"].map(|f| read(work.0.join(f)).filter(|t| t.contains("-----BEGIN ")));
        let [Some(cert), Some(key)] = new else { return Err(format!("mkcert failed:\n{}", said.text())) };
        if !said.good {
            return Err(format!("mkcert failed:\n{}", said.text()));
        }
        make_folder(Some(&self.home("certs")))?;
        let mut change = Change::default();
        for (file, text) in self.certificate(domain).iter().zip([cert, key]) {
            change.write(file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))?;
        }
        Ok(change)
    }
    /// The site a domain belongs to, by its main name or a subdomain.
    pub fn site_of(&self, domain: &str) -> Result<Option<Site>, String> {
        let all = self.all_sites()?;
        Ok(all.iter().find(|s| s.v.domain == domain).or_else(|| all.iter().find(|s| s.v.aliases.iter().any(|a| a == domain))).cloned())
    }
    /// A new certificate, also in place of one that is there.
    fn secure(&mut self, domain: &str) -> Done {
        let site = self.site_of(domain)?;
        let by_hand = site.as_ref().is_some_and(|s| s.v.kind.is_empty());
        // It belongs to the site and covers all its names.
        let domain = site.as_ref().map_or(domain, |s| &s.v.domain).to_string();
        let certificate = self.make_certificate(&domain, site.as_ref().map(|s| s.v.aliases.as_slice()).unwrap_or_default())?;
        let shown = format!("cert: {}", self.home("certs").join(format!("{domain}.pem")).display());
        if let Some(site) = site {
            let site = self.with_root(site);
            self.write_site(&site)?.keep();
            certificate.keep();
            self.report.ok(shown);
            self.load(true)?;
        } else {
            certificate.keep();
            self.report.ok(shown);
        }
        if by_hand {
            self.report.warn(format!("the nginx file of {domain} was not written by BHServe — add the certificate to it by hand"));
            return Ok(());
        }
        self.report.ok(format!("secured: https://{domain}"));
        Ok(())
    }
    fn unsecure(&mut self, domain: &str) -> Done {
        let site = self.site_of(domain)?;
        let domain = site.as_ref().map_or(domain, |s| &s.v.domain).to_string();
        if !valid_host(&domain) {
            return Err(format!("invalid domain '{domain}'"));
        }
        // Its file would name a certificate that is gone, and nginx would refuse all sites.
        if site.as_ref().is_some_and(|s| s.v.kind.is_empty() && s.v.secure) {
            return Err(format!("the nginx file of {domain} was not written by BHServe — take the certificate out of it by hand first"));
        }
        let had = self.certificate(&domain).iter().any(|f| f.is_file());
        // First the site without it: nginx refuses files that name a certificate which is gone.
        let served = site.is_some();
        let mut change = match site {
            Some(site) => {
                let site = self.with_root(site);
                let files = self.render(&site, false)?;
                self.checked(&files, None)?
            }
            None => Change::default(),
        };
        for f in self.certificate(&domain) {
            change.remove(&f).map_err(|e| format!("could not delete {}: {e}", f.display()))?;
        }
        change.keep();
        self.report.ok(if had { "certificate removed" } else { "no certificate found (already http-only)" });
        if served {
            self.load(true)?;
        }
        self.report.ok(format!("unsecured: http://{domain}"));
        Ok(())
    }

    // ── removing ────────────────────────────────────────────────────────────

    pub fn plan(&self, site: &Site) -> Result<Plan, String> {
        let name = &site.name;
        let record = self.record(name);
        let (mut folders, mut names) = (Vec::new(), Vec::new());
        for (other, file, _) in sites(&self.home("nginx/sites")).into_iter().filter(|(n, ..)| n != name) {
            let text = read(&file).ok_or_else(|| format!("{} can't be read", file.display()))?;
            folders.extend(folders_in(&text));
            folders.extend(paths_in(&text));
            folders.extend(self.site(&other).map(|s| s.v.root));
            folders.extend(self.record(&other).map(|r| r.project));
            names.push(other);
        }
        for (_, file, _) in sites(&self.home("apache/sites")).into_iter().filter(|(n, ..)| n != name) {
            folders.extend(paths_in(&read(&file).ok_or_else(|| format!("{} can't be read", file.display()))?));
        }
        for dir in ["node-sites", "py-sites"] {
            for (file, other) in self.apps_in(dir)?.into_iter().filter(|(_, n)| n != name) {
                let app = self.app_settings(dir, &other).ok_or_else(|| format!("{} can't be read", file.display()))?;
                let parts = [Some(&app), app.get("Frontend"), app.get("Backend")];
                folders.extend(parts.into_iter().flatten().filter_map(|p| p.get("Dir")?.as_str()).map(str::to_string));
            }
        }
        let user = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let ours = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf()));
        let sites_root = PathBuf::from(&self.set.sites_root);
        let mut protected = vec![self.m.home.clone(), sites_root.clone(), user.clone(), windows_folder()];
        protected.extend(ours);
        protected.extend(known_folders());
        // Known only while the server it was created in runs. That it does not tell (still starting, another password):
        // dropping says why then.
        let databases = record.as_ref().filter(|r| !r.database.is_empty() && self.mysql_engine() == Some(r.engine.as_str())).and_then(|_| self.mysql_names().ok());
        let app = self.is_app(name).unwrap_or_default();
        Ok(Known { name: name.clone(), root: site.v.root.clone(), record, app, other_folders: folders, other_sites: names, allowed_in: vec![user, sites_root.clone()], ours: self.m.home.clone(), sites_root, protected, databases }.plan())
    }
    pub fn apps_in(&self, dir: &str) -> Result<Vec<(PathBuf, String)>, String> {
        let dir = self.home(dir);
        let files = match std::fs::read_dir(&dir).and_then(Iterator::collect::<Result<Vec<_>, _>>) {
            Err(e) if e.kind() == NotFound => Vec::new(),
            files => files.map_err(|e| format!("{} can't be read: {e}", dir.display()))?,
        };
        Ok(files.iter().filter_map(|f| Some((f.path(), f.file_name().to_string_lossy().strip_suffix(".json")?.to_string()))).collect())
    }

    /// `agreed`: the folder and the database the user was shown, as "=folder" ("=" for none); without a "=": not asked.
    fn remove(&mut self, name: &str, folder: bool, database: bool, agreed: &[&str]) -> Done {
        let agreed = |i: usize| agreed.get(i).and_then(|a| a.strip_prefix('='));
        // An app whose nginx file is lost can still be removed.
        let lost = || self.is_app(name).map(|_| Site { name: name.into(), v: Vhost::default(), on: true });
        let site = self.site(name).or_else(lost).ok_or_else(|| format!("no such site: {name}"))?;
        if folder || database {
            let plan = self.plan(&site)?;
            if !plan.agreed(agreed(0), agreed(1)) {
                return Err("nothing was deleted: this site changed since you confirmed. Open Remove again and check what will be deleted".into());
            }
            // First what can fail: the site stays until its database and files are really gone.
            if database && plan.database.is_empty() {
                self.report.info(format!("database: {}", plan.database_why));
            } else if database {
                self.drop_site_database(name, &plan.database)?;
                self.report.ok(format!("dropped database '{}'", plan.database));
                // At once: when a file can't be deleted the site stays, and a new database of this name is not its own.
                if let Err(why) = self.forget(&plan.database) {
                    self.report.warn(why);
                }
            }
            if folder && plan.path.is_empty() {
                self.report.info(format!("files: {}", plan.path_why));
            } else if folder {
                delete_folder(Path::new(&plan.path)).map_err(|e| {
                    let gone = if database && !plan.database.is_empty() { format!(" (its database '{}' is already deleted)", plan.database) } else { String::new() };
                    format!("could not delete all of {}{gone} — the site is still there, so you can try again: {e}", plan.path)
                })?;
                self.report.ok(format!("deleted site files: {}", plan.path));
            }
        }
        let app = self.is_app(name);
        match app {
            Some("Node") => self.node_stop(name).map(|_| ())?,
            Some(_) => self.python_stop(name).map(|_| ())?,
            None => {}
        }
        // A site that is gone is not open to the internet any more.
        if self.m.started_by(&format!("tunnel-{name}.pid")).is_some() {
            let closed = self.tunnel_stop(name)?;
            self.report.ok(closed);
        }
        let apache = self.apache_file(name);
        let had_apache = apache.is_file();
        let mut gone = vec![self.site_file(name, true), self.site_file(name, false), apache, self.record_file(name)];
        match app {
            Some("Node") => gone.push(self.home("node-sites").join(format!("{name}.json"))),
            Some(_) => gone.push(self.home("py-sites").join(format!("{name}.json"))),
            None => {}
        }
        let gone: Vec<_> = gone.into_iter().map(|f| (f, None)).collect();
        self.put(&gone)?.keep();
        self.report.ok(format!("removed vhost for {name}"));
        self.hosts(&[], &site.hosts());
        self.load(false)?;
        if had_apache {
            self.load_apache()?;
        }
        match app {
            Some(kind) => self.report.ok(format!("removed {}-app {name}", kind.to_lowercase())),
            None if !folder => self.report.info("(site files left on disk; remove manually if desired)"),
            None => {}
        }
        Ok(())
    }
    fn drop_site_database(&mut self, site: &str, name: &str) -> Done {
        let engine = self.record(site).map(|r| r.engine).unwrap_or_default();
        if self.mysql_engine() != Some(engine.as_str()) {
            let engine = if engine == "mysql" { "MySQL" } else { "MariaDB" };
            return Err(format!("nothing was deleted: start {engine} first, the database '{name}' is in it"));
        }
        if name != database_name(site) {
            return Err("nothing was deleted: this database is not the site's own".into());
        }
        self.mysql_drop(name).map_err(|e| format!("nothing was deleted: the database '{name}' could not be dropped: {e}"))
    }

    // ── settings ────────────────────────────────────────────────────────────

    /// The settings file with one value changed; everything else in it stays.
    pub fn settings_with(&self, new: &[(&str, Value)]) -> Result<String, String> {
        let file = self.home("config/bhserve.json");
        let mut all = match files::bytes(&file) {
            Err(e) if e.kind() == NotFound => Map::new(),
            Err(e) => return Err(format!("{} can't be read: {e}", file.display())),
            // A damaged file means the defaults, as everywhere. What was in it stays beside it.
            Ok(_) => match read(&file).and_then(|t| serde_json::from_str(&t).ok()).filter(right_types) {
                Some(Value::Object(o)) => o,
                _ => {
                    let copy = file.with_extension("json.damaged");
                    std::fs::copy(&file, &copy).map_err(|e| format!("{} is damaged, and a copy of it could not be made: {e}", file.display()))?;
                    Map::new()
                }
            },
        };
        all.extend(new.iter().map(|(key, value)| (key.to_string(), value.clone())));
        serde_json::to_string_pretty(&Value::Object(all)).map_err(|e| e.to_string())
    }

    fn config_set(&mut self, key: &str, value: &str) -> Done {
        let file = self.home("config/bhserve.json");
        let port = || value.parse::<u16>().ok().filter(|p| *p > 0).map(Value::from).ok_or_else(|| format!("{key} must be a port number"));
        // The app's switch, and no part of any site. Two names: the older apps read the first one.
        if key == "autostart" {
            let on = value.parse::<bool>().map_err(|_| "autostart must be true|false")?;
            let text = self.settings_with(&[("start_services_on_launch", on.into()), (key, on.into())])?;
            let mut change = Change::default();
            change.write(&file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))?;
            change.keep();
            self.report.ok(format!("start services when BHServe launches: {}", if on { "on" } else { "off" }));
            return Ok(());
        }
        let new = match key {
            "tld" if value.len() <= 63 && !value.ends_with('-') && value.starts_with(|c: char| c.is_ascii_lowercase()) && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') => value.into(),
            "tld" => return Err("tld must be lowercase letters/digits/hyphen".into()),
            "http_port" | "https_port" => port()?,
            "default_php" => self.set.php_version(&self.php_choice(value)?).into(),
            "default_web" if matches!(value, "nginx" | "apache") => value.into(),
            "default_web" => return Err("default_web must be nginx|apache".into()),
            "sites_root" if value.trim().is_empty() => return Err("sites_root cannot be empty".into()),
            "sites_root" => value.into(),
            _ => return Err(format!("unknown/uneditable key: {key}")),
        };
        let text = self.settings_with(&[(key, new)])?;
        let user = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let old = std::mem::replace(&mut self.set, Settings::read(&text, &user, &|n| std::env::var(n).ok()));

        let (mut sites, add, remove) = if matches!(key, "http_port" | "https_port" | "tld") { self.readdress(old)? } else { Default::default() };
        let mut change = Change::default();
        if let Err(e) = change.write(&file, &text) {
            // With the old settings: nginx's main file was made from the new ones.
            let left = sites.undo();
            self.set = settings(&self.m.home);
            let _ = self.nginx_files();
            return Err(format!("could not write {}: {e}{}", file.display(), not_put_back(&left)));
        }
        change.keep();
        sites.keep();
        self.hosts(&add, &remove);
        if key == "tld" {
            self.load_apache()?;
        }
        self.report.ok(format!("set {key} = {value}"));
        if matches!(key, "http_port" | "https_port" | "tld") {
            if self.set.http_port == self.set.https_port {
                self.report.warn("HTTP and HTTPS have the same port now — change one of them");
            }
            self.report.warn("restart nginx to apply: bhserve restart nginx");
        }
        Ok(())
    }

    /// New ports or a new domain ending for every site, the switched-off ones too. All of them, or none. With the names
    /// that are new, and those that are gone.
    fn readdress(&mut self, old: Settings) -> Result<(Change, Vec<String>, Vec<String>), String> {
        let mut before = Vec::new();
        for site in self.all_sites()? {
            let site = self.with_root(site);
            if site.v.kind.is_empty() {
                self.report.warn(format!("{}: its nginx file was not written by BHServe — change it by hand", site.name));
            } else if site.is_php() && site.v.root.is_empty() {
                self.report.warn(format!("{}: left out, it has no document root — fix it with: bhserve site root {} <folder>", site.name, site.name));
            } else {
                before.push(site);
            }
        }
        let after: Vec<Site> = before.iter().map(|s| s.moved(&self.set.tld)).collect();
        let names = |all: &[Site]| all.iter().flat_map(Site::hosts).collect::<Vec<_>>();
        let (old_names, new_names) = (names(&before), names(&after));
        if let Some(twice) = new_names.iter().enumerate().find(|(i, n)| new_names.iter().take(*i).any(|m| m == *n)) {
            self.set = old;
            return Err(format!("nothing was changed: two sites would get the address {}", twice.1));
        }
        // A certificate is for one name, so sites with HTTPS need a new one to keep it. They go again when the change does.
        let mut certificates = Change::default();
        for (was, now) in before.iter().zip(&after) {
            if was.v.domain != now.v.domain && self.has_certificate(&was.v.domain) {
                match self.make_certificate(&now.v.domain, &now.v.aliases) {
                    Ok(new) => certificates.with(new),
                    Err(why) => self.warn_lines(&format!("{} works over http only ({why}) — bhserve secure {}", now.v.domain, now.v.domain)),
                }
            }
        }
        let mut files = Vec::new();
        for site in &after {
            files.extend(self.render(site, self.has_certificate(&site.v.domain))?);
        }
        let mut change = self.checked(&files, Some(old))?;
        change.with(certificates);
        let without = |all: &[String], other: &[String]| all.iter().filter(|n| !other.contains(n)).cloned().collect::<Vec<_>>();
        let (add, remove) = (without(&new_names, &old_names), without(&old_names, &new_names));
        Ok((change, add, remove))
    }
}

fn not_put_back(files: &[String]) -> String {
    if files.is_empty() { String::new() } else { format!("\nthese files could not be put back as they were: {}", files.join(", ")) }
}

/// Every folder a site file names, also one the user wrote by hand.
fn folders_in(text: &str) -> Vec<String> {
    let statements = text.lines().filter_map(|l| l.trim_start().split_once(char::is_whitespace)).filter(|(k, _)| matches!(*k, "root" | "alias"));
    statements.map(|(_, v)| v.split(';').next().unwrap_or_default().trim().trim_matches(['"', '\'']).to_string()).filter(|f| !f.is_empty()).collect()
}

/// A folder with everything in it. Links inside it are removed, not followed.
pub fn delete_folder(dir: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() == NotFound => return Ok(()),
            // A program (the virus scanner, an editor) can have a file open for a moment.
            Err(_) if tries < 5 => {
                clear_read_only(dir);
                tries += 1;
                std::thread::sleep(Duration::from_millis(400));
            }
            done => return done,
        }
    }
}
/// git marks its files read-only.
fn clear_read_only(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // Of the link itself, not of what it points to.
        let Ok(m) = f.metadata() else { continue };
        if m.is_symlink() {
            continue;
        }
        let mut rights = m.permissions();
        if rights.readonly() {
            #[allow(clippy::permissions_set_readonly_false)] // Windows: only the read-only mark
            rights.set_readonly(false);
            let _ = std::fs::set_permissions(f.path(), rights);
        }
        if m.is_dir() {
            clear_read_only(&f.path());
        }
    }
}
