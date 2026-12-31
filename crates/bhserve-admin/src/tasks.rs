//! The list of tasks. Whatever is not on it is refused before anything is done: the words come from a program of the
//! user, and any other program of the user could say them too.

/// Between two tasks of one call.
pub const NEXT: &str = "+";
/// `ports on`: this system does not let a normal user have ports below 1024.
pub const PORTS_REFUSED: i32 = 7;
/// The words are none of the list; nothing was done.
pub const UNKNOWN: i32 = 2;

// Windows: nobody can read what an elevated program prints.
pub const TOO_FEW_RIGHTS: i32 = 10;
pub const CANT_WRITE: i32 = 11;
pub const DOWNLOAD_FAILED: i32 = 12;
pub const NOT_MICROSOFT: i32 = 13;
pub const SETUP_FAILED: i32 = 14;
pub fn windows_reason(code: i32) -> &'static str {
    match code {
        TOO_FEW_RIGHTS => "Windows did not give the rights of an administrator",
        CANT_WRITE => "Windows, or a security program, did not let BHServe change it",
        DOWNLOAD_FAILED => "the download failed — check the internet connection and try again",
        NOT_MICROSOFT => "what was downloaded is not signed by Microsoft — it was not started",
        SETUP_FAILED => "Microsoft's setup did not finish",
        _ => "it was not done",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    Install,
    Update,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Linux: all names that lead to this computer, instead of the ones that did.
    Names(Vec<String>),
    /// Windows: these more, these less.
    NamesChange { add: Vec<String>, remove: Vec<String> },
    DnsOn(String),
    DnsOff,
    /// macOS says which ones; Linux opens all from 80 on.
    PortsOn(Option<(u16, u16)>),
    PortsOff,
    BootOn,
    BootOff,
    Trust(Option<Vec<u8>>),
    Package(Package, String),
    /// `systemctl` word, name.
    Service(String, String),
    Ioncube(Vec<String>),
    WebStart,
    OlsSites(Vec<OlsSite>),
    Update { name: String, signature: String },
    Runtime,
}

/// A site that OpenLiteSpeed serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OlsSite {
    pub name: String,
    pub domains: Vec<String>,
    pub root: String,
    pub php: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    Linux,
    Mac,
    Windows,
}
impl System {
    pub const fn this() -> System {
        if cfg!(target_os = "macos") {
            System::Mac
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Linux
        }
    }
}

/// All tasks of one call, or why none of them is done.
pub fn parse(system: System, words: &[String]) -> Result<Vec<Task>, String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let tasks: Vec<Task> = words.split(|w| *w == NEXT).map(|w| one(system, w)).collect::<Result<_, _>>()?;
    // The package comes through the one input there is.
    if tasks.len() > 1 && tasks.iter().any(|t| matches!(t, Task::Update { .. })) {
        return Err("an update is a call of its own".into());
    }
    Ok(tasks)
}

fn one(system: System, words: &[&str]) -> Result<Task, String> {
    use System::{Linux, Mac, Windows};
    let task = match (system, words) {
        (Linux, ["names", names @ ..]) => Task::Names(names.iter().map(|n| domain(n)).collect::<Result<_, _>>()?),
        (Windows, ["names", names @ ..]) if !names.is_empty() => {
            let (mut add, mut remove) = (Vec::new(), Vec::new());
            for n in names {
                match (n.strip_prefix('+'), n.strip_prefix('-')) {
                    (Some(n), _) => add.push(domain(n)?),
                    (_, Some(n)) => remove.push(domain(n)?),
                    _ => return Err(unknown(words)),
                }
            }
            Task::NamesChange { add, remove }
        }
        (Linux | Mac, ["dns", "on", tld]) if is_tld(tld) => Task::DnsOn((*tld).into()),
        (Linux | Mac, ["dns", "off"]) => Task::DnsOff,
        (Linux, ["ports", "on"]) => Task::PortsOn(None),
        (Mac, ["ports", "on", http, https]) => Task::PortsOn(Some((port(http)?, port(https)?))),
        (Linux | Mac, ["ports", "off"]) => Task::PortsOff,
        (Linux, ["boot", "on"]) => Task::BootOn,
        (Linux, ["boot", "off"]) => Task::BootOff,
        (Linux, ["trust"]) => Task::Trust(None),
        (Windows, ["trust", certificate]) => Task::Trust(Some(certificate_of(certificate)?)),
        (Linux, ["package", what @ ("install" | "update" | "remove"), key]) if is_package(key) => {
            let what = match *what {
                "install" => Package::Install,
                "update" => Package::Update,
                _ => Package::Remove,
            };
            Task::Package(what, (*key).into())
        }
        (Linux, ["service", what @ ("start" | "stop" | "restart" | "reload"), key]) if unit(key).is_some() && (*what != "reload" || *key == "openlitespeed") => {
            Task::Service((*what).into(), (*key).into())
        }
        (Linux, ["ioncube", versions @ ..]) if !versions.is_empty() && versions.iter().all(|v| is_php(v)) => Task::Ioncube(versions.iter().map(|v| v.to_string()).collect()),
        (Linux, ["web", "start"]) => Task::WebStart,
        (Linux, ["ols", "sites", sites @ ..]) => Task::OlsSites(sites.chunks(4).map(|s| ols_site(s).ok_or_else(|| unknown(words))).collect::<Result<_, _>>()?),
        (Linux, ["update", name, signature]) if deb_version(name).is_some() => Task::Update { name: (*name).into(), signature: (*signature).into() },
        (Windows, ["runtime"]) => Task::Runtime,
        _ => return Err(unknown(words)),
    };
    Ok(task)
}

