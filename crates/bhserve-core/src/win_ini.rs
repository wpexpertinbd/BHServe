//! php.ini when a PHP is installed or updated on Windows. What BHServe adds later on every start (certificates, folders)
//! is still bhserve.exe's part. Lines that are no valid text (a path in an old code page) stay as they are.

/// The file a new PHP brings, with the extensions sites usually need.
pub fn first(development: &str) -> String {
    const ON: [&str; 12] = ["curl", "mbstring", "openssl", "mysqli", "pdo_mysql", "pgsql", "pdo_pgsql", "gd", "fileinfo", "zip", "intl", "exif"];
    let mut text = development.replace(";extension_dir = \"ext\"", "extension_dir = \"ext\"");
    for name in ON {
        text = text.replace(&format!(";extension={name}"), &format!("extension={name}"));
    }
    text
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
}
