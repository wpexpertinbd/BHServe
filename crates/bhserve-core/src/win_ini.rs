//! php.ini on Windows: when a PHP is installed or updated, and what every start adds to it (folders, certificates), and
//! the ionCube line. Lines that are no valid text (a path in an old code page) stay as they are: the text functions here
//! work on a [`raw`] text, one character for every byte.

use crate::extensions::NEEDED;

/// BHServe's own values are written once and marked. From then on the file belongs to the user.
pub const MARKER: &str = "; BHServe defaults applied - this file is yours now, BHServe keeps your changes";

const DEFAULTS: [(&str, &str); 18] = [
    ("upload_max_filesize", "2048M"),
    ("post_max_size", "2048M"),
    ("memory_limit", "1024M"),
    ("max_execution_time", "600"),
    ("max_input_time", "600"),
    ("max_file_uploads", "50"),
    // With PHP's 1000, phpMyAdmin's page for a database of 400 tables is cut off without a word.
    ("max_input_vars", "10000"),
    // Apache runs PHP as CGI: a warning at the start would come before the headers, and every page would be an error 500.
    ("display_startup_errors", "Off"),
    // Asking for a file's details is slow on Windows, and WordPress has hundreds.
    ("realpath_cache_size", "4096k"),
    ("realpath_cache_ttl", "600"),
    ("opcache.enable", "1"),
    ("opcache.enable_cli", "0"),
    ("opcache.memory_consumption", "256"),
    ("opcache.interned_strings_buffer", "16"),
    ("opcache.max_accelerated_files", "20000"),
    ("opcache.validate_timestamps", "1"),
    ("opcache.revalidate_freq", "2"),
    // On Windows it ends PHP's workers in the middle of a page (seen with PHP 8.4 and Filament).
    ("opcache.jit", "disable"),
];
const JIT_BUFFER: (&str, &str) = ("opcache.jit_buffer_size", "0");

const BLANK: [char; 2] = [' ', '\t'];

pub fn raw(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}
pub fn bytes(raw: &str) -> Vec<u8> {
    raw.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect()
}
fn path_of(raw: &str) -> String {
    String::from_utf8_lossy(&bytes(raw)).into_owned()
}

/// `;key = value`: is it switched off, the key, and all behind the `=`.
fn setting(line: &str) -> Option<(bool, &str, &str)> {
    let line = line.trim_end_matches(['\r', '\n']).trim_start_matches(BLANK);
    let on = line.strip_prefix(';');
    let (key, value) = on.unwrap_or(line).trim_start_matches(BLANK).split_once('=')?;
    let key = key.trim_end_matches(BLANK);
    (!key.is_empty() && !key.contains(BLANK)).then_some((on.is_some(), key, value))
}
fn plain(value: &str) -> &str {
    // Behind a `;` is a comment, but not in a "C:/a;b".
    if let Some((inside, _)) = value.trim_start_matches(BLANK).strip_prefix('"').and_then(|v| v.split_once('"')) {
        return inside.trim_matches(BLANK);
    }
    value.split(';').next().unwrap_or_default().trim_matches(BLANK).trim_matches('"').trim_matches(BLANK)
}
/// The value PHP uses: the last line that is on.
fn get<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter_map(setting).rfind(|(off, k, _)| !off && *k == key).map(|(_, _, v)| plain(v))
}
fn end_of(line: &str) -> &str {
    line.strip_prefix(line.trim_end_matches(['\r', '\n'])).unwrap_or_default()
}
fn each_line(text: &str, mut change: impl FnMut(&str) -> Option<String>) -> String {
    text.split_inclusive('\n').map(|l| change(l).map_or_else(|| l.to_string(), |new| new + end_of(l))).collect()
}
fn add_line(text: &str, line: &str) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let text = text.trim_end_matches([' ', '\t', '\r', '\n']);
    format!("{text}{}{line}{end}", if text.is_empty() { "" } else { end })
}
/// In every line of the key, also those that are off: php.ini often has a key twice, and PHP uses the last one.
fn set(text: &str, key: &str, value: &str) -> String {
    let mut there = false;
    let new = each_line(text, |l| {
        setting(l).filter(|(_, k, _)| *k == key).map(|_| {
            there = true;
            format!("{key} = {value}")
        })
    });
    if there { new } else { add_line(text, &format!("{key} = {value}")) }
}
fn is_opcache(value: &str) -> bool {
    let v = value.trim_start_matches(BLANK);
    let v = v.strip_prefix('"').unwrap_or(v);
    v.strip_prefix("php_").unwrap_or(v).starts_with("opcache")
}

