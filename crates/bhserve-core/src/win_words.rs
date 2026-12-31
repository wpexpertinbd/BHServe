//! What the Windows commands read and write as text: options, the hosts file, login pages, settings of the user's sites.
//! Texts only, so they are tested on every system.

/// `--php 8.4 --root C:\x`: the value of each name that is known, or `usual`. Without a value it is "true". What is not
/// known is left out: the app also says things that only the other systems use.
pub fn values<'a, const N: usize>(words: &[&'a str], known: [(&str, &'a str); N]) -> [&'a str; N] {
    let mut all = known.map(|(_, usual)| usual);
    let mut rest = words;
    while let Some((flag, more)) = rest.split_first() {
        rest = more;
        let Some(name) = flag.strip_prefix("--") else { continue };
        let value = more.first().copied().filter(|v| !v.starts_with("--"));
        if value.is_some() {
            rest = more.get(1..).unwrap_or_default();
        }
        if let Some(place) = known.iter().position(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|i| all.get_mut(i)) {
            *place = value.unwrap_or("true");
        }
    }
    all
}

/// Is there a line of ours for exactly this name? (adminer.test is not myadminer.test.)
pub fn is_mapped(hosts: &str, name: &str) -> bool {
    hosts.lines().filter(|l| l.contains("# BHServe")).any(|l| l.split('#').next().unwrap_or_default().split_whitespace().any(|w| w == name))
}

/// `site rm shop …`: what is deleted with the site. The two others are what the user was shown and agreed to.
#[derive(Debug, Default, PartialEq)]
pub struct Removal<'a> {
    pub all: bool,
    pub folder: Option<&'a str>,
    pub database: Option<&'a str>,
}
impl<'a> Removal<'a> {
    /// Read strictly: a misspelled option must not become a wider deletion.
    pub fn read(words: &[&'a str]) -> Result<Removal<'a>, String> {
        let mut r = Removal::default();
        let mut words = words.iter().copied();
        while let Some(word) = words.next() {
            let mut value = || words.next().filter(|v| !v.starts_with("--")).map(Some).ok_or_else(|| format!("{word} needs a value — nothing was deleted"));
            match word {
                "--purge" | "--delete-files" | "--all" => r.all = true,
                "--expect-path" => r.folder = value()?,
                "--expect-db" => r.database = value()?,
                _ => return Err(format!("unknown option '{word}' — nothing was deleted")),
            }
        }
        if !r.all && (r.folder.is_some() || r.database.is_some()) {
            return Err("--expect-path and --expect-db only go with --purge — nothing was deleted".into());
        }
        Ok(r)
    }
}

/// What goes to the backend: `api|storage`. The older `--api` took one path ("/api"), and Git Bash turned that into
/// C:/Program Files/Git/api.
pub fn backend_paths(new: &str, old: &str) -> Result<String, String> {
    let given = match (new, old) {
        ("", old) if old.contains([':', ' ']) => "api",
        ("", old) => old,
        (new, _) => new,
    };
    let good = |p: &str| !p.contains("..") && p.split('/').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')));
    let mut all: Vec<&str> = Vec::new();
    for path in given.split('|').map(|p| p.trim().trim_matches('/')).filter(|p| !p.is_empty()) {
        if !good(path) {
            return Err(format!("invalid API path '{path}' (words separated by |, for example api|storage)"));
        }
        if !all.contains(&path) {
            all.push(path);
        }
    }
    Ok(if all.is_empty() { "api".into() } else { all.join("|") })
}

/// `localhost` as the address of the database, in WordPress, OpenCart and Laravel: Windows tries IPv6 first, where nothing
/// answers, and every page waits for that. The letters of the file can be in any encoding. None: nothing to change.
/// `file`: its name in small letters.
pub fn local_database(file: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    // One character for each byte, and back again: nothing else in the file changes.
    let text: String = bytes.iter().map(|b| char::from(*b)).collect();
    let new = match file {
        "wp-config.php" => defined(&text, "'DB_HOST'"),
        "config.php" => defined(&text, "'DB_HOSTNAME'"),
        ".env" => text.split_inclusive('\n').map(env_line).collect(),
        _ => return None,
    };
    (new != text).then(|| new.chars().filter_map(|c| u8::try_from(c).ok()).collect())
}
fn defined(text: &str, name: &str) -> String {
    let mut parts = text.split("define(");
    let mut new = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let value = part.trim_ascii_start().strip_prefix(name).and_then(|p| p.trim_ascii_start().strip_prefix(',')).map(str::trim_ascii_start);
        let rest = value.and_then(|v| v.strip_prefix("'localhost'"));
        new.push_str("define(");
        match rest {
            None => new.push_str(part),
            Some(rest) => {
                let before = part.len() - rest.len() - "'localhost'".len();
                new.push_str(part.get(..before).unwrap_or_default());
                new.push_str("'127.0.0.1'");
                new.push_str(rest);
            }
        }
    }
    new
}
fn env_line(line: &str) -> String {
    let same = || line.to_string();
    // An editor's mark can stand before the first one.
    let is_host = |k: &str| k.trim_start_matches("\u{ef}\u{bb}\u{bf}").trim_ascii() == "DB_HOST";
    let Some((key, value)) = line.split_once('=').filter(|(k, _)| is_host(k)) else { return same() };
    let Some(rest) = value.trim_ascii_start().strip_prefix("localhost") else { return same() };
    if !rest.trim_ascii().is_empty() && !(rest.starts_with([' ', '\t']) && rest.trim_ascii_start().starts_with('#')) {
        return same();
    }
    let space = value.get(..value.len() - value.trim_ascii_start().len()).unwrap_or_default();
    format!("{key}={space}127.0.0.1{rest}")
}

/// The logins that Adminer's first page (engine/adminer-login.php) offers. Only the path of the settings file is in it,
/// never the password. `mongo`: also MongoDB.
pub fn adminer_logins(settings: &str, mongo: bool) -> String {
    let settings = settings.replace('\\', "/").replace('\'', "\\'");
    let mongo = if mongo { "    'mongo' => ['title' => 'MongoDB', 'user' => '', 'server' => '127.0.0.1:27017', 'probe' => 'tcp://127.0.0.1:27017']," } else { "" };
    format!(
        "<?php
// Generated by BHServe: the logins index.php may use.
return [
    'server' => ['title' => 'MariaDB / MySQL', 'user' => 'root', 'server' => '127.0.0.1', 'probe' => 'tcp://127.0.0.1:3306', 'password_file' => '{settings}', 'password_key' => 'root_password'],
    'pgsql' => ['title' => 'PostgreSQL', 'user' => 'postgres', 'server' => '127.0.0.1', 'probe' => 'tcp://127.0.0.1:5432'],
{mongo}
];
"
    )
}

/// The versions in fnm's list (`* v22.1.0 default`), and which one is the default.
pub fn node_versions(list: &str) -> Vec<(String, bool)> {
    let version = |w: &&str| w.strip_prefix('v').is_some_and(|n| n.split('.').count() == 3 && n.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())));
    list.lines().filter_map(|l| Some((l.split_whitespace().find(version)?.to_string(), l.contains("default")))).collect()
}
/// `22`, `v22.1.0`, `lts/*`.
pub fn is_node_version(v: &str) -> bool {
    !v.is_empty() && !v.starts_with('-') && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/' | b'*' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let read = |w: &[&'static str]| values(w, [("php", ""), ("https", "keep"), ("root", "")]);
        assert_eq!(read(&["--PHP", "8.4", "--https", "--root", r"C:\my sites"]), ["8.4", "true", r"C:\my sites"]);
        assert_eq!(read(&["more", "--python", "3.13", "--root", "x"]), ["", "keep", "x"]);
        assert_eq!(read(&[]), ["", "keep", ""]);
        let paths = |new, old| backend_paths(new, old).unwrap_or_default();
        assert_eq!([paths("", "C:/Program Files/Git/api"), paths("", "/v1"), paths("a|/b/c/| a", "api"), paths("|", "")], ["api", "v1", "a|b/c", "api"]);
        assert!(["a b", "../x", "a|b;c", "a//b"].iter().all(|p| backend_paths(p, "").is_err()));
    }
    #[test]
    fn what_is_deleted_with_a_site() {
        let read = |w: &[&'static str]| Removal::read(w);
        assert_eq!(read(&[]), Ok(Removal::default()));
        assert_eq!(read(&["--purge", "--expect-path", r"C:\x", "--expect-db", ""]), Ok(Removal { all: true, folder: Some(r"C:\x"), database: Some("") }));
        for bad in [&["--purge", "--expect-path"][..], &["--expect-db", "x"], &["--force"], &["--purge", "more"]] {
            assert!(read(bad).is_err_and(|e| e.contains("nothing was deleted")), "{bad:?}");
        }
    }
    #[test]
    fn names_in_the_hosts_file() {
        let hosts = "127.0.0.1 localhost\r\n127.0.0.1\tmyadminer.test www.shop.test # BHServe\r\n127.0.0.1 own.test # mine\r\n#127.0.0.1 off.test # BHServe\r\n";
        assert!(is_mapped(hosts, "myadminer.test") && is_mapped(hosts, "www.shop.test"));
        assert!(!is_mapped(hosts, "adminer.test") && !is_mapped(hosts, "shop.test") && !is_mapped(hosts, "own.test") && !is_mapped(hosts, "off.test"));
    }
    #[test]
    fn slow_database_addresses() {
        let new = |file, text: &str| local_database(file, text.as_bytes()).map(|b| String::from_utf8_lossy(&b).into_owned());
        let wp = "define('DB_NAME', 'x');\ndefine( 'DB_HOST' , 'localhost' );\ndefine('DB_HOSTNAME','localhost');";
        assert_eq!(new("wp-config.php", wp).as_deref(), Some("define('DB_NAME', 'x');\ndefine( 'DB_HOST' , '127.0.0.1' );\ndefine('DB_HOSTNAME','localhost');"));
        assert_eq!(new("config.php", "define('DB_HOSTNAME', 'localhost'); // ä").as_deref(), Some("define('DB_HOSTNAME', '127.0.0.1'); // ä"));
        for other in ["define('DB_HOST', 'localhost:3307');", "define('DB_HOST', '127.0.0.1');", "define(", "x('DB_HOST', 'localhost')"] {
            assert_eq!(new("wp-config.php", other), None, "{other}");
        }
        let env = "APP=1\r\nDB_HOST=localhost\r\n DB_HOST = localhost  # here\nDB_HOST=localhost";
        assert_eq!(new(".env", env).as_deref(), Some("APP=1\r\nDB_HOST=127.0.0.1\r\n DB_HOST = 127.0.0.1  # here\nDB_HOST=127.0.0.1"));
        for other in ["DB_HOST=localhost.lan", "#DB_HOST=localhost", "OTHER_DB_HOST=localhost", "DB_HOST=\"localhost\""] {
            assert_eq!(new(".env", other), None, "{other}");
        }
        assert_eq!(new(".env", "\u{feff}DB_HOST=localhost\nA=1").as_deref(), Some("\u{feff}DB_HOST=127.0.0.1\nA=1"));
        // Not UTF-8: the other letters stay the bytes they were.
        assert_eq!(local_database(".env", b"N=\xe9\nDB_HOST=localhost").as_deref(), Some(&b"N=\xe9\nDB_HOST=127.0.0.1"[..]));
        assert_eq!(new("other.php", wp), None);
    }
    #[test]
    fn logins_and_versions() {
        let text = adminer_logins(r"C:\Users\O'Neil\bhserve.json", true);
        assert!(text.contains(r"'password_file' => 'C:/Users/O\'Neil/bhserve.json'") && text.contains("'mongo'"));
        assert!(adminer_logins("x", false).ends_with("5432'],\n\n];\n"));
        let list = "* v22.1.0 default, lts\n* v20.11.1\n* system";
        assert_eq!(node_versions(list), [("v22.1.0".to_string(), true), ("v20.11.1".to_string(), false)]);
        assert!(["22", "v22.1.0", "lts/*", "lts-latest"].iter().all(|v| is_node_version(v)));
        assert!(["", "--x", "22 & calc", "a\"b"].iter().all(|v| !is_node_version(v)));
    }
}
