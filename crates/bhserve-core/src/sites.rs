//! The site files on macOS and Linux: find them, and write one again as the same kind of site with everything it had.

use crate::change::Change;
use crate::files;
use crate::report::Report;
use crate::site::SiteFile;
use crate::site_change::valid_name;
use crate::unix::{app_settings, php_label};
use crate::vhost::{Place, Site, APACHE_PORT};
use std::path::{Path, PathBuf};

const OFF: &str = ".conf.disabled";

fn folder(home: &Path) -> PathBuf {
    home.join("nginx/sites")
}

/// All sites, also those switched off, in the order of their names.
pub fn names(home: &Path) -> Result<Vec<String>, String> {
    let dir = folder(home);
    let list = match std::fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        list => list.and_then(|l| l.collect::<Result<Vec<_>, _>>()).map_err(|e| format!("{} can't be read: {e}", dir.display()))?,
    };
    let mut names: Vec<String> = list
        .iter()
        .filter_map(|f| f.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .filter_map(|n| n.strip_suffix(OFF).or_else(|| n.strip_suffix(".conf")).map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// A site's nginx file: a site that is switched off stays so when its file is written again.
pub fn file(home: &Path, name: &str) -> PathBuf {
    let on = folder(home).join(format!("{name}.conf"));
    let off = folder(home).join(format!("{name}{OFF}"));
    if !on.is_file() && off.is_file() { off } else { on }
}

/// Exactly as it is in the file, or an error: a folder's name that can't be read must not be written back changed.
pub fn exact(path: &Path) -> Result<String, String> {
    let bytes = files::bytes(path).map_err(|e| format!("{} can't be read: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not plain text", path.display()))
}

pub struct Sites<'a> {
    pub home: &'a Path,
    pub place: &'a Place,
    /// Where new sites go.
    pub folder: String,
}

/// One site, read from its files.
pub struct Found {
    path: PathBuf,
    text: String,
    /// nginx, apache, ols, node, python or proxy
    pub kind: String,
    pub site: Site,
    /// Where a proxy leads.
    pub port: Option<u16>,
    /// The settings file of a Node or Python app, and its text.
    app: Option<(PathBuf, String)>,
}

impl Found {
    /// Its new names: in the text too, for a file that is not made again.
    pub fn rename(&mut self, names: Vec<String>) {
        self.site.names = names;
        let line = format!("    server_name {};", self.site.names.join(" "));
        let is_names = |l: &str| l.trim_start().starts_with("server_name ");
        self.text = self.text.split('\n').map(|l| if is_names(l) { line.as_str() } else { l }).collect::<Vec<_>>().join("\n");
    }
    /// A PHP or HTML site: only these have a folder, a PHP version and a choice of web server.
    pub fn is_php(&self) -> bool {
        !matches!(self.kind.as_str(), "node" | "python" | "proxy")
    }
}

impl Sites<'_> {
    /// Write every site again, after new ports or a new domain ending (`old` → `tld`).
    pub fn rewrite_all(&self, old: &str, tld: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
        for name in names(self.home)? {
            let ours = exact(&file(self.home, &name))?.lines().any(|l| l.starts_with("# BHServe site:"));
            if !ours {
                report.warn(format!("{name}: its nginx file was not written by BHServe — change it by hand"));
                continue;
            }
            let mut found = self.load(&name)?;
            let domain = format!("{name}.{tld}");
            if old != tld {
                // The subdomains get the new ending too.
                let ending = format!(".{old}");
                let new = found.site.names.iter().map(|n| n.strip_suffix(&ending).map_or(n.clone(), |start| format!("{start}.{tld}")));
                let names = std::iter::once(domain.clone()).chain(new.filter(|n| *n != domain)).collect();
                found.rename(names);
                if let Some((path, text)) = &mut found.app {
                    *text = with_domain(text, &domain);
                    write(change, path, text)?;
                }
            }
            self.store(found, &domain, change, report)?;
        }
        Ok(())
    }

    /// Its names, whatever else is wrong with it.
    pub fn names_of(&self, name: &str) -> Result<Vec<String>, String> {
        Ok(names_in(&SiteFile::parse(&exact(&file(self.home, name))?)))
    }

    pub fn load(&self, name: &str) -> Result<Found, String> {
        let path = file(self.home, name);
        if !path.is_file() {
            return Err(format!("no site '{name}'"));
        }
        let text = exact(&path)?;
        let now = SiteFile::parse(&text);
        let names = names_in(&now);
        let site = Site { name: name.into(), names, root: now.root, php: now.php, socket: String::new(), secure: false };
        let mut found = Found { port: proxy_port(&text), path, text, kind: now.server, site, app: None };
        // Up to 2.0.2 a port change turned Node, Python and Apache sites into plain proxies ("proxy"): undo that too.
        if matches!(found.kind.as_str(), "node" | "python" | "proxy") {
            for (dir, kind) in [("py-sites", "python"), ("node-sites", "node")] {
                let settings = self.home.join(dir).join(format!("{name}.json"));
                if settings.is_file() {
                    found.kind = kind.into();
                    found.app = Some((settings.clone(), exact(&settings)?));
                    return Ok(found);
                }
            }
        }
        let apache = self.apache_file(name);
        if found.kind == "proxy" && found.port == Some(APACHE_PORT) && apache.is_file() {
            let a = exact(&apache)?;
            found.kind = "apache".into();
            found.site.root = a.lines().find(|l| l.contains("DocumentRoot")).and_then(|l| l.split('"').nth(1)).unwrap_or_default().into();
            found.site.php = a.lines().find_map(|l| l.rsplit_once(" php=")).and_then(|(_, v)| v.split_whitespace().next()).unwrap_or_default().into();
        }
        Ok(found)
    }

    /// A site that is added, or added again: only the other names of an earlier one stay.
    pub fn fresh(&self, name: &str, kind: &str, root: &str, php: &str, app: Option<(PathBuf, String)>) -> Result<Found, String> {
        let path = file(self.home, name);
        let names = if path.is_file() { self.load(name)?.site.names } else { Vec::new() };
        let site = Site { name: name.into(), names, root: root.into(), php: php.into(), socket: String::new(), secure: false };
        Ok(Found { path, text: String::new(), kind: kind.into(), site, port: None, app })
    }

    pub fn apache_file(&self, name: &str) -> PathBuf {
        self.home.join("apache/sites").join(format!("{name}.conf"))
    }

    /// Write a site as what it is, under this main name; its other names stay.
    pub fn store(&self, found: Found, domain: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
        let Found { path, text, kind, mut site, port, app } = found;
        let name = site.name.clone();
        site.names = std::iter::once(domain.to_string()).chain(site.names.into_iter().filter(|n| n != domain)).collect();
        let certs = self.home.join("certs");
        site.secure = certs.join(format!("{domain}.pem")).is_file() && certs.join(format!("{domain}-key.pem")).is_file();
        site.socket = format!("{}/run/php-{}.sock", self.place.home, php_label(&site.php));
        if let Some((settings, app)) = app {
            let new = self.app_file(&site, &kind, app).map_err(|key| format!("{}: \"{key}\" is not valid", settings.display()))?;
            write(change, &path, &new)?;
            report.ok(format!("node vhost: {}", path.display()));
            return Ok(());
        }
        match kind.as_str() {
            "proxy" => {
                let port = port.unwrap_or(8025);
                write(change, &path, &self.place.nginx_proxy(&site, port))?;
                report.ok(format!("site vhost (proxy → :{port}): {}", path.display()));
            }
            "node" | "python" => {
                write(change, &path, &text)?;
                report.warn(format!("{name}: its settings file is missing, left as it is"));
            }
            // An empty folder would make nginx refuse everything, all sites included.
            _ if site.root.trim().is_empty() => {
                write(change, &path, &text)?;
                report.warn(format!("{name} has no document root, left as it is"));
            }
            "apache" => {
                let apache = self.apache_file(&name);
                write(change, &apache, &self.place.apache(&site))?;
                report.ok(format!("site vhost (apache): {}", apache.display()));
                write(change, &path, &self.place.nginx_before_apache(&site))?;
                report.ok(format!("site vhost (nginx→apache): {}", path.display()));
            }
            "ols" | "openlitespeed" => {
                write(change, &path, &self.place.nginx_before_ols(&site))?;
                report.ok(format!("site vhost (nginx→OpenLiteSpeed): {}", path.display()));
                // Its own file belongs to root, who gets only a checked name.
                if valid_name(&name).is_ok() { report.next(format!("ols-site {name}")) } else { report.warn(format!("{name}: not a site name, its OpenLiteSpeed file stays as it is")) }
            }
            _ => {
                write(change, &path, &self.place.nginx_php(&site))?;
                report.ok(format!("site vhost (nginx): {}", path.display()));
            }
        }
        Ok(())
    }

    /// Only the names in its nginx file change, whatever else the user has in there; Apache has to know them too.
    pub fn store_names(&self, mut found: Found, names: Vec<String>, change: &mut Change, report: &mut Report) -> Result<(), String> {
        found.rename(names);
        write(change, &found.path, &found.text)?;
        if found.kind == "apache" {
            let (apache, mut site) = (self.apache_file(&found.site.name), found.site);
            site.socket = format!("{}/run/php-{}.sock", self.place.home, php_label(&site.php));
            write(change, &apache, &self.place.apache(&site))?;
            report.ok(format!("site vhost (apache): {}", apache.display()));
        }
        Ok(())
    }

    /// The error is the name of the setting that is wrong.
    fn app_file(&self, site: &Site, kind: &str, settings: String) -> Result<String, &'static str> {
        let get = app_settings(settings);
        let port = |key: &'static str| get(key).parse::<u16>().ok().filter(|p| *p > 0).ok_or(key);
        if kind == "python" {
            return Ok(self.place.nginx_app(site, kind, port("port")?, None));
        }
        let paths = get("api_paths");
        if !valid_paths(&paths) {
            return Err("api_paths");
        }
        let api = if get("be_port").is_empty() { None } else { Some((port("be_port")?, paths.as_str())) };
        Ok(self.place.nginx_app(site, kind, port("fe_port")?, api))
    }
}

fn names_in(file: &SiteFile) -> Vec<String> {
    std::iter::once(&file.domain).chain(&file.aliases).filter(|n| !n.is_empty() && *n != "_").cloned().collect()
}

/// A part of nginx's `location ~ ^/(…)(/|$)`: these characters would end it, and more could be written behind it.
pub fn valid_paths(paths: &str) -> bool {
    !paths.contains(|c: char| c.is_whitespace() || c.is_control() || ";{}\"'".contains(c))
}

pub fn write(change: &mut Change, path: &Path, text: &str) -> Result<(), String> {
    change.write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
}

fn with_domain(settings: &str, domain: &str) -> String {
    let lines = settings.lines().map(|l| if l.starts_with("\"domain\": ") { format!("\"domain\": \"{domain}\",") } else { l.into() });
    lines.map(|l| l + "\n").collect()
}

fn proxy_port(text: &str) -> Option<u16> {
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>();
    text.lines().find_map(|l| digits(l.split_once("proxy_pass http://127.0.0.1:")?.1).parse().ok())
}
