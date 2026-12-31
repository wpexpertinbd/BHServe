//! How the Windows engine reads its files. No Windows calls here, so these rules are tested on every system.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ── settings ────────────────────────────────────────────────────────────────

/// `config\bhserve.json`. A missing or damaged file means the defaults, all of them.
pub struct Settings {
    pub tld: String,
    pub http_port: i32,
    pub https_port: i32,
    pub default_php: String,
    pub default_web: String,
    pub sites_root: String,
    pub start_on_launch: bool,
    /// Of root in the database server that runs, "" = none.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub root_password: String,
    /// The same for "mariadb" and "mysql", as far as BHServe knows them: each has a root of its own. "mysql-before": the
    /// one before the last change, for some time (see [`right_password_of`]).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub root_passwords: BTreeMap<String, String>,
}

impl Settings {
    pub fn read(text: &str, user_folder: &Path, variable: &dyn Fn(&str) -> Option<String>) -> Settings {
        let v = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok().filter(right_types).unwrap_or_else(|| json!({}));
        let text = |k: &str, default: &str| v.get(k).and_then(Value::as_str).unwrap_or(default).to_string();
        let port = |k: &str, default| v.get(k).and_then(Value::as_i64).and_then(|p| p.try_into().ok()).unwrap_or(default);
        Settings {
            tld: text("tld", "test"),
            http_port: port("http_port", 80),
            https_port: port("https_port", 443),
            default_php: php_key(&text("default_php", "8.5")),
            default_web: text("default_web", "nginx"),
            sites_root: match v.get("sites_root").and_then(Value::as_str) {
                Some(s) => expand(s, variable),
                None => user_folder.join("BHServe").join("www").to_string_lossy().into_owned(),
            },
            start_on_launch: v.get("start_services_on_launch").and_then(Value::as_bool).unwrap_or(false),
            root_password: text("root_password", ""),
            root_passwords: v.get("root_passwords").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, p)| Some((k.clone(), p.as_str()?.to_string()))).collect(),
        }
    }
    /// "8.4": the version a key means. "php" is the default one.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn php_version(&self, key: &str) -> String {
        let key = if key == "php" { &self.default_php } else { key };
        key.strip_prefix("php@").unwrap_or(key).to_string()
    }
}

pub fn right_types(v: &Value) -> bool {
    let all = |keys: &[&str], ok: fn(&Value) -> bool| keys.iter().all(|k| v.get(k).is_none_or(ok));
    let int = |v: &Value| v.as_i64().is_some_and(|n| i32::try_from(n).is_ok());
    v.is_object()
        && all(&["tld", "default_php", "default_web", "sites_root", "root_password"], Value::is_string)
        && all(&["autostart", "minimize_to_tray", "auto_update", "start_services_on_launch"], Value::is_boolean)
        && all(&["http_port", "https_port", "dashboard_page_size", "sites_page_size", "databases_page_size", "apps_page_size"], int)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn before(engine: &str) -> String {
    format!("{engine}-before")
}
/// root's password of each server once `engine` has this one. Up to 3.0 one was saved for both: where nothing is known of
/// the other, `now` was its own.
fn with_password(engine: &str, password: &str, now: &str, each: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut each = each.clone();
    each.entry(if engine == "mysql" { "mariadb" } else { "mysql" }.into()).or_insert(now.into());
    each.insert(engine.into(), password.into());
    each
}
/// The same while it is changed, and for some time after that: the one it has now (`now`) stays beside it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn with_new_password(engine: &str, password: &str, now: &str, each: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut each = with_password(engine, password, now, each);
    each.insert(before(engine), now.into());
    each
}
/// `engine` runs: which password counts, and the one of each. `sure`: the last change is so long ago that the server has
/// it on its disk. `opens`: None without an answer, and that is no reason to change anything. None: all is right as it is,
/// or nobody knows the password here.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn right_password_of(
    engine: &str,
    now: &str,
    each: &BTreeMap<String, String>,
    sure: bool,
    opens: impl Fn(&str) -> Option<bool>,
) -> Option<(String, BTreeMap<String, String>)> {
    let before = before(engine);
    let of = |key: &str| each.get(key).map(String::as_str);
    // The one in use, its own, the one before, and none: it can be a new server.
    let mut tried: Vec<&str> = Vec::new();
    for password in [Some(now), of(engine), of(&before), Some("")].into_iter().flatten() {
        if tried.contains(&password) {
            continue;
        }
        tried.push(password);
        if opens(password)? {
            // Where it is the one in use, nothing new is known of the other server.
            let mut new = if password == now { each.clone() } else { with_password(engine, password, now, each) };
            new.insert(engine.into(), password.into());
            if sure || of(engine) != Some(password) {
                new.remove(&before);
            }
            return (password != now || new != *each).then(|| (password.into(), new));
        }
    }
    None
}
/// The client's words for a login the server does not want. The number is there in every language.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn refused(err: &str) -> bool {
    ["Access denied", "ERROR 1045", "ERROR 1698"].iter().any(|t| err.contains(t))
}
/// `bhserve config show`: that there is a password, not which one.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn without_passwords(settings: &str) -> Option<String> {
    fn hide(v: &mut Value) {
        match v {
            Value::String(s) if !s.is_empty() => *s = "(saved)".into(),
            Value::Object(all) => all.values_mut().for_each(hide),
            _ => {}
        }
    }
    let mut v: Value = serde_json::from_str(settings.trim_start_matches('\u{feff}')).ok()?;
    ["root_password", "root_passwords"].iter().filter_map(|k| v.get_mut(*k).map(hide)).for_each(drop);
    serde_json::to_string_pretty(&v).ok()
}

