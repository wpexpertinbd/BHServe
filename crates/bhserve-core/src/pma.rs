//! phpMyAdmin's settings, and the two pages with which it logs in by itself and really logs out. The same on all three
//! systems; what differs is where the database answers and where root's password is saved.

use crate::change::Change;
use crate::files;
use std::io::Result as Io;
use std::path::Path;

const CONFIG: &str = "config.inc.php";

/// Where the database is, and where the password is read at every login.
pub struct Login<'a> {
    pub place: Place<'a>,
    pub password: &'a Path,
    /// A JSON file (Windows): the name of the password in it. Empty: the whole file is the password.
    pub key: &'a str,
}
pub enum Place<'a> {
    #[cfg_attr(windows, allow(dead_code))]
    Socket(&'a str),
    #[cfg_attr(not(windows), allow(dead_code))]
    Port(&'a str),
}

/// Whose settings are in the folder?
#[derive(PartialEq, Debug)]
pub enum Settings {
    Missing,
    /// BHServe's, with the automatic login.
    Ours,
    /// What BHServe wrote on Windows up to 3.0.2: always the login form.
    Form,
    Users,
}

/// For between two single quotes in PHP.
pub fn php(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Puts the values in place of their @@NAMES@@. Once: a value that looks like a name stays what it is.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let part = |(i, part)| match values.iter().find(|(name, _)| i % 2 == 1 && *name == part) {
        Some((_, value)) => *value,
        None => part,
    };
    template.split("@@").enumerate().map(part).collect()
}

/// The part of Adminer's login page that says who may be logged in automatically. Missing: nobody.
fn guard(adminer: &str) -> String {
    let lines: Vec<&str> = adminer.lines().collect();
    let from = lines.iter().position(|l| l.starts_with("// BH-LOCAL"));
    let to = lines.iter().position(|l| l.starts_with("// END BH-LOCAL"));
    from.zip(to).and_then(|(a, b)| lines.get(a..=b)).map(|l| l.join("\n")).unwrap_or_default()
}

fn put(change: &mut Change, path: &Path, text: &str) -> Result<(), String> {
    #[cfg(unix)]
    let done: Io<()> = change.write_private(path, text);
    #[cfg(windows)]
    let done: Io<()> = change.write(path, text);
    done.map_err(|e| format!("could not write {}: {e}", path.display()))
}
fn named(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| "BHServe's folder has a name that can't be written into phpMyAdmin's settings".into())
}

/// The two pages. `adminer`: the text of Adminer's login page, for its check of who asks.
///
/// Root's password is not in them, only the place where it is saved: PHP keeps the old text of a changed file for some
/// seconds, and phpMyAdmin went in circles with the old password.
pub fn pages(dir: &Path, login: &Login, adminer: &str, change: &mut Change) -> Result<(), String> {
    let (file, key, guard) = (php(named(login.password)?), php(login.key), guard(adminer));
    let text = fill(include_str!("phpmyadmin/bhserve-signon.php"), &[("PWFILE", &file), ("PWKEY", &key), ("GUARD", &guard)]);
    put(change, &dir.join("bhserve-signon.php"), &text)?;
    put(change, &dir.join("bhserve-logout.php"), include_str!("phpmyadmin/bhserve-logout.php"))
}
#[cfg(unix)]
pub fn pages_are_there(dir: &Path) -> bool {
    // Both, as this version writes them.
    let page = files::text(dir.join("bhserve-signon.php")).unwrap_or_default();
    dir.join("bhserve-logout.php").is_file() && ["END BH-LOCAL", "SERVER_SOFTWARE", "bhsWrong"].iter().all(|t| page.contains(t))
}

/// The settings and the two pages. Sign-on mode, as hosting panels do it: in "config" mode Log out could never stick.
/// Server 1 logs in as root through bhserve-signon.php; Log out goes to bhserve-logout.php, which ends that login too
/// (phpMyAdmin's own does not). Server 2 is the normal login form.
///
/// The key of the cookies is in them, and nginx shows a file in this folder as text unless it is PHP: `Change` gives the
/// half-written ones a PHP name too.
pub fn write(dir: &Path, login: &Login, adminer: &str, random: impl FnOnce() -> Result<String, String>, change: &mut Change) -> Result<(), String> {
    let temp = dir.join("tmp");
    std::fs::create_dir_all(&temp).map_err(|e| format!("could not make {}: {e}", temp.display()))?;
    let config = dir.join(CONFIG);
    // The key of its cookies stays, or everybody who is logged in would be logged out.
    let old = files::text(&config).unwrap_or_default();
    let old = old.lines().find_map(|l| l.strip_prefix("$cfg['blowfish_secret'] = '")?.strip_suffix("';"));
    let secret = match old.filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
        Some(s) => s.to_string(),
        None => random()?,
    };
    let server = match login.place {
        Place::Socket(s) => format!("$cfg['Servers'][$i]['host']           = 'localhost';\n$cfg['Servers'][$i]['socket']         = '{}';", php(s)),
        Place::Port(p) => format!("$cfg['Servers'][$i]['host']           = '127.0.0.1';\n$cfg['Servers'][$i]['port']           = '{p}';"),
    };
    let text = fill(include_str!("phpmyadmin/config.inc.php"), &[("SECRET", &secret), ("SERVER", &server), ("TEMP", &php(named(&temp)?))]);
    // The settings last: they send the browser to the other two.
    pages(dir, login, adminer, change)?;
    put(change, &config, &text)
}