fn opcache_line(line: &str, want_off: bool) -> bool {
    setting(line).is_some_and(|(off, k, v)| off == want_off && k == "zend_extension" && is_opcache(v))
}
/// Is there a line that switches it on? (`opcache` too)
pub fn is_on(text: &str, name: &str) -> bool {
    if name == "opcache" { text.lines().any(|l| opcache_line(l, false)) } else { has_extension(text, name) }
}

/// Off in the file PHP brings: every page would be compiled again each time. A comment behind it stays.
fn with_opcache(text: &str) -> String {
    if is_on(text, "opcache") {
        return text.to_string();
    }
    let mut done = false;
    let new = each_line(text, |l| {
        let (_, _, value) = setting(l).filter(|_| !done && opcache_line(l, true))?;
        done = true;
        Some(value.split_once(';').map_or_else(|| "zend_extension=opcache".into(), |(_, why)| format!("zend_extension=opcache ;{why}")))
    });
    if done { new } else { add_line(text, "zend_extension=opcache") }
}

/// Bring the php.ini of a build up to date. `has`: is there an extension with this name? `folders`: for sessions, uploads
/// and temporary files. `certificates`: the file with them, when there is one.
pub fn prepared(text: &str, has: &dyn Fn(&str) -> bool, folders: &[(&str, String)], certificates: Option<&str>, exists: &dyn Fn(&str) -> bool) -> String {
    let mut text = text.to_string();
    if !text.contains(MARKER) {
        let all = || DEFAULTS.iter().chain([&JIT_BUFFER]);
        // Up to 2.0.2 every start wrote all of them again: a file that has most of them was set up already, and what is
        // different in it is the user's.
        let before = all().filter(|(k, v)| get(&text, k) == Some(v)).count() >= all().count() / 2;
        for (key, value) in all() {
            if !before || get(&text, key).is_none() {
                text = set(&text, key, value);
            }
        }
        if has("opcache") {
            text = with_opcache(&text);
        }
        // PHP has PostgreSQL with it, but it was off in what BHServe installed before 2.0.1.
        for name in ["pgsql", "pdo_pgsql"] {
            if has(name) {
                text = each_line(&text, |l| (l.trim_end_matches(['\r', '\n']) == format!(";extension={name}")).then(|| format!("extension={name}")));
            }
        }
        text = add_line(&text, MARKER);
    }
    // Since 8.5 it is a part of PHP and no file: the line would be a complaint at every start.
    if !has("opcache") {
        text = each_line(&text, |l| {
            let (off, key, value) = setting(l)?;
            (!off && key == "zend_extension" && is_opcache(value)).then(|| format!(";{}", l.trim_end_matches(['\r', '\n'])))
        });
    }
    // Filled in when there is none, or one that is not there (another computer, a Linux /tmp).
    let certificates = certificates.map(|c| ["curl.cainfo", "openssl.cafile"].map(|k| (k, c.to_string()))).into_iter().flatten();
    for (key, path) in folders.iter().cloned().chain(certificates) {
        let bad = get(&text, key).is_none_or(|v| v.is_empty() || (is_path(v) && String::from_utf8(bytes(v)).is_ok_and(|p| !exists(&p))));
        if bad {
            text = set(&text, key, &format!("\"{}\"", raw(path.replace('\\', "/").as_bytes())));
        }
    }
    text
}
/// `C:\x`, `C:/x`, `/tmp`, but not `tcp://127.0.0.1:6379`.
fn is_path(v: &str) -> bool {
    let mut c = v.chars();
    let start = |c: Option<char>| matches!(c, Some('/' | '\\'));
    let drive = c.next().is_some_and(|d| d.is_ascii_alphabetic()) && c.next() == Some(':') && start(c.next());
    (drive || start(v.chars().next())) && !v.contains("://")
}

