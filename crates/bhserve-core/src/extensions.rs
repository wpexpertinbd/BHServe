//! The PHP extensions that WordPress, OpenCart, Laravel, phpMyAdmin and Adminer need. Every PHP gets those it lacks when
//! it is installed or updated. What is a part of PHP itself needs nothing.

/// In the order in which PHP has to load them: exif needs mbstring. Up to PHP 7 gd's file was gd2.
pub const NEEDED: [&str; 21] = [
    "curl", "mbstring", "openssl", "mysqli", "pdo_mysql", "pgsql", "pdo_pgsql", "gd", "gd2", "fileinfo", "zip", "intl", "exif", "soap", "sockets",
    "sodium", "gmp", "xsl", "sqlite3", "pdo_sqlite", "ftp",
];

/// `said`: the answer of `php -m`.
pub fn is_loaded(said: &str, name: &str) -> bool {
    let name = match name { "gd2" => "gd", "opcache" => "zend opcache", "ioncube" => "ioncube loader", n => n };
    said.lines().any(|l| l.trim().eq_ignore_ascii_case(name))
}
/// A PHP that can't start has no list.
pub fn is_list(said: &str) -> bool {
    is_loaded(said, "Core")
}
/// A settings file without the lines that load this library. What else is in it is the user's.
pub fn without_library(text: &str, name: &str) -> String {
    let loads = |l: &str| {
        let l = l.trim_start();
        let value = l.strip_prefix("zend_").unwrap_or(l).strip_prefix("extension").and_then(|v| v.trim_start().strip_prefix('='));
        value.is_some_and(|v| v.split(';').next().unwrap_or_default().contains(name))
    };
    text.lines().filter(|l| !loads(l)).map(|l| format!("{l}\n")).collect()
}
/// What PHP says about this extension (or the first thing it complains about), in one line.
pub fn complaint(said: &str, name: &str) -> String {
    // Before or behind the list. The names in it have no colon.
    let all: Vec<&str> = said.lines().map(str::trim).filter(|l| l.contains(':')).collect();
    let short = |l: &str| l.trim_start_matches("PHP ").trim_start_matches("Warning:").trim().trim_start_matches("PHP Startup:").trim().trim_end_matches(" in Unknown on line 0").to_string();
    let other = said.lines().find(|l| !l.trim().is_empty() && !is_list(said));
    let line = all.iter().find(|l| l.to_lowercase().contains(name)).or(all.first()).copied().or(other).map(short).unwrap_or_default();
    if line.is_empty() { "PHP does not say why".into() } else { line.chars().take(400).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_line_of_the_library_goes() {
        let text = "; mine\r\nzend_extension = \"/a/ioncube_loader_mac_8.4.so\"\n;zend_extension=ioncube_loader.so\nmemory_limit=768M\nextension=foo ; before ioncube_loader\n";
        assert_eq!(without_library(text, "ioncube_loader"), "; mine\n;zend_extension=ioncube_loader.so\nmemory_limit=768M\nextension=foo ; before ioncube_loader\n");
        assert_eq!(without_library("extension=\"/x/mongodb.so\"\n", "mongodb"), "");
    }

    #[test]
    fn what_php_says() {
        let said = "PHP Warning:  PHP Startup: Unable to load dynamic library 'mongodb' (tried: ext\\php_mongodb.dll (%1 is not a valid Win32 application)) in Unknown on line 0\n[PHP Modules]\nCore\ngd\nZend OPcache\n\n[Zend Modules]\nZend OPcache\nthe ionCube PHP Loader\n";
        assert!(is_list(said) && is_loaded(said, "gd2") && is_loaded(said, "opcache") && !is_loaded(said, "mongodb") && !is_loaded(said, "ioncube"));
        assert!(is_loaded("ionCube Loader\r\n", "ioncube") && !is_list("") && !is_list("php.exe - System Error"));
        assert_eq!(complaint(said, "mongodb"), "Unable to load dynamic library 'mongodb' (tried: ext\\php_mongodb.dll (%1 is not a valid Win32 application))");
        assert_eq!(complaint("[PHP Modules]\nCore\n", "gd"), "PHP does not say why");
        assert_eq!(complaint("[PHP Modules]\nCore\n\nWarning: PHP Startup: Invalid library (maybe not a PHP library) 'php_mongodb.dll' in Unknown on line 0", "mongodb"), "Invalid library (maybe not a PHP library) 'php_mongodb.dll'");
        assert_eq!(complaint("Access is denied. (os error 5)", ""), "Access is denied. (os error 5)");
    }
}
