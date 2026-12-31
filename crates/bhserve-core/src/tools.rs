//! The files with which phpMyAdmin and Adminer log in by themselves. Downloading the two is in get.rs and fetch.rs.

use crate::change::Change;
use crate::web_files::{index_is_ours, is_adminer, only_users_files};
use crate::{db, files};
use std::fmt::Write;
use std::io::Read;
use std::path::Path;

/// For between two single quotes in PHP.
fn php(s: &str) -> String {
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

fn put(change: &mut Change, path: &Path, text: &str, private: bool) -> Result<(), String> {
    let done = if private { change.write_private(path, text) } else { change.write(path, text) };
    done.map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// The part of Adminer's login page that says who may be logged in automatically. Missing: nobody.
fn guard(template: &str) -> String {
    let text = files::text(template).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.iter().position(|l| l.starts_with("// BH-LOCAL"));
    let to = lines.iter().position(|l| l.starts_with("// END BH-LOCAL"));
    from.zip(to).and_then(|(a, b)| lines.get(a..=b)).map(|l| l.join("\n")).unwrap_or_default()
}

/// phpMyAdmin's settings. Sign-on mode, as hosting panels do it: in "config" mode Log out could never stick.
/// Server 1 logs in as root through bhserve-signon.php; Log out goes to bhserve-logout.php, which ends that login too
/// (phpMyAdmin's own does not). Server 2 is the normal login form. False: phpMyAdmin is not installed.
///
/// Root's password is not in them, only the place where it is saved: PHP keeps the old text of a changed file for some
/// seconds, and phpMyAdmin went in circles with the old password. The key of the cookies is, and nginx shows a file in
/// this folder as text unless it is PHP: `Change` gives the half-written ones a PHP name too.
pub fn phpmyadmin(home: &Path, socket: &str, template: &str, change: &mut Change) -> Result<bool, String> {
    let dir = home.join("apps/phpmyadmin");
    if !dir.is_dir() || only_users_files(&dir) {
        return Ok(false);
    }
    let temp = dir.join("tmp");
    std::fs::create_dir_all(&temp).map_err(|e| format!("could not make {}: {e}", temp.display()))?;
    let password = db::password_file(home);
    let password = password.to_str().ok_or("BHServe's folder has a name that can't be written into phpMyAdmin's settings")?;
    let config = dir.join("config.inc.php");
    // The key of its cookies stays, or everybody who is logged in would be logged out.
    let old = files::text(&config).unwrap_or_default();
    let old = old.lines().find_map(|l| l.strip_prefix("$cfg['blowfish_secret'] = '")?.strip_suffix("';"));
    let secret = match old.filter(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))) {
        Some(s) => s.to_string(),
        None => random()?,
    };
    let temp = temp.to_str().ok_or("BHServe's folder has a name that can't be written into phpMyAdmin's settings")?;
    let (socket, temp, password, guard) = (php(socket), php(temp), php(password), guard(template));
    let values = [("SECRET", secret.as_str()), ("SOCKET", &socket), ("TEMP", &temp), ("PWFILE", &password), ("GUARD", &guard)];
    // The settings last: they send the browser to the other two.
    put(change, &dir.join("bhserve-signon.php"), &fill(include_str!("phpmyadmin/bhserve-signon.php"), &values), true)?;
    put(change, &dir.join("bhserve-logout.php"), include_str!("phpmyadmin/bhserve-logout.php"), true)?;
    put(change, &config, &fill(include_str!("phpmyadmin/config.inc.php"), &values), true)?;
    Ok(true)
}

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

/// Adminer: index.php is BHServe's login page (engine/adminer-login.php), Adminer itself is adminer.php beside it. Before
/// 2.0.1 index.php was Adminer. `postgres`: that server's line. Nothing to do if it isn't installed. An index.php that is
/// neither is a page of the user: it stays.
pub fn adminer(home: &Path, socket: &str, template: &str, postgres: &str, mongo: bool, change: &mut Change) -> Result<(), String> {
    let dir = home.join("apps/adminer");
    let (adminer, index) = (dir.join("adminer.php"), dir.join("index.php"));
    if !adminer.exists() {
        let Some(text) = files::text(&index) else { return Ok(()) };
        // Our own page in Adminer's place would open itself without end.
        if text.contains("Generated by BHServe") {
            return Err(format!("{} is missing — click Update / reinstall for Adminer", adminer.display()));
        }
        if !is_adminer(&index) {
            return Ok(());
        }
        change.rename(&index, &adminer).map_err(|e| format!("could not rename {}: {e}", index.display()))?;
    }
    let page = files::text(template).ok_or("adminer-login.php is missing from BHServe")?;
    let password = db::password_file(home);
    let (socket, password) = (php(socket), php(password.to_str().ok_or("BHServe's folder has a name that can't be written into Adminer's settings")?));
    let mongo = if mongo && dir.join("mongo.php").is_file() {
        "    'mongo' => ['title' => 'MongoDB', 'user' => '', 'server' => '127.0.0.1:27017', 'probe' => 'tcp://127.0.0.1:27017'],"
    } else {
        ""
    };
    // Only where the password is, never the password: a changed one needs no new file.
    let logins = format!(
        "<?php\n// Generated by BHServe: the logins index.php may use.\nreturn [\n    \
         'server' => ['title' => 'MariaDB / MySQL', 'user' => 'root', 'server' => ':{socket}', 'probe' => 'unix://{socket}', 'password_file' => '{password}'],\n    \
         'pgsql' => ['title' => 'PostgreSQL', {postgres}],\n{mongo}\n];\n"
    );
    put(change, &dir.join("bhserve-login.php"), &logins, false)?;
    if index_is_ours(&index) { put(change, &index, &page, false) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_never_a_name() {
        assert_eq!(fill("a @@X@@ b @@Y@@ @@Z@@", &[("X", "@@Y@@"), ("Y", "y")]), "a @@Y@@ b y Z");
        assert_eq!(php(r"a'b\"), r"a\'b\\");
    }

    #[test]
    fn every_place_is_filled() {
        for t in [include_str!("phpmyadmin/config.inc.php"), include_str!("phpmyadmin/bhserve-signon.php")] {
            for name in t.split("@@").skip(1).step_by(2) {
                assert!(["SECRET", "SOCKET", "TEMP", "PWFILE", "GUARD"].contains(&name), "{name}");
            }
        }
    }
}