/// The files the ionCube lines name.
pub fn loaders(text: &str) -> Vec<String> {
    let on = text.lines().filter_map(setting).filter(|(off, k, v)| !off && k.eq_ignore_ascii_case("zend_extension") && plain(v).to_ascii_lowercase().contains("ioncube"));
    on.map(|(_, _, v)| path_of(plain(v))).collect()
}
/// The loader has to come before OPcache, or it refuses to work. So its line goes into PHP's own file: a file in `conf.d`
/// is always read after it.
pub fn with_loader(text: &str, loader: &str) -> String {
    let value = |l: &str| setting(l).filter(|(off, k, _)| !off && k.eq_ignore_ascii_case("zend_extension")).map(|(_, _, v)| plain(v).to_ascii_lowercase());
    let mut lines: Vec<&str> = text.split_inclusive('\n').filter(|l| value(l).is_none_or(|v| !v.contains("ioncube_loader"))).collect();
    let at = lines.iter().position(|l| value(l).is_some_and(|v| v.contains("opcache"))).unwrap_or(0);
    let line = format!("zend_extension=\"{}\"{}", raw(loader.replace('\\', "/").as_bytes()), if text.contains("\r\n") { "\r\n" } else { "\n" });
    lines.insert(at, &line);
    lines.concat()
}
/// Switched on, however it is written: `extension=mongodb`, `extension = "C:/x/ext/php_mongodb.dll" ; mine`.
pub fn has_extension(text: &str, name: &str) -> bool {
    text.lines().filter_map(setting).filter(|(off, k, _)| !off && k.eq_ignore_ascii_case("extension")).any(|(_, _, v)| {
        let file = plain(v).rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
        let file = file.strip_prefix("php_").unwrap_or(&file);
        file.strip_suffix(".dll").unwrap_or(file) == name
    })
}
pub fn with_extension(text: &str, name: &str) -> String {
    add_line(text, &format!("extension={name}"))
}
/// What sites need (`extensions.rs`), when this PHP has a file of it and it is off.
pub fn with_needed(text: &str, has: &dyn Fn(&str) -> bool) -> String {
    let mut new = text.to_string();
    // Without this line PHP looks in C:\php\ext.
    if get(text, "extension_dir").is_none() {
        new = add_line(&new, "extension_dir = \"ext\"");
    }
    for name in NEEDED {
        if !has(name) || has_extension(&new, name) {
            continue;
        }
        let mut done = false;
        new = each_line(&new, |l| if done { None } else { extension_line(l, ";", name).inspect(|_| done = true) });
        if !done {
            new = with_extension(&new, name);
        }
    }
    if has("opcache") { with_opcache(&new) } else { new }
}
/// Off again, one that PHP could not load. Only the line that was written for it.
pub fn without_extension(text: &str, name: &str) -> String {
    each_line(text, |l| extension_line(l, if name == "opcache" { "zend_" } else { "" }, name).map(|_| format!(";{}", l.trim_end_matches(['\r', '\n']))))
}
/// `before` + `extension=name`, as PHP's own file has it, also with a comment behind it: without `before`.
fn extension_line(line: &str, before: &str, name: &str) -> Option<String> {
    let line = line.trim_end_matches(['\r', '\n']).strip_prefix(before)?;
    let rest = line.strip_prefix("extension=")?.strip_prefix(name)?;
    (rest.is_empty() || rest.starts_with([' ', '\t', ';'])).then(|| line.to_string())
}

/// The file a new PHP brings, with the extensions sites usually need.
pub fn first(development: &str) -> String {
    let text = development.replace(";extension_dir = \"ext\"", "extension_dir = \"ext\"");
    each_line(&text, |l| NEEDED.iter().find_map(|name| extension_line(l, ";", name)))
}

