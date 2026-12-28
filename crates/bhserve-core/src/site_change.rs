//! `site enable|disable|php|root|server|subdomain`: the file half.

use crate::change::Change;
use crate::report::Report;
use crate::settings::is_php_key;
use crate::sites::{names, Sites};
use std::path::Path;

pub fn valid_name(name: &str) -> Result<(), String> {
    let good = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    if good { Ok(()) } else { Err(format!("invalid site name '{name}' (use lowercase letters, digits, hyphens, dots)")) }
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

/// Written out as nginx compares it: labels of a-z, 0-9 and inner hyphens, at least two.
fn valid_host(host: &str) -> bool {
    let inner = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let label = |l: &str| l.bytes().next().is_some_and(inner) && l.bytes().last().is_some_and(inner) && l.bytes().all(|b| inner(b) || b == b'-');
    host.contains('.') && host.split('.').all(label)
}

pub struct Changing<'a> {
    pub sites: &'a Sites<'a>,
    pub tld: String,
    pub change: &'a mut Change,
    pub report: &'a mut Report,
}

impl Changing<'_> {
    pub fn run(&mut self, words: &[&str]) -> Option<Result<(), String>> {
        let (command, name) = match words {
            ["subdomain", _, name, ..] | [_, name, ..] => (words.first()?, *name),
            _ => return None,
        };
        if let Err(e) = valid_name(name) {
            return Some(Err(e));
        }
        Some(match (*command, words) {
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
        site.site.php = key.into();
        self.report.next(format!("php {key}"));
        self.store(name, site, &format!("{name} now uses {key}"))
    }

    fn root(&mut self, name: &str, folder: &str) -> Result<(), String> {
        valid_root(folder)?;
        let mut site = self.sites.load(name)?;
        only_php(name, &site)?;
        std::fs::create_dir_all(folder).map_err(|e| format!("could not make the folder {folder}: {e}"))?;
        site.site.root = folder.into();
        // The project folder recorded when the site was added belongs to the old one.
        let record = self.sites.home.join("sites-meta").join(format!("{name}.root"));
        let project = crate::files::text(&record).unwrap_or_default();
        if format!("{}/public", project.lines().next().unwrap_or_default()) != folder {
            self.change.remove(&record).map_err(|e| format!("could not delete {}: {e}", record.display()))?;
        }
        self.store(name, site, &format!("{name} root → {folder}"))
    }

    fn server(&mut self, name: &str, server: &str) -> Result<(), String> {
        let server = if server == "openlitespeed" { "ols" } else { server };
        let known = matches!(server, "nginx" | "apache") || (server == "ols" && cfg!(target_os = "linux"));
        if !known {
            return Err(if cfg!(target_os = "linux") { "server must be nginx, apache or ols" } else { "server must be nginx or apache" }.into());
        }
        let mut site = self.php_site(name)?;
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
            // A file of the user that can't be read can't be asked, and is no reason to stop.
            if self.sites.load(&other).is_ok_and(|o| o.site.names.contains(&host)) {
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