pub fn settings(dir: &Path) -> Settings {
    let file = dir.join(CONFIG);
    if !file.exists() {
        return Settings::Missing;
    }
    let text = files::text(&file).unwrap_or_default();
    // Also when the user has changed something in them.
    if text.contains("['auth_type']      = 'signon'") {
        return Settings::Ours;
    }
    const LINES: [&str; 7] = [
        "<?php", "$i = 0; $i++;", "$cfg['Servers'][$i]['host'] = '127.0.0.1';", "$cfg['Servers'][$i]['port'] = '3306';",
        "$cfg['Servers'][$i]['auth_type'] = 'cookie';", "$cfg['Servers'][$i]['AllowNoPassword'] = true;", "$cfg['Servers'][$i]['AllowNoPassword'] = false;",
    ];
    let secret = |l: &str| l.strip_prefix("$cfg['blowfish_secret'] = '").and_then(|l| l.strip_suffix("';")).is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    if lines.peek().is_some() && lines.all(|l| LINES.contains(&l) || secret(l)) { Settings::Form } else { Settings::Users }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ADMINER: &str = include_str!("../../../engine/adminer-login.php");

    #[test]
    fn a_value_is_never_a_name() {
        assert_eq!(fill("a @@X@@ b @@Y@@ @@Z@@", &[("X", "@@Y@@"), ("Y", "y")]), "a @@Y@@ b y Z");
        assert_eq!(php(r"a'b\"), r"a\'b\\");
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bhserve pma {name} {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn read(dir: &Path, file: &str) -> String {
        std::fs::read_to_string(dir.join(file)).unwrap()
    }
    fn made(dir: &Path, place: Place, key: &str) {
        let mut change = Change::default();
        write(dir, &Login { place, password: Path::new("/a'b/c.json"), key }, ADMINER, || Ok("0123456789abcdef0123456789ABCDEF".into()), &mut change).unwrap();
        change.keep();
    }

    #[test]
    fn the_login_form_of_older_versions_gives_way_and_the_users_settings_stay() {
        let dir = folder("whose");
        assert_eq!(settings(&dir), Settings::Missing);
        let form = "<?php\n$cfg['blowfish_secret'] = 'AAAABBBBCCCCDDDDEEEEFFFF00001111';\n$i = 0; $i++;\n$cfg['Servers'][$i]['host'] = '127.0.0.1';\n\
                    $cfg['Servers'][$i]['port'] = '3306';\n$cfg['Servers'][$i]['auth_type'] = 'cookie';\n$cfg['Servers'][$i]['AllowNoPassword'] = false;\n";
        for (text, whose) in [(form.to_string(), Settings::Form), (form.replace('\n', "\r\n"), Settings::Form), (format!("{form}$cfg['MaxRows'] = 100;\n"), Settings::Users), (String::new(), Settings::Users)] {
            std::fs::write(dir.join(CONFIG), &text).unwrap();
            assert_eq!(settings(&dir), whose, "{text}");
        }
        std::fs::write(dir.join(CONFIG), form).unwrap();
        made(&dir, Place::Port("3306"), "root_password");
        assert_eq!(settings(&dir), Settings::Ours);
        #[cfg(unix)]
        assert!(pages_are_there(&dir));
        let config = read(&dir, CONFIG);
        assert!(config.contains("'AAAABBBBCCCCDDDDEEEEFFFF00001111'"), "the cookies' key stays");
        assert_eq!(config.matches("['port']           = '3306'").count(), 2);
        assert!(!config.contains("socket") && !config.contains("@@"));
        let page = read(&dir, "bhserve-signon.php");
        assert!(page.contains(r"'/a\'b/c.json'") && page.contains("'root_password'") && page.contains("$bhsLocal = in_array(") && !page.contains("@@"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_socket_where_there_is_one() {
        let dir = folder("socket");
        made(&dir, Place::Socket("/tmp/my'sql.sock"), "");
        let config = read(&dir, CONFIG);
        assert!(config.matches(r"['socket']         = '/tmp/my\'sql.sock'").count() == 2 && config.contains("0123456789abcdef0123456789ABCDEF"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nobody_is_let_in_without_the_check() {
        assert_eq!(guard("<?php\n// BH-LOCAL\nno end"), "");
        assert!(guard(ADMINER).ends_with("// END BH-LOCAL (phpMyAdmin's copy ends here)") || guard(ADMINER).ends_with("// END BH-LOCAL"));
    }
}