fn unknown(words: &[&str]) -> String {
    let said: String = words.join(" ").chars().filter(|c| !c.is_control()).take(120).collect();
    format!("not a task of bhserve-admin: {said}")
}

/// Lower case, at least two parts. Never a blank or a line break: it goes into a file of the system.
fn domain(name: &str) -> Result<String, String> {
    if is_domain(name) { Ok(name.into()) } else { Err(unknown(&["names", name])) }
}
/// One the task `names` takes. A site can have a name that is none (`a..test`): the callers leave it out.
pub fn is_domain(name: &str) -> bool {
    let part = |p: &str| {
        let b = p.as_bytes();
        (1..=63).contains(&b.len()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && b.first() != Some(&b'-') && b.last() != Some(&b'-')
    };
    // The last part is no number: that would be an address.
    name.len() <= 253 && name.contains('.') && name.split('.').all(part) && name.rsplit('.').next().is_some_and(|l| !l.bytes().all(|b| b.is_ascii_digit()))
}

/// The ending of the sites: `test`. The ones everybody uses would cut the computer off from the internet.
pub fn is_tld(tld: &str) -> bool {
    let real = ["com", "net", "org", "edu", "gov", "arpa"];
    let b = tld.as_bytes();
    (1..=63).contains(&b.len()) && b.first().is_some_and(u8::is_ascii_lowercase) && b.last() != Some(&b'-') && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && !real.contains(&tld)
}

fn port(text: &str) -> Result<u16, String> {
    text.parse().ok().filter(|p: &u16| *p > 0 && text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0')).ok_or_else(|| unknown(&["ports", text]))
}

/// `8.4`
pub fn is_php(v: &str) -> bool {
    matches!(v.as_bytes(), [b'7', b'.', b'4'] | [b'8' | b'9', b'.', b'0'..=b'9'])
}

/// What can be installed: BHServe's own names, never a package's.
pub fn is_package(key: &str) -> bool {
    let known = ["nginx", "httpd", "openlitespeed", "mariadb", "mysql", "mongodb", "redis", "memcached", "dnsmasq", "mkcert", "certutil", "mailpit", "fnm", "python"];
    known.contains(&key)
        || ["php@", "php-mysql@", "php-mongodb@"].iter().any(|p| key.strip_prefix(p).is_some_and(is_php))
        || key.strip_prefix("postgresql@").is_some_and(|v| matches!(v.as_bytes(), [b'1'..=b'9', b'0'..=b'9']))
}

/// The name in systemd of what can be started and stopped.
pub fn unit(key: &str) -> Option<&'static str> {
    Some(match key {
        "mariadb" => "mariadb",
        "mysql" => "mysql",
        "mongodb" => "mongod",
        "redis" => "redis-server",
        "memcached" => "memcached",
        "mailpit" => "mailpit",
        "openlitespeed" => "lshttpd",
        "dnsmasq" => "dnsmasq",
        k if k.starts_with("postgresql@") && is_package(k) => "postgresql",
        _ => return None,
    })
}

pub const NOT_FOR_OLS: &str = "OpenLiteSpeed can't serve a site with this name, folder or PHP version (no spaces or special characters, PHP 7.4 or newer)";
/// Name, names in the browser (with commas), folder, PHP. The folder stands in a settings file: only signs that mean
/// nothing there.
fn ols_site(words: &[&str]) -> Option<OlsSite> {
    let [name, domains, root, php] = words else { return None };
    let named = (1..=64).contains(&name.len()) && !name.starts_with(['-', '.']) && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    let folder = root.starts_with('/') && root.len() <= 1024 && !root.split('/').any(|p| p == "..") && !root.chars().any(|c| c.is_control() || c.is_whitespace() || "{}\"'`\\$<>#%*?,;|&".contains(c));
    let domains: Vec<String> = domains.split(',').map(domain).collect::<Result<_, _>>().ok()?;
    (named && folder && is_php(php)).then(|| OlsSite { name: (*name).into(), domains, root: (*root).into(), php: (*php).into() })
}

/// `bhserve_2.7.0_arm64.deb`: its version and processor.
pub fn deb_version(name: &str) -> Option<(&str, &str)> {
    let (version, cpu) = name.strip_prefix("bhserve_")?.strip_suffix(".deb")?.split_once('_')?;
    let numbers: Vec<&str> = version.split('.').collect();
    (numbers.len() == 3 && numbers.iter().all(|n| (1..=5).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())) && matches!(cpu, "amd64" | "arm64")).then_some((version, cpu))
}

