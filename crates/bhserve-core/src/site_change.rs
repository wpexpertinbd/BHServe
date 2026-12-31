//! `site add|enable|disable|php|root|server|subdomain|plan|rm`: the file half.

use crate::change::Change;
use crate::report::Report;
use crate::settings::is_php_key;
use crate::site::{not_too_long, valid_host};
use crate::sites::{names, write, Sites};
use crate::unix::php_label;
use serde_json::json;
use bhserve_admin::tasks;
use std::path::Path;

pub fn valid_name(name: &str) -> Result<(), String> {
    let good = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    if good { Ok(()) } else { Err(format!("invalid site name '{name}' (use lowercase letters, digits, hyphens, dots)")) }
}

/// OpenLiteSpeed's settings belong to root, and `bhserve-admin` takes only plain names and folders into them: said before
/// the site is saved, or it would be a site that never opens. The answer is its part of the task `ols sites`.
pub fn for_ols(name: &str, names: &[String], root: &str, php: &str, default_php: &str) -> Result<[String; 4], String> {
    let one = [name, &names.join(","), root, php_label(if php == "php" { default_php } else { php })].map(str::to_string);
    let all = [&["ols", "sites"].map(str::to_string)[..], &one[..]].concat();
    tasks::parse(tasks::System::Linux, &all).map(|_| one).map_err(|_| tasks::NOT_FOR_OLS.into())
}

/// A folder as it may stand in nginx's files, where these characters end the value or mean something.
pub fn valid_root(root: &str) -> Result<(), String> {
    if !root.starts_with('/') {
        return Err("root must be an absolute path".into());
    }
    if root.contains(|c: char| ";\"{}$\\".contains(c)) {
        return Err(format!("invalid document root '{root}' (must not contain ; \" {{ }} $ or \\)"));
    }
    if root.contains(char::is_control) { Err("invalid document root (contains a newline)".into()) } else { Ok(()) }
}

/// Nothing of ours makes a folder as administrator: the user does it, with a command that can be copied.
pub fn not_yours(folder: &str) -> String {
    format!("the folder {folder} can't be made here by you — make it first: sudo install -d -o \"$USER\" '{}'", folder.replace('\'', "'\\''"))
}

pub struct Changing<'a> {
    pub sites: &'a Sites<'a>,
    pub tld: String,
    /// What a site with "php" uses.
    pub default_php: String,
    pub user_home: String,
    pub change: &'a mut Change,
    pub report: &'a mut Report,
}