/// The user's php.ini for a new build of the same version: an extension the new build does not have is switched off,
/// because PHP would complain about it on every start.
pub fn for_new_build(text: &[u8], has: &dyn Fn(&str) -> bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for line in text.split_inclusive(|b| *b == b'\n') {
        let missing = std::str::from_utf8(line).ok().and_then(extension).is_some_and(|name| !has(name));
        if missing {
            let blank = line.iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
            let (before, rest) = line.split_at(blank);
            out.extend_from_slice(before);
            out.push(b';');
            out.extend_from_slice(rest);
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

/// `extension=curl`, `zend_extension = "php_opcache.dll" ; why` → the name. A path is somebody's own file.
fn extension(line: &str) -> Option<&str> {
    let blank = [' ', '\t'];
    let line = line.trim_end_matches(['\r', '\n']).trim_start_matches(blank);
    let rest = line.strip_prefix("zend_").unwrap_or(line).strip_prefix("extension")?.trim_start_matches(blank).strip_prefix('=')?.trim_start_matches(blank);
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.').unwrap_or(rest.len());
    let (name, rest) = (rest.get(..end)?, rest.get(end..)?);
    let rest = rest.strip_prefix('"').unwrap_or(rest).trim_start_matches(blank);
    if name.is_empty() || !(rest.is_empty() || rest.starts_with(';')) {
        return None;
    }
    let ends = name.len().checked_sub(4).filter(|n| name.get(*n..).is_some_and(|e| e.eq_ignore_ascii_case(".dll")));
    let name = ends.and_then(|n| name.get(..n)).unwrap_or(name);
    Some(name.get(..4).filter(|p| p.eq_ignore_ascii_case("php_")).and_then(|_| name.get(4..)).unwrap_or(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file() {
        let t = first(";extension_dir = \"ext\"\r\n;extension=curl\r\n;extension=ldap\r\n;extension=pdo_pgsql\r\n");
        assert_eq!(t, "extension_dir = \"ext\"\r\nextension=curl\r\n;extension=ldap\r\nextension=pdo_pgsql\r\n");
    }

    fn prepare(text: &str, has: &[&str], there: bool) -> String {
        let folders = [("session.save_path", r"C:\Users\Jo Dö\tmp".to_string())];
        prepared(text, &|n| has.contains(&n), &folders, Some(r"C:\ca.pem"), &|_| there)
    }

    #[test]
    fn the_first_start_and_the_next_ones() {
        let new = "memory_limit = 128M\r\n;zend_extension=opcache\r\n;extension=pgsql\r\n; max_input_vars = 1000\r\n;curl.cainfo =\r\n";
        let t = prepare(new, &["opcache", "pgsql"], true);
        for line in ["memory_limit = 1024M", "zend_extension=opcache", "extension=pgsql", "max_input_vars = 10000", "curl.cainfo = \"C:/ca.pem\"", "opcache.jit_buffer_size = 0", MARKER] {
            assert_eq!(t.lines().filter(|l| *l == line).count(), 1, "{line}\n{t}");
        }
        assert!(t.contains(&raw("session.save_path = \"C:/Users/Jo Dö/tmp\"".as_bytes())) && !t.replace("\r\n", "").contains('\n'));
        let mine = t.replace("1024M", "3G");
        assert_eq!(prepare(&mine, &["opcache", "pgsql"], true), mine);
        // Set up by a version without the mark, and changed by the user.
        let old = mine.replace(MARKER, "");
        assert_eq!(get(&prepare(&old, &["opcache"], true), "memory_limit"), Some("3G"));
    }

    #[test]
    fn lines_that_would_be_an_error() {
        assert!(prepare("zend_extension=opcache\n  zend_extension = \"php_opcache.dll\"\n", &[], true).starts_with(";zend_extension=opcache\n;  zend_extension = \"php"));
        let t = prepare("session.save_path = \"/tmp\"\nopenssl.cafile = tcp://x\n", &[], false);
        assert_eq!(get(&t, "openssl.cafile"), Some("tcp://x"));
        assert!(get(&t, "session.save_path").is_some_and(|v| v.starts_with("C:/Users")));
        let odd = raw(b"error_log = \"C:/Jos\xe9.log\"\n");
        assert!(bytes(&prepare(&odd, &[], true)).starts_with(b"error_log = \"C:/Jos\xe9.log\"\n"));
    }

    #[test]
    fn the_ioncube_line() {
        let old = "a = 1\r\nzend_extension = \"C:/old/ioncube_loader_win_8.4.dll\"\r\n;zend_extension=opcache\r\nzend_extension=opcache\r\n";
        let new = with_loader(old, r"C:\b c\ioncube_loader_win_8.4.dll");
        assert_eq!(new, "a = 1\r\n;zend_extension=opcache\r\nzend_extension=\"C:/b c/ioncube_loader_win_8.4.dll\"\r\nzend_extension=opcache\r\n");
        assert_eq!(loaders(&new), ["C:/b c/ioncube_loader_win_8.4.dll"]);
        assert_eq!(with_loader("x = 1", "C:/ioncube_loader.dll"), "zend_extension=\"C:/ioncube_loader.dll\"\nx = 1");
        assert!(has_extension(&with_extension("a = 1\r\n", "mongodb"), "mongodb") && !has_extension(";extension=mongodb\n", "mongodb"));
    }

    #[test]
    fn only_what_is_missing_goes_off() {
        let has = |n: &str| ["curl", "opcache", "GD"].contains(&n);
        let old = "extension=curl\r\n  extension = \"php_imap.dll\" ; mail\r\nzend_extension=opcache\n;extension=imap\nextension=php_GD.DLL\nzend_extension=xdebug\n\
                   zend_extension=\"C:/x/ioncube.dll\"\nextension_dir = \"ext\"\nextension=a b\nmemory_limit = 1G\nextension=imap";
        let new = "extension=curl\r\n  ;extension = \"php_imap.dll\" ; mail\r\nzend_extension=opcache\n;extension=imap\nextension=php_GD.DLL\n;zend_extension=xdebug\n\
                   zend_extension=\"C:/x/ioncube.dll\"\nextension_dir = \"ext\"\nextension=a b\nmemory_limit = 1G\n;extension=imap";
        assert_eq!(String::from_utf8_lossy(&for_new_build(old.as_bytes(), &has)), new);
        let odd = b"error_log = C:\\Jos\xe9\nextension=x\xe9\n";
        assert_eq!(for_new_build(odd, &has), odd);
    }

    #[test]
    fn as_the_user_writes_it() {
        let one = |t: &str| prepared(&format!("{MARKER}\r\n{t}\r\n"), &|_| true, &[], Some(r"C:\ca.pem"), &|p| p == "D:/CA;Team/b.pem");
        assert!(one("curl.cainfo = \"D:/CA;Team/b.pem\"").contains("curl.cainfo = \"D:/CA;Team/b.pem\""), "a ; in a folder's name");
        assert!(one(&format!("curl.cainfo = {}", raw(b"\"D:/Gr\xfcn/b.pem\""))).contains(&raw(b"Gr\xfcn")), "an old code page: we can't look there");
        assert!(one("curl.cainfo = \"D:/gone/b.pem\"").contains("curl.cainfo = \"C:/ca.pem\""));

        let (has, old) = (|n: &str| ["curl", "soap", "gd2", "intl", "opcache"].contains(&n), ";extension_dir = \"ext\"\r\nextension=php_curl.dll\r\n;extension=soap\r\n;extension=soap\r\n;extension=zip\r\n");
        let new = with_needed(old, &has);
        assert_eq!(new, ";extension_dir = \"ext\"\r\nextension=php_curl.dll\r\nextension=soap\r\n;extension=soap\r\n;extension=zip\r\nextension_dir = \"ext\"\r\nextension=gd2\r\nextension=intl\r\nzend_extension=opcache\r\n");
        assert!(is_on(&new, "opcache") && !is_on(old, "opcache") && is_on(old, "curl") && !is_on(old, "soap"));
        assert_eq!(with_needed(&new, &has), new, "once is enough");
        assert!(without_extension(&without_extension(&new, "opcache"), "intl").ends_with(";extension=intl\r\n;zend_extension=opcache\r\n"));
        let noted = with_opcache(";zend_extension=php_opcache.dll ; off: debugging\r\n");
        assert_eq!(noted, "zend_extension=opcache ; off: debugging\r\n");
        assert_eq!(without_extension(&noted, "opcache"), ";zend_extension=opcache ; off: debugging\r\n");
        // As PHP's own file has it.
        let (exif, note) = (|n: &str| n == "exif", "extension_dir=x\n;   extension=exif\n;extension=exif      ; Must be after mbstring as it depends on it\n");
        let new = with_needed(note, &exif);
        assert_eq!(new, "extension_dir=x\n;   extension=exif\nextension=exif      ; Must be after mbstring as it depends on it\n");
        assert_eq!(without_extension(&new, "exif"), note);
        assert_eq!(first(note), new);
        for on in ["extension=mongodb", " extension = \"mongodb\" ; mine", "extension=php_mongodb.dll", "Extension=\"C:\\php\\ext\\php_mongodb.dll\""] {
            assert!(has_extension(on, "mongodb"), "{on}");
        }
        for off in [";extension=mongodb", "extension=mysqli ; not mongodb", "extension=mongodb2", ""] {
            assert!(!has_extension(off, "mongodb"), "{off}");
        }
        let other = "zend_extension=xdebug ; before ioncube_loader_win\r\n";
        assert!(loaders(other).is_empty() && with_loader(other, r"C:\i\ioncube_loader_win_8.4.dll").contains(other));
    }
}