/// One certificate, as the letters its file has between the two lines.
fn certificate_of(text: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let der = base64::engine::general_purpose::STANDARD.decode(text).map_err(|_| "not a certificate".to_string())?;
    if is_certificate(&der) { Ok(der) } else { Err("not a certificate".into()) }
}

/// The one certificate in a `.pem` file. More than one, or anything else in it: none.
pub fn certificate_in(pem: &str) -> Option<Vec<u8>> {
    let inner = pem.trim().strip_prefix("-----BEGIN CERTIFICATE-----")?.strip_suffix("-----END CERTIFICATE-----")?;
    let letters: String = inner.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    certificate_of(&letters).ok()
}

/// A sequence that ends where it says, with a sequence in it. What more it must be, the system checks itself.
fn is_certificate(der: &[u8]) -> bool {
    match der {
        [0x30, 0x82, high, low, 0x30, ..] => der.len() < 16_384 && usize::from(*high) * 256 + usize::from(*low) + 4 == der.len(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use System::{Linux, Mac, Windows};

    fn ask(system: System, text: &str) -> Result<Vec<Task>, String> {
        parse(system, &text.split(' ').map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn what_is_on_the_list() {
        for good in [
            "names", "names a.test b-1.my.test", "dns on test", "dns off", "ports on", "ports off", "boot on", "boot off", "trust", "package install nginx", "package update php@8.4",
            "package remove postgresql@16", "package install php-mongodb@8.5", "service start mariadb", "service restart postgresql@18", "service reload openlitespeed", "ioncube 8.1 8.4", "web start",
            "ols sites", "ols sites shop shop.test,www.shop.test /home/u/www/shop 8.4", "update bhserve_2.7.0_arm64.deb c2ln", "package install nginx + ports on + boot on",
        ] {
            assert!(ask(Linux, good).is_ok(), "{good}: {:?}", ask(Linux, good));
        }
        assert_eq!(ask(Mac, "ports on 80 443 + dns on test").map(|t| t.len()), Ok(2));
        assert!(ask(Windows, "names +a.test -b.test").is_ok() && ask(Windows, "runtime").is_ok());
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in [
            "", "names a", "names A.test", "names a.test\n1.2.3.4 bank.com", "names 127.0.0.1", "names -x.test", "names a..test", "names a.test/x", "names +a.test", "dns on com", "dns on ../x", "dns on", "ports on 80 443", "ports",
            "boot", "boot on /x", "trust /etc/x", "package install", "package install bash", "package install nginx apache2", "package install php@8.4;id", "package install php@8.44", "package install -y", "package install postgresql@9",
            "package purge nginx", "service start ssh", "service enable mariadb", "service reload mariadb", "service start mariadb.service", "ioncube", "ioncube 8.4/x", "web stop", "ols sites a", "ols sites a a.test /x/../etc 8.4",
            "ols sites a a.test home 8.4", "ols sites a a.test /x{ 8.4", "ols sites ../a a.test /x 8.4", "update x.deb s", "update bhserve_2.7.0_arm64.deb", "update ../bhserve_2.7.0_arm64.deb s", "update bhserve_2.7.0-1_arm64.deb s",
            "ports on + rm x", "+", "ports on +", "update bhserve_2.7.0_arm64.deb s + ports on", "as-user", "runtime",
        ] {
            assert!(ask(Linux, bad).is_err(), "{bad}");
        }
        // A folder with a line break or a blank.
        for root in ["/a b", "/a\nuser root", "/a\u{a0}b", "/a;b"] {
            let words = ["ols", "sites", "a", "a.test", root, "8.4"].map(str::to_string);
            assert!(parse(Linux, &words).is_err(), "{root:?}");
        }
        for bad in ["ports on", "ports on 080 443", "ports on 80", "ports on 80 +443", "ports on 80 70000", "ports on 0 443", "names a.test", "package install nginx", "dns on org"] {
            assert!(ask(Mac, bad).is_err(), "{bad}");
        }
        for bad in ["names", "names a.test", "names +A.test", "trust", "trust x", "defender x", "ports on"] {
            assert!(ask(Windows, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_certificate_is_one_and_nothing_else() {
        use base64::Engine;
        let mut der = vec![0x30, 0x82, 0x01, 0x04, 0x30];
        der.resize(0x104 + 4, 7);
        let letters = base64::engine::general_purpose::STANDARD.encode(&der);
        let pem = format!("-----BEGIN CERTIFICATE-----\n{letters}\n-----END CERTIFICATE-----\n");
        assert_eq!(certificate_in(&pem), Some(der.clone()));
        assert_eq!(certificate_in(&format!("{pem}{pem}")), None);
        assert_eq!(certificate_in(&format!("x\n{pem}")), None);
        der.push(0);
        assert!(!is_certificate(&der) && !is_certificate(b"") && !is_certificate(b"0\x82"));
    }
}