/// "8.5", "php@8.5" and " 8.5 " are the same version.
pub fn php_key(v: &str) -> String {
    match v.trim() {
        "" | "default" => "php@8.5".into(),
        "php" => "php".into(),
        v if v.starts_with("php@") => v.into(),
        v => format!("php@{v}"),
    }
}

/// %NAME% becomes its value; an unknown name stays as it is.
fn expand(s: &str, variable: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after.split_once('%').and_then(|(name, tail)| Some((variable(name).filter(|_| !name.is_empty())?, tail))) {
            Some((value, tail)) => {
                out.push_str(&value);
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

// ── sites ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vhost {
    /// nginx, apache, node, python, proxy, or "" for a file BHServe did not write.
    pub kind: String,
    pub domain: String,
    pub aliases: Vec<String>,
    pub root: String,
    pub php: String,
    /// Of the first proxy_pass, 0 without one.
    pub port: i64,
    pub secure: bool,
}

/// Where Apache listens behind nginx.
const APACHE_PORT: &str = "8080";

impl Vhost {
    /// `apache` = Apache's own file of this site, "" without one.
    pub fn parse(text: &str, apache: &str) -> Vhost {
        let names = after_word(text, "server_name").and_then(|v| v.split_once(';')).map(|(v, _)| v).unwrap_or_default();
        let mut hosts = names.split_whitespace().filter(|h| *h != "_").map(str::to_string);
        let head = text.lines().map(str::trim_start).find(|l| l.starts_with("# BHServe site:")).unwrap_or_default();
        let mut kind: String = head
            .match_indices("server=")
            .find(|(i, _)| !head.get(..*i).unwrap_or_default().ends_with(word))
            .map(|(i, m)| head.get(i + m.len()..).unwrap_or_default().chars().take_while(|c| word(*c)).collect())
            .unwrap_or_default();
        let mut root = root(text);
        let mut php = value(text, "php=");
        let port: String = text
            .split_once("proxy_pass http://127.0.0.1:")
            .map(|(_, v)| v.chars().take_while(char::is_ascii_digit).collect())
            .unwrap_or_default();
        if !head.is_empty() && kind.is_empty() {
            kind = if root.is_empty() { "proxy" } else { "nginx" }.into();
        }
        // Up to 2.0.2 a new port or HTTPS on/off rewrote an Apache site as a plain proxy to Apache and lost its folder
        // and PHP. Apache's own file still has both.
        if kind == "proxy" && port == APACHE_PORT && !apache.is_empty() {
            kind = "apache".into();
            root = document_root(apache);
            php = value(apache, "php=");
        }
        if php.is_empty() {
            php = "php".into();
        }
        let domain = hosts.next().unwrap_or_default();
        Vhost { kind, domain, aliases: hosts.collect(), root, php, port: port.parse().unwrap_or(0), secure: text.contains("ssl_certificate ") }
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
/// What follows a word and at least one space.
fn after_word<'a>(text: &'a str, w: &str) -> Option<&'a str> {
    text.match_indices(w).find_map(|(i, _)| text.get(i + w.len()..)?.strip_prefix(char::is_whitespace)).map(str::trim_start)
}
/// The value after the first `key`, up to a space.
fn value(text: &str, key: &str) -> String {
    text.match_indices(key)
        .filter_map(|(i, _)| text.get(i + key.len()..)?.split(char::is_whitespace).next())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_string()
}
fn root(text: &str) -> String {
    let line = text.lines().find_map(|l| {
        let v = l.trim_start().strip_prefix("root")?.strip_prefix(char::is_whitespace)?;
        // Between quotes a ; belongs to the name: cut there it would be another folder.
        match v.trim_start().strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').map(|(v, _)| v),
            None => v.split_once(';').map(|(v, _)| v.trim()),
        }
        .filter(|v| !v.is_empty())
    });
    line.unwrap_or_default().to_string()
}

/// Every full path (`C:/www/x`) a server's file names, wherever it stands: also `location /a { alias C:/www/x; }`.
pub fn paths_in(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    for (i, _) in text.match_indices(':') {
        let (Some(before), Some(after)) = (text.get(..i), text.get(i + 1..)) else { continue };
        let mut back = before.chars().rev();
        // One letter alone, or it is `http:/`.
        let Some(drive) = back.next().filter(char::is_ascii_alphabetic) else { continue };
        let edge = back.next();
        if !after.starts_with(['/', '\\']) || edge.is_some_and(char::is_alphanumeric) {
            continue;
        }
        let end: &[char] = match edge { Some('"') => &['"'], Some('\'') => &['\''], _ => &[';', '\n', '\r', '"', '{', '}', '>'] };
        let path = after.split(end).next().unwrap_or_default().trim_end();
        all.push(format!("{drive}:{path}"));
    }
    all
}
fn document_root(apache: &str) -> String {
    let line = apache.lines().map(str::trim_start).find_map(|l| {
        let (key, v) = l.split_once(char::is_whitespace)?;
        let v = v.trim_start().strip_prefix('"')?.split_once('"')?.0;
        (key.eq_ignore_ascii_case("DocumentRoot") && !v.is_empty()).then_some(v)
    });
    line.unwrap_or_default().to_string()
}

/// The site names with their files, a switched-on one before a switched-off one of the same name.
pub fn sites(dir: &Path) -> Vec<(String, PathBuf, bool)> {
    let files = std::fs::read_dir(dir).map(|d| d.flatten().collect::<Vec<_>>()).unwrap_or_default();
    let mut v: Vec<(String, PathBuf, bool)> = Vec::new();
    for (ending, on) in [(".conf", true), (".conf.disabled", false)] {
        for f in files.iter().filter(|f| f.path().is_file()) {
            if let Some(name) = f.file_name().to_string_lossy().strip_suffix(ending) {
                if !v.iter().any(|(n, ..)| n == name) {
                    v.push((name.to_string(), f.path(), on));
                }
            }
        }
    }
    v.sort_by_key(|(n, ..)| n.to_lowercase());
    v
}

/// "/api| storage/" → "api|storage". Names that can't be a path are left out.
pub fn api_paths(list: &str) -> String {
    let mut v: Vec<&str> = Vec::new();
    for p in list.split('|').map(|p| p.trim().trim_matches('/')) {
        let plain = p.split('/').all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)));
        if plain && !p.contains("..") && !v.contains(&p) {
            v.push(p);
        }
    }
    v.join("|")
}

