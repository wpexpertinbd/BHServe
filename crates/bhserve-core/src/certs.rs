//! HTTPS of a site: its certificate, made by mkcert, and its nginx file, as one change. Who trusts mkcert's authority is
//! not decided here: that is the old engine's part (docs/PHASE2-RUST-ENGINE.md, version 2.7).

use crate::change::Change;
use crate::processes::{ask, everything, Listen};
use crate::report::Report;
use crate::sites::{names, Sites};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub struct Certs<'a> {
    pub sites: &'a Sites<'a>,
    pub tld: &'a str,
    /// Empty or not there: mkcert is not installed.
    pub mkcert: &'a str,
    pub change: &'a mut Change,
    pub report: &'a mut Report,
}

impl Certs<'_> {
    pub fn run(&mut self, words: &[&str]) -> Option<Result<(), String>> {
        Some(match words {
            // For the site of this address, if there is one, with all its names.
            ["new", domain] => self.renew(domain).map(|with_site| if with_site { self.report.next("restart nginx") }),
            // The same while a site is being added: the servers are told at the end of that.
            ["site", domain] => self.renew(domain).map(|_| ()),
            // Before its site is there.
            ["file", domain] => self.make(domain, &[(*domain).to_string()]),
            // After a subdomain came or went.
            ["names", name] => self.names(name),
            ["remove", domain] => self.remove(domain),
            _ => return None,
        })
    }

    fn files(&self, domain: &str) -> [PathBuf; 2] {
        ["", "-key"].map(|end| self.sites.home.join("certs").join(format!("{domain}{end}.pem")))
    }

    /// The site of an address. A name of several parts is one name: api.shop.test is not the site "api".
    fn site_of(&self, domain: &str) -> Result<Option<String>, String> {
        let name = domain.strip_suffix(&format!(".{}", self.tld)).unwrap_or(domain);
        Ok(names(self.sites.home)?.into_iter().find(|n| n == name))
    }

    /// True: a site uses it.
    fn renew(&mut self, domain: &str) -> Result<bool, String> {
        valid(domain)?;
        let site = self.site_of(domain)?;
        let mut all = vec![domain.to_string()];
        if let Some(site) = &site {
            all.extend(self.sites.names_of(site)?.into_iter().filter(|n| n != domain));
        }
        self.make(domain, &all)?;
        let [cert, _] = self.files(domain);
        self.report.ok(format!("cert: {}", cert.display()));
        self.rewrite(site, domain)
    }

    fn rewrite(&mut self, site: Option<String>, domain: &str) -> Result<bool, String> {
        let Some(name) = site else { return Ok(false) };
        self.sites.store(self.sites.load(&name)?, domain, self.change, self.report).map(|()| true)
    }

    fn names(&mut self, name: &str) -> Result<(), String> {
        let all = self.sites.names_of(name)?;
        let Some(domain) = all.first() else { return Ok(()) };
        if !self.files(domain).iter().all(|f| f.is_file()) {
            return Ok(());
        }
        // The names are saved already. Without a new certificate the old names still work.
        match self.make(domain, &all) {
            Ok(()) => self.report.ok(format!("certificate reissued for {}", all.join(" "))),
            Err(why) => self.report.warn(format!("could not reissue HTTPS certificate ({why}) — run: bhserve resecure {domain}")),
        }
        Ok(())
    }

    fn remove(&mut self, domain: &str) -> Result<(), String> {
        valid(domain)?;
        let files = self.files(domain);
        if files.iter().any(|f| f.is_file()) { self.report.ok("certificate removed") } else { self.report.info("no certificate found (already http-only)") }
        for f in &files {
            self.change.remove(f).map_err(|e| format!("could not delete {}: {e}", f.display()))?;
        }
        // nginx starts with no site at all when a file names a certificate that is gone.
        if self.rewrite(self.site_of(domain)?, domain).map_err(|why| format!("{domain} still has HTTPS: {why}"))? {
            self.report.next("restart nginx");
        }
        // A file that had to stay as it is (its settings are gone, or it has no folder).
        for f in names(self.sites.home)?.into_iter().filter_map(|n| crate::files::text(self.sites.home.join("nginx/sites").join(format!("{n}.conf")))) {
            let on = || f.lines().map(str::trim_start).filter(|l| !l.starts_with('#'));
            let end = |c: &Path| c.file_name().map(|c| format!("/certs/{}", c.to_string_lossy())).unwrap_or_default();
            if files.iter().map(|c| end(c)).any(|c| on().any(|l| l.split(['"', '\'', ';', ' ', '\t']).any(|w| w.ends_with(&c)))) {
                return Err(format!("{domain} still has HTTPS: its site file names the certificate and could not be changed"));
            }
        }
        Ok(())
    }

    /// Made in a folder of its own and put in place when it is complete: until then the site keeps the one it has.
    fn make(&mut self, domain: &str, names: &[String]) -> Result<(), String> {
        for name in names {
            valid(name)?;
        }
        if !Path::new(self.mkcert).is_file() {
            return Err("mkcert not installed — run: bhserve install mkcert".into());
        }
        let folder = self.sites.home.join("run").join(format!("cert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).map_err(|e| format!("could not make {}: {e}", folder.display()))?;
        let made = self.made(&folder, names);
        let _ = std::fs::remove_dir_all(&folder);
        let (cert, key) = made?;
        let [cert_file, key_file] = self.files(domain);
        let failed = |f: &Path, e: std::io::Error| format!("could not write {}: {e}", f.display());
        let old = crate::files::text(&key_file);
        self.change.write_private(&key_file, &key).map_err(|e| failed(&key_file, e))?;
        self.change.write(&cert_file, &cert).map_err(|e| {
            // The two belong together: with one of each nginx does not start.
            let _ = old.map(|old| self.change.write_private(&key_file, &old));
            failed(&cert_file, e)
        })
    }

    fn made(&self, folder: &Path, names: &[String]) -> Result<(String, String), String> {
        let (cert, key) = (folder.join("cert.pem"), folder.join("key.pem"));
        let mut c = Command::new(self.mkcert);
        c.arg("-cert-file").arg(&cert).arg("-key-file").arg(&key).args(names);
        let (said, good) = ask(c, Duration::from_secs(60), Listen::ToEndWithErrors, everything);
        let read = |f: &Path| crate::files::text(f).filter(|t| t.contains("-----BEGIN "));
        match (good, read(&cert), read(&key)) {
            (true, Some(cert), Some(key)) => Ok((cert, key)),
            _ => Err(format!("mkcert failed: {}", said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it gave no reason").trim())),
        }
    }
}

/// It becomes the name of a file and a word for mkcert.
fn valid(domain: &str) -> Result<(), String> {
    let plain = domain.strip_prefix("*.").unwrap_or(domain);
    let good = plain.starts_with(|c: char| c.is_ascii_alphanumeric()) && plain.len() <= 200 && !plain.contains("..")
        && plain.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if good { Ok(()) } else { Err(format!("'{domain}' is not an address")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for good in ["shop.test", "a-b.c.test", "localhost", "*.shop.test", "A_b.test", "127.0.0.1"] {
            assert!(valid(good).is_ok(), "{good}");
        }
        for bad in ["", "-install", "../x", "a/b", ".x", "a b", "*", "*.", "a..b", "a\n"] {
            assert!(valid(bad).is_err(), "{bad:?}");
        }
    }
}