impl Changing<'_> {
    pub fn run(&mut self, words: &[&str]) -> Option<Result<(), String>> {
        let (command, name) = match words {
            ["subdomain" | "add-app", _, name, ..] | [_, name, ..] => (words.first()?, *name),
            _ => return None,
        };
        if let Err(e) = valid_name(name) {
            return Some(Err(e));
        }
        if matches!(*command, "add" | "put" | "proxy" | "add-app") {
            if let Err(e) = not_too_long(name) {
                return Some(Err(e));
            }
        }
        Some(match (*command, words) {
            ("add", [_, _, server, php, https, project, root]) => self.add(name, server, php, https, project, root),
            ("put", [_, _, kind, php, root]) => self.put(name, kind, php, root),
            ("proxy", [_, _, port]) => self.proxy(name, port),
            ("add-app", [_, kind, _, values @ ..]) => self.add_app(name, kind, values)?,
            ("plan", [_, _]) => self.plan(name),
            ("delete-folder", [_, _, confirmed, id]) => self.sites.delete_folder(name, &self.user_home, confirmed, id, self.report),
            ("forget", [_, _]) => self.sites.forget(name, self.change),
            ("enable", [_, _]) => self.switch(name, true),
            ("disable", [_, _]) => self.switch(name, false),
            ("php", [_, _, key]) => self.php(name, key),
            ("root", [_, _, folder]) => self.root(name, folder),
            ("server", [_, _, server]) => self.server(name, server),
            ("rewrite", [_, _]) => self.rewrite(name),
            ("subdomain", [_, "add", _, host]) => self.add_host(name, host),
            ("subdomain", [_, "rm", _, host]) => self.remove_host(name, host),
            _ => return None,
        })
    }

    /// The folder is there already.
    fn add(&mut self, name: &str, server: &str, php: &str, https: &str, project: &str, root: &str) -> Result<(), String> {
        if !matches!(server, "nginx" | "apache") {
            return Err("--server must be nginx or apache".into());
        }
        if !is_php_key(php) {
            return Err(format!("unknown PHP version '{php}'"));
        }
        valid_root(root)?;
        valid_root(project)?;
        let failed = |e: std::io::Error| format!("could not add {name}: {e}");
        let nginx = self.sites.home.join("nginx/sites");
        let (live, off) = (nginx.join(format!("{name}.conf")), nginx.join(format!("{name}.conf.disabled")));
        let record = |kind: &str| self.sites.home.join("sites-meta").join(format!("{name}.{kind}"));
        // Adding a site again switches it on. What is recorded about an earlier site of this name is not about this one.
        if live.is_file() {
            self.change.remove(&off).map_err(failed)?;
        } else if off.is_file() {
            self.change.rename(&off, &live).map_err(failed)?;
        } else {
            self.change.remove(&record("db")).map_err(failed)?;
        }
        let domain = format!("{name}.{}", self.tld);
        // Without HTTPS also means without a certificate an earlier site of this name left behind.
        if https == "off" {
            for end in ["", "-key"] {
                self.change.remove(&self.sites.home.join("certs").join(format!("{domain}{end}.pem"))).map_err(failed)?;
            }
        }
        let site = self.sites.fresh(name, server, root, php, None)?;
        self.sites.store(site, &domain, self.change, self.report)?;
        // The project, when only a part of it is served (Laravel): removing the site means all of it.
        if project == root { self.change.remove(&record("root")).map_err(failed) } else { write(self.change, &record("root"), &format!("{project}\n")) }
    }

    /// The site file of a web tool (phpMyAdmin, Adminer), or of a site whose certificate is new.
    fn put(&mut self, name: &str, kind: &str, php: &str, root: &str) -> Result<(), String> {
        if !matches!(kind, "nginx" | "apache") || !is_php_key(php) {
            return Err(format!("unknown web server or PHP version for {name}"));
        }
        valid_root(root)?;
        let site = self.sites.fresh(name, kind, root, php, None)?;
        self.sites.store(site, &format!("{name}.{}", self.tld), self.change, self.report)
    }

    fn proxy(&mut self, name: &str, port: &str) -> Result<(), String> {
        let port = port.parse().ok().filter(|p| *p > 0).ok_or("a port must be a number from 1 to 65535")?;
        let mut site = self.sites.fresh(name, "proxy", "", "-", None)?;
        site.port = Some(port);
        self.sites.store(site, &format!("{name}.{}", self.tld), self.change, self.report)
    }

    fn add_app(&mut self, name: &str, kind: &str, values: &[&str]) -> Option<Result<(), String>> {
        let (dir, keys): (&str, &[&str]) = match kind {
            "node" => ("node-sites", &["fe_dir", "fe_cmd", "fe_port", "be_dir", "be_cmd", "be_port", "node", "api_paths"]),
            "python" => ("py-sites", &["dir", "cmd", "port", "venv", "pyver"]),
            _ => return None,
        };
        if values.len() != keys.len() {
            return None;
        }
        if name.contains('.') {
            return Some(Err("invalid name (lowercase letters, digits, hyphens)".into()));
        }
        if values.iter().any(|v| v.contains(char::is_control)) {
            return Some(Err("folders and commands must be on one line".into()));
        }
        // Relative to what? Later nobody knows any more, and then not either whose folder it is.
        if keys.iter().zip(values).any(|(k, v)| k.ends_with("dir") && !v.is_empty() && !v.starts_with('/')) {
            return Some(Err("a folder must be an absolute path".into()));
        }
        // One per line, everything as text: versions up to 2.7 read it line by line.
        let domain = format!("{name}.{}", self.tld);
        let all = [("name", name), ("domain", &domain)].into_iter().chain(keys.iter().copied().zip(values.iter().copied()));
        let lines: Vec<String> = all.map(|(k, v)| format!("\"{k}\": {}", json!(v))).collect();
        let text = format!("{{\n{}\n}}\n", lines.join(",\n"));
        let file = self.sites.home.join(dir).join(format!("{name}.json"));
        // One of them would go on running, and nobody could stop it. Two from before 3.0 can still be changed.
        let (other, what) = if kind == "node" { ("py-sites", "pysite") } else { ("node-sites", "nodesite") };
        if !file.exists() && self.sites.home.join(other).join(format!("{name}.json")).exists() {
            return Some(Err(format!("'{name}' is already the name of another app — remove that one first: bhserve {what} rm {name}")));
        }
        // Until now a site of another kind: the database and folder recorded for that one are not this app's to delete.
        if !file.exists() {
            for kind in ["db", "root"] {
                let record = self.sites.home.join("sites-meta").join(format!("{name}.{kind}"));
                if let Err(e) = self.change.remove(&record) {
                    return Some(Err(format!("could not delete {}: {e}", record.display())));
                }
            }
        }
        Some(write(self.change, &file, &text).and_then(|()| {
            let site = self.sites.fresh(name, kind, "", "-", Some((file, text)))?;
            self.sites.store(site, &domain, self.change, self.report)
        }))
    }

    fn plan(&mut self, name: &str) -> Result<(), String> {
        let plan = self.sites.plan(name, &self.user_home)?;
        self.report.plan("kind", if plan.project { "project" } else { "root" });
        for (part, text) in [("path", &plan.path), ("path_id", &plan.path_id), ("path_why", &plan.path_why), ("db", &plan.database), ("db_why", &plan.database_why)] {
            self.report.plan(part, text);
        }
        Ok(())
    }

    /// A site that is switched off keeps its file under a name nginx does not read.
    fn switch(&mut self, name: &str, on: bool) -> Result<(), String> {
        let dir = self.sites.home.join("nginx/sites");
        let (live, off) = (dir.join(format!("{name}.conf")), dir.join(format!("{name}.conf.disabled")));
        let (from, to) = if on { (off, live) } else { (live, off) };
        if from.is_file() {
            self.change.rename(&from, &to).map_err(|e| format!("could not rename {}: {e}", from.display()))?;
            self.report.ok(format!("{} {name}", if on { "enabled" } else { "disabled" }));
        } else {
            self.report.warn(format!("{name} already {} / missing", if on { "enabled" } else { "disabled" }));
        }
        self.report.next("reload nginx");
        Ok(())
    }

    fn php(&mut self, name: &str, key: &str) -> Result<(), String> {
        if !is_php_key(key) {
            return Err(format!("unknown PHP version '{key}'"));
        }
        let mut site = self.php_site(name)?;
        if site.kind == "ols" {
            for_ols(name, &site.site.names, &site.site.root, key, &self.default_php)?;
        }
        site.site.php = key.into();
        self.report.next(format!("php {key}"));
        self.store(name, site, &format!("{name} now uses {key}"))
    }

    fn root(&mut self, name: &str, folder: &str) -> Result<(), String> {
        valid_root(folder)?;
        let mut site = self.sites.load(name)?;
        only_php(name, &site)?;
        if site.kind == "ols" {
            for_ols(name, &site.site.names, folder, &site.site.php, &self.default_php)?;
        }
        site.site.root = folder.into();
        // The project folder recorded when the site was added belongs to the old one.
        let record = self.sites.home.join("sites-meta").join(format!("{name}.root"));
        let project = crate::files::text(&record).unwrap_or_default();
        if format!("{}/public", project.lines().next().unwrap_or_default()) != folder {
            self.change.remove(&record).map_err(|e| format!("could not delete {}: {e}", record.display()))?;
        }
        self.store(name, site, &format!("{name} root → {folder}"))?;
        // Last: it can't be undone. Without it the files go back to the old folder.
        std::fs::create_dir_all(folder).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => not_yours(folder),
            _ => format!("could not make the folder {folder}: {e}"),
        })
    }

    fn server(&mut self, name: &str, server: &str) -> Result<(), String> {
        let server = if server == "openlitespeed" { "ols" } else { server };
        let known = matches!(server, "nginx" | "apache") || (server == "ols" && cfg!(target_os = "linux"));
        if !known {
            return Err(if cfg!(target_os = "linux") { "server must be nginx, apache or ols" } else { "server must be nginx or apache" }.into());
        }
        let mut site = self.php_site(name)?;
        if server == "ols" {
            for_ols(name, &site.site.names, &site.site.root, &site.site.php, &self.default_php)?;
        }
        site.kind = server.into();
        if server == "nginx" {
            let apache = self.sites.apache_file(name);
            self.change.remove(&apache).map_err(|e| format!("could not delete {}: {e}", apache.display()))?;
        }
        let domain = first(&site.site.names)?;
        self.sites.store(site, &domain, self.change, self.report)?;
        if server == "apache" {
            self.report.next("start apache");
        }
        self.report.ok(format!("{name} now served by {server}"));
        self.report.next("reload apache");
        self.report.next("reload nginx");
        Ok(())
    }

    /// The same site once more, after its certificate came or went.
    fn rewrite(&mut self, name: &str) -> Result<(), String> {
        let site = self.sites.load(name)?;
        let domain = format!("{name}.{}", self.tld);
        self.sites.store(site, &domain, self.change, self.report)
    }

    fn add_host(&mut self, name: &str, given: &str) -> Result<(), String> {
        let site = self.sites.load(name)?;
        let domain = first(&site.site.names)?;
        let host = self.host(&domain, given)?;
        if site.site.names.contains(&host) {
            return Err(format!("{host} already exists on {name}"));
        }
        for other in names(self.sites.home)?.into_iter().filter(|n| n != name) {
            if self.sites.names_of(&other)?.contains(&host) {
                return Err(format!("{host} is already used by another site"));
            }
        }
        let mut others: Vec<String> = site.site.names.iter().skip(1).cloned().chain([host.clone()]).collect();
        others.sort();
        others.dedup();
        let names = std::iter::once(domain.clone()).chain(others).collect();
        self.sites.store_names(site, names, self.change, self.report)?;
        self.report.ok(format!("subdomain added: {host} → {domain}"));
        self.report.next(format!("names {name}"));
        Ok(())
    }

    fn remove_host(&mut self, name: &str, given: &str) -> Result<(), String> {
        let site = self.sites.load(name)?;
        let domain = first(&site.site.names)?;
        // One that is there can always go, whatever it ends in.
        let there = |h: &String| site.site.names.iter().skip(1).any(|n| n == h);
        let host = Some(given.to_ascii_lowercase()).filter(there).map_or_else(|| self.host(&domain, given), Ok)?;
        if !there(&host) {
            return Err(format!("{host} is not a subdomain of {name}"));
        }
        let names = site.site.names.iter().filter(|n| **n != host).cloned().collect();
        self.sites.store_names(site, names, self.change, self.report)?;
        self.report.ok(format!("subdomain removed: {host}"));
        self.report.next(format!("names {name}"));
        Ok(())
    }

    /// "api" and "api.shop.test" are the same subdomain of shop.test.
    fn host(&self, domain: &str, given: &str) -> Result<String, String> {
        let given = given.to_ascii_lowercase();
        let host = if given.contains('.') { given.clone() } else { format!("{given}.{domain}") };
        if !host.ends_with(&format!(".{}", self.tld)) {
            return Err(format!("subdomain must end in .{}", self.tld));
        }
        if !valid_host(&host) {
            return Err(format!("invalid subdomain '{given}'"));
        }
        if host == domain { Err("subdomain matches canonical domain".into()) } else { Ok(host) }
    }

    /// A PHP site with its folder. An old version could lose the folder in the file: then it is the usual one, if there.
    fn php_site(&mut self, name: &str) -> Result<crate::sites::Found, String> {
        let mut site = self.sites.load(name)?;
        only_php(name, &site)?;
        if site.site.root.trim().is_empty() {
            let usual = format!("{}/{name}", self.sites.folder);
            if !Path::new(&usual).is_dir() {
                return Err(format!("site '{name}' has no document root — fix it with: bhserve site root {name} <folder>"));
            }
            self.report.warn(format!("{name}: document root was missing — restored to {usual}"));
            site.site.root = usual;
        }
        Ok(site)
    }

    fn store(&mut self, name: &str, site: crate::sites::Found, done: &str) -> Result<(), String> {
        let (domain, apache) = (first(&site.site.names)?, site.kind == "apache");
        debug_assert_eq!(site.site.name, name);
        self.sites.store(site, &domain, self.change, self.report)?;
        self.report.ok(done);
        if apache {
            self.report.next("reload apache");
        }
        self.report.next("reload nginx");
        Ok(())
    }
}

fn only_php(name: &str, site: &crate::sites::Found) -> Result<(), String> {
    if site.is_php() { Ok(()) } else { Err(format!("'{name}' is not a PHP site")) }
}
fn first(names: &[String]) -> Result<String, String> {
    names.first().cloned().ok_or_else(|| "this site's nginx file has no server_name".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_folders_are_read_strictly() {
        for good in ["shop", "a.b-c", "0x"] {
            assert!(valid_name(good).is_ok(), "{good}");
        }
        for bad in ["", "-a", ".a", "A", "a/b", "a b", "a\n", "é", "../x"] {
            assert!(valid_name(bad).is_err(), "{bad:?}");
        }
        for good in ["a.test", "a-b.c.test"] {
            assert!(valid_host(good), "{good}");
        }
        for bad in ["test", "a..test", "-a.test", "a-.test", ".test", "a.test.", "*.test", "a_b.test", "a b.test"] {
            assert!(!valid_host(bad), "{bad}");
        }
        assert!(valid_root("/a b/ünï@x").is_ok());
        for bad in ["", "a/b", "/a;b", "/a\"", "/{", "/$x", "/a\\b", "/a\nb"] {
            assert!(valid_root(bad).is_err(), "{bad:?}");
        }
    }
}