/// A Node site's settings, or None when a field has a wrong type: then it is no Node site.
pub fn node_site(text: &str) -> Option<Value> {
    let part = |v: &Value| typed(v, &["Dir", "Cmd"], &["Port"], &[]);
    let v = serde_json::from_str(text).ok().filter(|v| typed(v, &["Name", "ApiPath"], &[], &[]))?;
    (v.get("Frontend").is_none_or(part) && v.get("Backend").is_none_or(|b| b.is_null() || part(b))).then_some(v)
}
pub fn python_site(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().filter(|v| typed(v, &["Name", "Dir", "Cmd", "PyVer"], &["Port"], &["Venv"]))
}
fn typed(v: &Value, texts: &[&str], numbers: &[&str], switches: &[&str]) -> bool {
    let all = |keys: &[&str], ok: fn(&Value) -> bool| keys.iter().all(|k| v.get(k).is_none_or(ok));
    v.is_object()
        && all(texts, |v| v.is_string() || v.is_null())
        && all(numbers, |v| v.as_i64().is_some_and(|n| i32::try_from(n).is_ok()))
        && all(switches, Value::is_boolean)
}

// ── programs ────────────────────────────────────────────────────────────────

/// Is there a program of this name somewhere below the folder? (`bin\nginx\nginx-1.31.2\nginx.exe`)
pub fn has_program(dir: &Path, name: &str) -> bool {
    find_program(dir, name).is_some()
}
/// The one nearest to the folder; of several the newest version (an update can leave the old one beside it).
pub fn find_program(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut level = vec![dir.to_path_buf()];
    let mut links = Vec::new();
    // By levels: the programs are near the top, the many small files far below. A link in a circle ends too.
    for _ in 0..12 {
        let (mut next, mut found) = (Vec::new(), Vec::new());
        for f in level.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            let link = f.file_type().is_ok_and(|t| t.is_symlink());
            if link && f.path().is_dir() {
                // Each target once: links that point back up would multiply the work on every level.
                if let Some(to) = f.path().canonicalize().ok().filter(|to| !links.contains(to)) {
                    links.push(to);
                    next.push(f.path());
                }
            } else if f.file_type().is_ok_and(|t| t.is_dir()) {
                next.push(f.path());
            } else if f.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
                found.push(f.path());
            }
        }
        let newest = found.into_iter().max_by_key(|p| newest_version(&p.strip_prefix(dir).unwrap_or(p).to_string_lossy()));
        if newest.is_some() {
            return newest;
        }
        level = next;
    }
    None
}
/// The highest "1.29" or "1.29.3" in a path.
fn newest_version(path: &str) -> [u32; 3] {
    let mut best = [0; 3];
    for part in path.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let n: Vec<u32> = part.split('.').filter_map(|n| n.parse().ok()).collect();
        if let [a, b, rest @ ..] = n.as_slice() {
            best = best.max([*a, *b, rest.first().copied().unwrap_or(0)]);
        }
    }
    best
}

