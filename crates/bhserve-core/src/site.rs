//! What a site's nginx file and a web tool's own files say about it.

#[cfg(any(unix, test))]
/// One site file, read the way the bash engine reads it: the first matching line counts.
#[derive(Debug, Default, PartialEq)]
pub struct SiteFile {
    pub domain: String,
    pub aliases: Vec<String>,
    pub php: String,
    pub root: String,
    pub secure: bool,
    pub server: String,
}

#[cfg(any(unix, test))]
impl SiteFile {
    pub fn parse(text: &str) -> SiteFile {
        let names: Vec<String> = text
            .lines()
            .find(|l| l.contains("server_name"))
            .map(|l| l.split_whitespace().skip(1).map(|w| w.replace(';', "")).collect())
            .unwrap_or_default();
        let domain = names.first().cloned().unwrap_or_default();
        let aliases = names.iter().filter(|n| !n.is_empty() && *n != "_" && **n != domain).cloned().collect();
        let server = header(text, "server=", |c| c == ' ');
        SiteFile {
            aliases,
            php: header(text, "php=", char::is_whitespace),
            root: root(text),
            secure: text.contains("ssl_certificate "),
            server: if server.is_empty() { "nginx".into() } else { server },
            domain,
        }
    }
}

/// The value after `key` in the first line that has it ("# BHServe site: x  (x.test)  php=php@8.4 server=apache").
#[cfg(any(unix, test))]
fn header(text: &str, key: &str, ends: fn(char) -> bool) -> String {
    text.lines().find_map(|l| l.rsplit_once(key)).map(|(_, v)| v.split(ends).next().unwrap_or_default().to_string()).unwrap_or_default()
}

#[cfg(any(unix, test))]
fn root(text: &str) -> String {
    let value = text.lines().find_map(|l| {
        let v = l.trim_start().strip_prefix("root")?;
        let (v, _) = v.strip_prefix(char::is_whitespace)?.trim_start().split_once(';')?;
        Some(v)
    });
    let v = value.unwrap_or_default();
    v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v).to_string()
}

/// Does a site use the unnumbered `php`? Behind Apache its version is only in the first line.
#[cfg(any(unix, test))]
pub fn uses_bare_php(text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    let in_header = first.starts_with("# BHServe site:")
        && first.rsplit_once(" php=").is_some_and(|(_, v)| v.split(' ').next() == Some("php"));
    in_header || text.contains("php-default.sock")
}

/// The version of phpMyAdmin or Adminer, from the tool's own files. Empty when it can't be read. The app asks every
/// few seconds, so only the start of each file is looked at.
pub fn tool_version(name: &str, root: &str) -> String {
    use std::io::Read;
    let (file, key, lines) = match name {
        "phpmyadmin" => ("package.json", "\"version\":", 20),
        "adminer" => ("adminer.php", "@version", 10),
        _ => return String::new(),
    };
    let mut head = Vec::new();
    let read = crate::files::open(&std::path::Path::new(root).join(file)).and_then(|f| f.take(16 * 1024).read_to_end(&mut head));
    if !std::path::Path::new(root).is_absolute() || read.is_err() {
        return String::new();
    }
    version_in(&String::from_utf8_lossy(&head), key, lines)
}

fn version_in(head: &str, key: &str, lines: usize) -> String {
    head.lines()
        .take(lines)
        .find_map(|l| {
            let v = l.split_once(key)?.1.trim_start_matches(' ');
            let v = v.strip_prefix('"').unwrap_or(v);
            let v: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            v.starts_with(|c: char| c.is_ascii_digit()).then_some(v)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_php_site() {
        let s = SiteFile::parse(
            "# BHServe site: shop  (shop.test)  php=php@8.4 server=apache\nserver {\n  server_name shop.test api.shop.test;\n  root \"/Users/x/My Sites/shop\";\n  ssl_certificate /c.pem;\n}\n",
        );
        assert_eq!(s.domain, "shop.test");
        assert_eq!(s.aliases, ["api.shop.test"]);
        assert_eq!(s.root, "/Users/x/My Sites/shop");
        assert!(s.secure);
        assert_eq!(s.server, "apache");
        assert_eq!(s.php, "php@8.4");
    }

    #[test]
    fn an_empty_or_foreign_file_is_no_problem() {
        assert_eq!(SiteFile::parse(""), SiteFile { server: "nginx".into(), ..Default::default() });
        let s = SiteFile::parse("server_name\nroot\nrootfoo x;\n  root   /a b ;\nphp=\n");
        assert_eq!((s.domain.as_str(), s.root.as_str(), s.php.as_str()), ("", "/a b ", ""));
    }

    #[test]
    fn the_unnumbered_php() {
        assert!(uses_bare_php("# BHServe site: a php=php root=/x\n"));
        assert!(!uses_bare_php("# BHServe site: a php=php@8.4\n"));
        assert!(uses_bare_php("x\nfastcgi_pass unix:/h/run/php-default.sock;\n"));
        assert!(!uses_bare_php("x php=php\n"));
    }

    #[test]
    fn versions_of_the_web_tools() {
        assert_eq!(version_in("{\n \"name\": \"p\",\n  \"version\": \"5.2.3\",\n", "\"version\":", 20), "5.2.3");
        assert_eq!(version_in("<?php\n/** Adminer\n* @version 6.3.3\n*/", "@version", 10), "6.3.3");
        assert_eq!(version_in("a\nb\n@version 1", "@version", 2), "");
        assert_eq!(tool_version("adminer", "/does/not/exist"), "");
        assert_eq!(tool_version("mailpit", "/"), "");
    }
}
