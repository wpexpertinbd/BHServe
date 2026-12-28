//! The site files on macOS and Linux: find them, and write one again as the same kind of site with everything it had.

use crate::change::Change;
use crate::files;
use crate::report::Report;
use crate::site::SiteFile;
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
fn exact(path: &Path) -> Result<String, String> {
    let bytes = files::bytes(path).map_err(|e| format!("{} can't be read: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not plain text", path.display()))
}

pub struct Sites<'a> {
    pub home: &'a Path,
    pub place: &'a Place,
}

impl Sites<'_> {
    /// Write every site again, after new ports or a new domain ending (`old` → `tld`).
    pub fn rewrite_all(&self, old: &str, tld: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
        for name in names(self.home)? {
            let path = file(self.home, &name);
            let ours = files::text(&path).is_some_and(|t| t.lines().any(|l| l.starts_with("# BHServe site:")));
            if !ours {
                report.warn(format!("{name}: its nginx file was not written by BHServe — change it by hand"));
                continue;
            }
            self.rewrite(&name, &path, old, tld, change, report)?;
        }
        Ok(())
    }

    fn rewrite(&self, name: &str, path: &Path, old: &str, tld: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
        let text = exact(path)?;
        let now = SiteFile::parse(&text);
        let domain = format!("{name}.{tld}");
        // The subdomains get the new ending too.
        let ending = format!(".{old}");
        let others = std::iter::once(&now.domain).chain(&now.aliases).filter(|n| !n.is_empty() && *n != "_").map(|n| match n.strip_suffix(&ending) {
            Some(start) if old != tld => format!("{start}.{tld}"),
            _ => n.clone(),
        });
        let names: Vec<String> = std::iter::once(domain.clone()).chain(others.filter(|n| *n != domain)).collect();
        let certs = self.home.join("certs");
        let secure = certs.join(format!("{domain}.pem")).is_file() && certs.join(format!("{domain}-key.pem")).is_file();
        let mut site = Site { name: name.into(), names, root: now.root, php: now.php, socket: String::new(), secure };
        let mut kind = now.server;

        // Up to 2.0.2 a port change turned Node, Python and Apache sites into plain proxies ("proxy"): undo that too.
        if matches!(kind.as_str(), "node" | "python" | "proxy") {
            for (dir, kind) in [("py-sites", "python"), ("node-sites", "node")] {
                let settings = self.home.join(dir).join(format!("{name}.json"));
                if settings.is_file() {
                    let mut app = exact(&settings)?;
                    if old != tld {
                        app = with_domain(&app, &domain);
                        write(change, &settings, &app)?;
                    }
                    let new = self.app_file(&site, kind, app).map_err(|key| format!("{}: \"{key}\" is not a port", settings.display()))?;
                    write(change, path, &new)?;
                    report.ok(format!("node vhost: {}", path.display()));
                    return Ok(());
                }
            }
        }
        let apache = self.home.join("apache/sites").join(format!("{name}.conf"));
        let port = proxy_port(&text);
        if kind == "proxy" && port == Some(APACHE_PORT) && apache.is_file() {
            let a = exact(&apache)?;
            kind = "apache".into();
            site.root = a.lines().find(|l| l.contains("DocumentRoot")).and_then(|l| l.split('"').nth(1)).unwrap_or_default().into();
            site.php = a.lines().find_map(|l| l.rsplit_once(" php=")).and_then(|(_, v)| v.split_whitespace().next()).unwrap_or_default().into();
        }
        site.socket = format!("{}/run/php-{}.sock", self.place.home, php_label(&site.php));
        match kind.as_str() {
            "proxy" => {
                let port = port.unwrap_or(8025);
                write(change, path, &self.place.nginx_proxy(&site, port))?;
                report.ok(format!("site vhost (proxy → :{port}): {}", path.display()));
            }
            "node" | "python" => {
                write(change, path, &renamed(&text, &site.names, old != tld))?;
                report.warn(format!("{name}: its settings file is missing, left as it is"));
            }
            // An empty folder would make nginx refuse everything, all sites included.
            _ if site.root.trim().is_empty() => {
                write(change, path, &renamed(&text, &site.names, old != tld))?;
                report.warn(format!("{name} has no document root, left as it is"));
            }
            "apache" => {
                write(change, &apache, &self.place.apache(&site))?;
                report.ok(format!("site vhost (apache): {}", apache.display()));
                write(change, path, &self.place.nginx_before_apache(&site))?;
                report.ok(format!("site vhost (nginx→apache): {}", path.display()));
            }
            "ols" | "openlitespeed" => {
                write(change, path, &self.place.nginx_before_ols(&site))?;
                report.ok(format!("site vhost (nginx→OpenLiteSpeed): {}", path.display()));
                report.next(format!("ols-site {name}")); // its own file belongs to root
            }
            _ => {
                write(change, path, &self.place.nginx_php(&site))?;
                report.ok(format!("site vhost (nginx): {}", path.display()));
            }
        }
        Ok(())
    }

    /// The error is the name of the setting that is no port.
    fn app_file(&self, site: &Site, kind: &str, settings: String) -> Result<String, &'static str> {
        let get = app_settings(settings);
        let port = |key: &'static str| get(key).parse::<u16>().ok().filter(|p| *p > 0).ok_or(key);
        if kind == "python" {
            return Ok(self.place.nginx_app(site, kind, port("port")?, None));
        }
        let paths = get("api_paths");
        let api = if get("be_port").is_empty() { None } else { Some((port("be_port")?, paths.as_str())) };
        Ok(self.place.nginx_app(site, kind, port("fe_port")?, api))
    }
}

pub fn write(change: &mut Change, path: &Path, text: &str) -> Result<(), String> {
    change.write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// A site that can't be made again still gets its new names.
fn renamed(text: &str, names: &[String], new: bool) -> String {
    let is_names = |l: &str| new && l.trim_start().starts_with("server_name ");
    let lines = text.split('\n').map(|l| if is_names(l) { format!("    server_name {};", names.join(" ")) } else { l.into() });
    lines.collect::<Vec<_>>().join("\n")
}

fn with_domain(settings: &str, domain: &str) -> String {
    let lines = settings.lines().map(|l| if l.starts_with("\"domain\": ") { format!("\"domain\": \"{domain}\",") } else { l.into() });
    lines.map(|l| l + "\n").collect()
}

fn proxy_port(text: &str) -> Option<u16> {
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>();
    text.lines().find_map(|l| digits(l.split_once("proxy_pass http://127.0.0.1:")?.1).parse().ok())
}