/// The port a PHP version answers on: 8.4 → 9184.
pub fn php_port(version: &str) -> u16 {
    let number = |(a, b): (&str, &str)| a.parse::<u16>().ok()?.checked_mul(10)?.checked_add(b.parse().ok()?)?.checked_add(9100);
    version.split_once('.').and_then(number).unwrap_or(9100)
}
/// It becomes part of file names.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
/// "php" or "php@8.4"
pub fn is_php_key(key: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    key == "php" || key.strip_prefix("php@").and_then(|v| v.split_once('.')).is_some_and(|(a, b)| digits(a) && digits(b))
}

/// $PORT and ${PORT} in a command, as on macOS and Linux (cmd.exe itself only knows %PORT%).
pub fn with_port(command: &str, port: i64) -> String {
    let mut out = String::new();
    let mut rest = command;
    while let Some((before, after)) = rest.split_once('$') {
        out.push_str(before);
        let plain = after.strip_prefix("PORT").filter(|t| !t.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'));
        match after.strip_prefix("{PORT}").or(plain) {
            Some(tail) => {
                out.push_str(&port.to_string());
                rest = tail;
            }
            None => {
                out.push('$');
                rest = after;
            }
        }
    }
    out + rest
}

/// Is the program inside the folder? (C:\bin2\x is not inside C:\bin.)
pub fn is_under(path: &str, dir: &str) -> bool {
    let plain = |p: &str| p.trim_start_matches(r"\\?\").replace('\\', "/").trim_end_matches('/').to_lowercase();
    let dir = plain(dir);
    !dir.is_empty() && plain(path).strip_prefix(&dir).is_some_and(|rest| rest.starts_with('/'))
}

/// Which database server gets port 3306, of those that may start: the one started last, else the only one with databases.
pub fn database_to_start(may: &[&'static str], last: &str, has_data: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    let used: Vec<&'static str> = may.iter().copied().filter(|e| has_data(e)).collect();
    let only = if let [one] = used.as_slice() { Some(*one) } else { None };
    may.iter().copied().find(|e| *e == last.trim()).or(only).or(may.first().copied())
}

/// Was this the process a run file was written for? The file is written right after the start: a process that began at
/// another time only got the same number. Both in seconds.
pub fn started_with(process: f64, file: f64) -> bool {
    process > file - 30.0 && process < file + 0.1
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn settings(t: &str) -> Settings {
        Settings::read(t, Path::new("/u"), &|n| (n == "USERPROFILE").then(|| "C:\\Users\\a b".into()))
    }

    #[test]
    fn folders_of_a_site_file() {
        assert_eq!(root("  root \"C:/www/shop;old\";\n"), "C:/www/shop;old");
        assert_eq!(root("root C:/www/a b ; # x\n"), "C:/www/a b");
        assert_eq!(root("root \"C:/www/x\n"), "");
        let text = "location /docs/ { alias \"C:/www/shop/docs/\"; }\nroot D:\\x y;\nproxy_pass http://127.0.0.1:80/;\n<Directory \"E:/a;b\">\nAlias /q F:/q\n'G:/r'";
        assert_eq!(paths_in(text), ["C:/www/shop/docs/", "D:\\x y", "E:/a;b", "F:/q", "G:/r"]);
    }

    #[test]
    fn each_database_server_has_its_own_password() {
        let each = |all: &[(&str, &str)]| all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let find = |engine: &str, now: &str, saved: &[(&str, &str)], real: &str| right_password_of(engine, now, &each(saved), true, |p| Some(p == real));
        let is = |now: &str, saved: &[(&str, &str)]| Some((now.to_string(), each(saved)));

        // The first start with this version, and nothing to do from then on.
        assert_eq!(find("mariadb", "a", &[], "a"), is("a", &[("mariadb", "a")]));
        assert_eq!(find("mariadb", "a", &[("mariadb", "a")], "a"), None);
        // The other server, that never had one, and back again.
        assert_eq!(find("mysql", "a", &[], ""), is("", &[("mariadb", "a"), ("mysql", "")]));
        assert_eq!(find("mariadb", "", &[("mariadb", "a"), ("mysql", "")], "a"), is("a", &[("mariadb", "a"), ("mysql", "")]));
        // Cut off while it was changed from a to b: before the server was told, and after.
        let half = with_new_password("mysql", "b", "a", &each(&[("mariadb", "m"), ("mysql", "a")]));
        let half: Vec<_> = half.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(half, [("mariadb", "m"), ("mysql", "b"), ("mysql-before", "a")]);
        let (old, new) = ([("mariadb", "m"), ("mysql", "a")], [("mariadb", "m"), ("mysql", "b")]);
        assert_eq!((find("mysql", "a", &half, "a"), find("mysql", "a", &half, "b")), (is("a", &old), is("b", &new)));
        // The other server was started first.
        let (now, saved) = find("mariadb", "a", &half, "m").unwrap();
        assert_eq!((now.as_str(), &saved), ("m", &each(&half)));
        assert_eq!((find("mysql", "m", &half, "a"), find("mysql", "m", &half, "b")), (is("a", &old), is("b", &new)));
        // Changed, but the server can still lose it: the one before stays for a while.
        let soon = |real: &str| right_password_of("mysql", "b", &each(&half), false, |p| Some(p == real));
        assert_eq!((soon("b"), soon("a"), find("mysql", "b", &half, "b")), (None, is("a", &old), is("b", &new)));
        // The same, with the settings of 3.0.
        assert_eq!(with_new_password("mysql", "b", "a", &each(&[])), each(&[("mariadb", "a"), ("mysql", "b"), ("mysql-before", "a")]));
        // Set by somebody else, or no answer: all stays, and no password is tried twice.
        assert_eq!(find("mysql", "a", &[("mysql", "b")], "theirs"), None);
        let tried = std::cell::RefCell::new(Vec::new());
        let tries = |p: &str| { tried.borrow_mut().push(p.to_string()); Some(false) };
        assert_eq!(right_password_of("mysql", "", &each(&[("mysql", "b"), ("mysql-before", "b")]), true, tries), None);
        assert_eq!(*tried.borrow(), ["", "b"]);
        assert_eq!(right_password_of("mysql", "a", &each(&[("mysql", "b")]), true, |p| (p == "a").then_some(false)), None);
        // They are read as they were written; one that is no text takes the others not away.
        assert_eq!(settings("{\"root_password\":\"a\",\"root_passwords\":{\"mysql\":\"b\",\"x\":null}}").root_passwords, each(&[("mysql", "b")]));
        assert_eq!(settings("{\"tld\":\"dev\",\"root_passwords\":[1]}").tld, "dev");
    }

    #[test]
    fn no_password_is_shown() {
        let shown = without_passwords("\u{feff}{\"tld\":\"dev\",\"root_password\":\"sEcret\",\"root_passwords\":{\"mysql\":\"\",\"mariadb\":\"sEcret\"},\"n\":1}").unwrap();
        assert!(!shown.contains("sEcret") && shown.contains("\"mysql\": \"\"") && shown.contains("\"root_password\": \"(saved)\"") && shown.contains("\"dev\""));
        assert_eq!(without_passwords("{\"root_password\":\"sEcret\""), None);
        assert!(refused("ERROR 1045 (28000): Zugriff verweigert") && !refused("ERROR 2002 (HY000): Can't connect"));
    }

    #[test]
    fn settings_or_all_defaults() {
        let s = settings("\u{feff}{\"tld\":\"dev\",\"http_port\":8080,\"default_php\":\"8.4\",\"sites_root\":\"%USERPROFILE%\\\\www 100% %NO%\",\"start_services_on_launch\":true,\"other\":1}");
        assert_eq!((s.tld.as_str(), s.http_port, s.https_port, s.default_php.as_str()), ("dev", 8080, 443, "php@8.4"));
        assert_eq!(s.sites_root, "C:\\Users\\a b\\www 100% %NO%");
        assert!(s.start_on_launch && s.default_web == "nginx");
        for bad in ["", "{", "[]", "{\"tld\":\"dev\",\"http_port\":\"80\"}", "{\"tld\":\"dev\",\"https_port\":4.5}", "{\"tld\":null}"] {
            let s = settings(bad);
            assert_eq!((s.tld.as_str(), s.http_port), ("test", 80), "{bad}");
        }
        assert_eq!(php_key(" php@8.1"), "php@8.1");
    }

    #[test]
    fn sites_of_every_kind() {
        let v = Vhost::parse("# BHServe site: a  (a.test)  php=php@8.4 server=nginx\nserver_name a.test  b.a.test _;\n  root \"C:/My Sites/a\";\nssl_certificate \"x\";", "");
        assert_eq!(v, Vhost { kind: "nginx".into(), domain: "a.test".into(), aliases: vec!["b.a.test".into()], root: "C:/My Sites/a".into(), php: "php@8.4".into(), port: 0, secure: true });
        let lost = "# BHServe site: a  (a.test)  php=- server=proxy -> 127.0.0.1:8080\nserver_name a.test;\nproxy_pass http://127.0.0.1:8080;";
        assert_eq!(Vhost::parse(lost, "").kind, "proxy");
        let v = Vhost::parse(lost, "# BHServe php=php@8.1\n  documentroot \"C:/x y\"\n");
        assert_eq!((v.kind.as_str(), v.root.as_str(), v.php.as_str()), ("apache", "C:/x y", "php@8.1"));
        assert_eq!(Vhost::parse("server { server_name x.test; }", ""), Vhost { domain: "x.test".into(), php: "php".into(), ..Default::default() });
        assert_eq!(Vhost::parse("# BHServe site: old\nroot C:/a;", "").kind, "nginx");
        assert_eq!(Vhost::parse("", "").domain, "");
    }

    #[test]
    fn app_settings_of_the_wrong_type() {
        assert!(node_site(r#"{"Name":"a","Frontend":{"Dir":"x","Port":3000},"Backend":null,"More":1}"#).is_some());
        assert!(python_site(r#"{"Port":5000,"Venv":false}"#).is_some() && python_site("{}").is_some());
        for bad in ["", "[]", r#"{"Name":1}"#, r#"{"Frontend":{"Port":"3000"}}"#, r#"{"Frontend":null}"#, r#"{"Backend":[]}"#, r#"{"Backend":{"Port":1.5}}"#] {
            assert!(node_site(bad).is_none(), "{bad}");
        }
        assert!(python_site(r#"{"Venv":"yes"}"#).is_none() && python_site(r#"{"Port":null}"#).is_none());
    }

    #[test]
    fn ours_or_not() {
        assert!(is_under(r"C:\Users\A\AppData\bin\nginx\nginx.exe", "c:/users/a/appdata/bin/nginx/"));
        assert!(is_under(r"C:\b\php\8.4\php-cgi.exe", r"\\?\C:\b\php\8.4"));
        assert!(!is_under(r"C:\bin2\x.exe", r"C:\bin") && !is_under("x", "") && !is_under(r"C:\bin", r"C:\bin"));
        assert!(started_with(100.0, 100.2) && started_with(71.0, 100.0));
        assert!(!started_with(69.0, 100.0) && !started_with(100.2, 100.0));
        assert_eq!(api_paths("/api| storage/ |a/b|../x|a b|api|"), "api|storage|a/b");
    }

    #[test]
    fn ports_and_versions() {
        assert_eq!((php_port("8.4"), php_port("7.4"), php_port("default"), php_port("99999.1")), (9184, 9174, 9100, 9100));
        assert_eq!(php_port("8.60000"), 9100);
        assert!(is_php_key("php") && is_php_key("php@8.4"));
        for bad in ["", "php@", "php@8", "php@8.4 x", "php@../x", "8.4"] {
            assert!(!is_php_key(bad), "{bad}");
        }
        assert_eq!(with_port("x -p $PORT ${PORT} $PORTS $HOME $", 30), "x -p 30 30 $PORTS $HOME $");
        assert!(newest_version("nginx-1.31.11/nginx.exe") > newest_version("nginx-1.31.2/nginx.exe"));
        assert_eq!(newest_version("a/b.c/v2"), [0; 3]);
    }

    #[test]
    fn one_of_two_database_servers() {
        let (both, all, none) = (["mariadb", "mysql"], |_: &str| true, |_: &str| false);
        assert_eq!(database_to_start(&[], "mysql", &all), None);
        assert_eq!(database_to_start(&both, "mysql\n", &all), Some("mysql"));
        assert_eq!(database_to_start(&["mysql"], "mariadb", &all), Some("mysql"));
        assert_eq!(database_to_start(&both, "", &|e| e == "mysql"), Some("mysql"), "the one with data");
        assert_eq!((database_to_start(&both, "", &all), database_to_start(&both, "", &none)), (Some("mariadb"), Some("mariadb")));
    }

    #[test]
    fn files_are_found() {
        let d = std::env::temp_dir().join(format!("bhserve-win-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        std::fs::create_dir_all(d.join("nginx/nginx-1.31/conf")).unwrap();
        std::fs::write(d.join("nginx/nginx-1.31/Nginx.exe"), "").unwrap();
        assert!(has_program(&d.join("nginx"), "nginx.exe") && !has_program(&d.join("nginx"), "httpd.exe") && !has_program(&d.join("no"), "x"));
        std::fs::create_dir_all(d.join("nginx/nginx-1.4")).unwrap();
        std::fs::write(d.join("nginx/nginx-1.4/nginx.exe"), "").unwrap();
        assert_eq!(find_program(&d.join("nginx"), "nginx.exe").unwrap(), d.join("nginx/nginx-1.31/Nginx.exe"));
        for f in ["b.conf", "A.conf.disabled", "b.conf.disabled", "c.txt"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let s: Vec<_> = sites(&d).into_iter().map(|(n, _, on)| (n, on)).collect();
        assert_eq!(s, [("A".to_string(), false), ("b".to_string(), true)]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
