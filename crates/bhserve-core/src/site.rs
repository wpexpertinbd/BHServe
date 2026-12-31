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

/// Written out as nginx compares it: labels of a-z, 0-9 and inner hyphens, at least two.
/// Only for a new site: one that is there already can still be changed and removed.
pub fn not_too_long(name: &str) -> Result<(), String> {
    if name.len() <= 180 && name.split('.').all(|l| l.len() <= 63) { Ok(()) } else { Err("this site name is too long: at most 63 characters between two dots".into()) }
}
pub fn valid_host(host: &str) -> bool {
    let inner = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let label = |l: &str| l.bytes().next().is_some_and(inner) && l.bytes().last().is_some_and(inner) && l.bytes().all(|b| inner(b) || b == b'-');
    // As long as DNS allows: the hosts file and dnsmasq take no more.
    host.len() <= 253 && host.contains('.') && host.split('.').all(|l| l.len() <= 63 && label(l))
}

/// "https://some-words.trycloudflare.com". Cloudflare's own `api.` is in its error messages.
pub fn public_address(log: &str) -> Option<String> {
    log.split("https://").skip(1).find_map(|t| {
        let name = t.split_once(".trycloudflare.com")?.0;
        let good = !name.is_empty() && name != "api" && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        good.then(|| format!("https://{name}.trycloudflare.com"))
    })
}

/// The database name BHServe gives a site.
pub fn database_name(site: &str) -> String {
    site.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// `define( 'DB_NAME', 'shop' )`, `DB_DATABASE=shop`. MariaDB on a Mac takes "Shop" and "shop" for the same.
pub fn names_database(text: &str, database: &str) -> bool {
    let unquoted = |s: &'_ str| -> usize { usize::from(s.starts_with(['\'', '"'])) };
    ["DB_NAME", "DB_DATABASE"].iter().any(|key| {
        text.split(key).skip(1).any(|rest| {
            let rest = rest.get(unquoted(rest)..).unwrap_or_default();
            let value = match rest.trim_start().strip_prefix(',') {
                Some(value) => value.trim_start(),
                None => match rest.trim_start_matches([' ', '\t']).strip_prefix('=') {
                    Some(value) => value.trim_start_matches([' ', '\t']),
                    None => return false,
                },
            };
            let value = value.get(unquoted(value)..).unwrap_or_default();
            let (start, end) = (value.get(..database.len()), value.get(database.len()..).unwrap_or_default());
            start.is_some_and(|s| s.eq_ignore_ascii_case(database)) && (end.is_empty() || end.starts_with(['\'', '"', ' ', '\t', '\r', '\n']))
        })
    })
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

/// The same on all systems. `fetch.rs` knows it by its first line: WordPress may take its place.
pub const FIRST_PAGE: &str = r#"<?php // BHServe default page - replace this index.php with your own site. ?>
<!doctype html>
<html lang='en'>
<head>
<meta charset='utf-8'>
<meta name='viewport' content='width=device-width, initial-scale=1'>
<title>Welcome to Your New Site!</title>
<style>
  body { font-family:Arial, sans-serif; margin:0; padding:0; display:flex; justify-content:center; align-items:center; min-height:100vh; background-color:#f8f8f8; }
  .container { max-width:600px; width:90%; padding:32px 20px; background:#fff; border-radius:10px; box-shadow:0 4px 8px rgba(0,0,0,.1); text-align:center; }
  h1 { color:#20a53a; margin:0 0 6px; }
  h3 { color:#555; font-weight:normal; }
  ul { list-style-type:none; padding:0; }
  ul li { margin:10px 0; font-size:16px; color:#444; }
  code { background:#eef7ee; color:#20a53a; padding:1px 6px; border-radius:4px; }
</style>
</head>
<body>
  <div class='container'>
    <h1>🎉 Congratulations!<br>Your website is live now!</h1>
    <h3>This default page has been automatically generated.</h3>
    <ul>
      <li>Your site's <code>index.php</code> file is located in the root directory.</li>
      <li>Feel free to modify, delete, or replace this page to customize your site!</li>
    </ul>
  </div>
</body>
</html>
"#;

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
