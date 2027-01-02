//! Installing, updating and removing: with apt where the system or the makers have packages, else the makers' own file.

use super::download::{file, newest_from_github, text};
use super::services::{mailpit_unit, never_alone, no_mailpit_unit, MAILPIT};
use crate::system::{as_user, asked, find, info, installed, is_program, ok, os, program, quiet, read, remove as delete, said, shown, title, warn, write, Failed, Private, Who};
use super::LIBRARY;
use super::{no, ols, Done};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

const SOURCES: &str = "/etc/apt/sources.list.d";
const KEYS: &str = "/usr/share/keyrings";
const PHP_BUILDS: &str = "https://dl.static-php.dev/static-php-cli/bulk";
const IONCUBE: &str = "https://downloads.ioncube.com/loader_downloads";
const MONGODB: &str = "9.0";
/// WordPress and phpMyAdmin need these, so without one of them it is no installation.
const PHP_NEEDS: [&str; 10] = ["fpm", "cli", "common", "mysql", "curl", "mbstring", "xml", "zip", "gd", "intl"];
const PHP_LIKES: [&str; 8] = ["pgsql", "sqlite3", "bcmath", "soap", "readline", "opcache", "imagick", "gmp"];

// ── apt ─────────────────────────────────────────────────────────────────────
fn apt_words<'a>(args: &[&'a str]) -> Vec<&'a str> {
    // The system's own updates can have the lock for some minutes.
    ["-o", "Dpkg::Use-Pty=0", "-o", "DPkg::Lock::Timeout=300"].iter().chain(args).copied().collect()
}
fn apt(args: &[&str]) -> bool {
    shown("apt-get", &apt_words(args))
}
fn apt_quiet(args: &[&str]) -> bool {
    quiet("apt-get", &apt_words(args))
}
/// The lists of packages, once per call and after every change of the sources.
fn refresh(again: bool) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if again || !DONE.swap(true, Relaxed) {
        DONE.store(true, Relaxed);
        if !apt_quiet(&["update"]) {
            apt(&["update"]);
        }
    }
}
pub fn apt_install(packages: &[&str]) -> bool {
    refresh(false);
    apt(&[&["install", "-y"], packages].concat())
}
/// apt can say yes and still not have it.
fn from_apt(key: &str, packages: &[&str]) -> Done {
    title(format!("Installing {key}  ({})", packages.join(" ")));
    if apt_install(packages) && packages.iter().all(|p| installed(p)) {
        ok(format!("{key} installed"));
        Ok(())
    } else {
        no(format!("{key} was not installed"))
    }
}

/// The package behind one of BHServe's names. None: it comes from somewhere else.
fn package(key: &str) -> Option<String> {
    Some(match key {
        "nginx" | "mkcert" | "dnsmasq" | "memcached" | "openlitespeed" => key.into(),
        "httpd" => "apache2".into(),
        "mariadb" => "mariadb-server".into(),
        "mysql" => "mysql-server".into(),
        "mongodb" => "mongodb-org-server".into(),
        "redis" => "redis-server".into(),
        "python" => "python3-venv".into(),
        "certutil" => "libnss3-tools".into(),
        _ => match key.split_once('@')? {
            ("php", v) => format!("php{v}-fpm"),
            ("php-mysql", v) => format!("php{v}-mysql"),
            ("php-mongodb", v) => format!("php{v}-mongodb"),
            ("postgresql", v) => format!("postgresql-{v}"),
            _ => return None,
        },
    })
}
/// The server of MySQL can be there without the package that only asks for the newest one (`mysql-server-8.0`).
fn servers(key: &str) -> Vec<String> {
    let all = asked("dpkg-query", &["-W", "-f=${Package} ${Status}\n", &format!("{key}-server*")]).0;
    // Also one that is held ("hold ok installed"): apt says then why it stays.
    all.lines().filter(|l| l.ends_with(" ok installed")).filter_map(|l| l.split(' ').next()).map(str::to_string).collect()
}
fn has(key: &str) -> bool {
    if key == "mysql" {
        return !servers(key).is_empty();
    }
    match key.strip_prefix("php@") {
        Some(v) => is_program(Path::new(&fpm(v))),
        None => match key {
            "fnm" | "mailpit" => is_program(&Path::new("/usr/local/bin").join(key)),
            _ => package(key).is_some_and(|p| installed(&p)),
        },
    }
}

// ── the tasks ───────────────────────────────────────────────────────────────
pub fn install(who: &Who, key: &str) -> Done {
    if let Some(v) = key.strip_prefix("php-mysql@") {
        return php_mysql(who, v);
    }
    if let Some(v) = key.strip_prefix("php-mongodb@") {
        return php_mongodb(v);
    }
    if has(key) {
        ok(format!("{key} is already installed"));
        if key.starts_with("postgresql@") {
            postgres_user(who);
        }
        return match key {
            "openlitespeed" => ols::configure(who),
            // One from before BHServe had a unit for it, or put there by somebody else.
            "mailpit" if !Path::new(MAILPIT).exists() => mailpit_unit(),
            _ => Ok(()),
        };
    }
    if let Some(v) = key.strip_prefix("php@") {
        return php(v);
    }
    match key {
        "nginx" => from_apt(key, &["nginx"]).map(|()| never_alone("nginx")),
        "httpd" => from_apt(key, &["apache2", "libapache2-mod-fcgid"]).map(|()| never_alone("apache2")),
        "mariadb" | "mysql" => database(key),
        "mongodb" => mongodb().map(|()| never_alone("mongod")),
        "mkcert" => from_apt(key, &["mkcert", "libnss3-tools"]),
        "fnm" => fnm(),
        "mailpit" => mailpit(),
        "openlitespeed" => ols::install(who),
        _ => {
            let Some(p) = package(key) else { return no(format!("{key} can't be installed")) };
            from_apt(key, &[&p])?;
            if key.starts_with("postgresql@") {
                postgres_user(who);
                never_alone("postgresql");
            }
            Ok(())
        }
    }
}

pub fn update(who: &Who, key: &str) -> Done {
    if !has(key) {
        return no(format!("{key} is not installed"));
    }
    title(format!("Updating {key}"));
    match key {
        // They come from their makers: installing is updating.
        "fnm" => return fnm(),
        "mailpit" => return mailpit(),
        _ => {}
    }
    let packages = match key.strip_prefix("php@") {
        Some(v) if is_portable(v) => return portable_php(v),
        Some(v) => {
            php_source();
            let list = asked("dpkg-query", &["-W", "-f=${Package} ${Status}\n", &format!("php{v}-*")]).0;
            list.lines().filter(|l| l.ends_with(" ok installed")).filter_map(|l| l.split(' ').next()).map(str::to_string).collect()
        }
        None if key == "mysql" => servers(key),
        None => package(key).into_iter().collect::<Vec<_>>(),
    };
    refresh(false);
    let words: Vec<&str> = ["install", "-y", "--only-upgrade"].into_iter().chain(packages.iter().map(String::as_str)).collect();
    let (text, good) = asked("apt-get", &apt_words(&words));
    if !good {
        print!("{text}");
        return no(format!("{key} was not updated"));
    }
    if key == "openlitespeed" {
        ols::configure(who)?;
    }
    if let Some(v) = key.strip_prefix("php@") {
        complete(v);
    }
    ok(format!("{key} is up to date"));
    Ok(())
}

pub fn remove(key: &str) -> Done {
    if !has(key) {
        ok(format!("{key} is not installed"));
        return Ok(());
    }
    title(format!("Uninstalling {key}"));
    match key {
        "fnm" => delete("/usr/local/bin/fnm")?,
        "mailpit" => {
            no_mailpit_unit()?;
            delete("/usr/local/bin/mailpit")?;
        }
        _ => match key.strip_prefix("php@") {
            Some(v) if is_portable(v) => {
                delete(fpm(v))?;
                delete(portable(v))?;
                let _ = std::fs::remove_dir(format!("{LIBRARY}/php/{v}"));
            }
            _ => {
                if key == "openlitespeed" {
                    ols::before_removal();
                }
                let all = if key == "mysql" { servers(key) } else { package(key).into_iter().collect() };
                if all.is_empty() {
                    return no(format!("{key} can't be uninstalled"));
                }
                if !apt(&[&["remove", "-y"], all.iter().map(String::as_str).collect::<Vec<_>>().as_slice()].concat()) {
                    return no(format!("{key} was not uninstalled"));
                }
            }
        },
    }
    if has(key) {
        return no(format!("{key} is still there"));
    }
    ok(format!("{key} uninstalled"));
    Ok(())
}

// ── PHP ─────────────────────────────────────────────────────────────────────
fn fpm(v: &str) -> String {
    format!("/usr/sbin/php-fpm{v}")
}
/// A complete program without any library of the system, for a version the system has no package of.
fn portable(v: &str) -> String {
    format!("{LIBRARY}/php/{v}/php-fpm")
}
fn is_portable(v: &str) -> bool {
    std::fs::read_link(fpm(v)).is_ok_and(|l| l == Path::new(&portable(v)))
}

fn php(v: &str) -> Done {
    title(format!("Installing PHP {v}"));
    php_source();
    let named = |parts: &[&str]| parts.iter().map(|p| format!("php{v}-{p}")).collect::<Vec<_>>();
    let needs = named(&PHP_NEEDS);
    let needs: Vec<&str> = needs.iter().map(String::as_str).collect();
    refresh(false);
    let (text, good) = asked("apt-get", &apt_words(&[&["install", "-y"], needs.as_slice()].concat()));
    if good && is_program(Path::new(&fpm(v))) {
        complete(v);
        never_alone(&format!("php{v}-fpm"));
        ok(format!("PHP {v} installed"));
        return Ok(());
    }
    let unknown = text.contains("Unable to locate package") || text.contains("no installation candidate") || text.contains("Couldn't find any package");
    if !unknown {
        // It exists, but something else is wrong. Whoever reads this can only help with apt's own words.
        print!("{text}");
    }
    if v.starts_with('7') {
        return no(format!(
            "PHP {v} is only in Ondřej Surý's packages, and they have none for this system ({}) yet. BHServe asks again at every installation. PHP 8.0 and newer work here.",
            os("VERSION_CODENAME")
        ));
    }
    portable_php(v)
}

/// What sites need and this PHP lacks: its extensions, ionCube, and MongoDB's when that is installed. Also after an update:
/// an older BHServe did not add all of it. Never a reason to say that PHP was not installed or updated.
fn complete(v: &str) {
    let missing = || PHP_NEEDS.iter().chain(&PHP_LIKES).map(|p| format!("php{v}-{p}")).filter(|p| !installed(p)).collect::<Vec<_>>();
    let before = missing();
    // One by one: a package this system does not have must not hold up the others. OPcache is a part of PHP since 8.5.
    for p in &before {
        apt_quiet(&["install", "-y", p]);
    }
    let after = missing();
    let new: Vec<&str> = before.iter().filter(|p| !after.contains(p)).map(String::as_str).collect();
    if !new.is_empty() {
        ok(format!("added for PHP {v}: {}", new.join(", ")));
    }
    // The others are not in every system.
    let bad: Vec<&str> = after.iter().filter(|p| PHP_NEEDS.iter().any(|n| **p == format!("php{v}-{n}"))).map(String::as_str).collect();
    if !bad.is_empty() {
        warn(format!("PHP {v} works, but these could not be installed: {} — see why with: sudo apt install {}", bad.join(", "), bad.join(" ")));
    }
    // Also one the user wrote. PHP reads only the files that end with .ini.
    let files = std::fs::read_dir(format!("/etc/php/{v}/fpm/conf.d")).into_iter().flatten().flatten().map(|f| f.path());
    let inis = files.filter(|f| f.extension().is_some_and(|e| e == "ini")).filter_map(|f| std::fs::read_to_string(f).ok());
    let loads = |l: &str| l.trim_start().starts_with("zend_extension") && l.split(';').next().unwrap_or_default().contains("ioncube_loader");
    let on = inis.into_iter().any(|t| t.lines().any(loads));
    // Its makers left 8.0 out.
    if !on && v != "8.0" && loaders(&[v.to_string()]).is_err() {
        warn(format!("PHP {v} works without ionCube. Try again later: bhserve php ioncube {v}"));
    }
    let old = v.starts_with('7') || v == "8.0";
    // Also when it is there: it can be switched off.
    if !old && has("mongodb") && php_mongodb(v).is_err() {
        warn(format!("PHP {v} can't use MongoDB yet. Try again later: bhserve php mongodb {v}"));
    }
}

fn portable_php(v: &str) -> Done {
    // A program of a package is not ours to replace.
    if Path::new(&fpm(v)).exists() && !is_portable(v) {
        return no(format!("PHP {v} of this system is there, but not all it needs could be installed — see apt's words above, then try again"));
    }
    title(format!("Installing PHP {v}  (portable)"));
    let cpu = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
    let Some(name) = text(&format!("{PHP_BUILDS}/")).as_deref().and_then(|l| newest_build(l, v, cpu)) else {
        return no(format!("there is no portable PHP {v} for this computer ({cpu})"));
    };
    let d = Private::new()?;
    let packed = d.path("php.tar.gz");
    file(&format!("{PHP_BUILDS}/{name}"), &packed)?;
    let inside = asked("tar", &["-tzf", &packed]).0;
    let Some(entry) = inside.lines().find(|l| *l == "php-fpm" || l.ends_with("/php-fpm")).filter(|l| !l.starts_with('-')) else {
        return no(format!("{name} has no php-fpm in it"));
    };
    take(program("tar").args(["-xzOf", &packed, "--", entry]), &d, &portable(v))?;
    if !quiet("ln", &["-sfn", &portable(v), &fpm(v)]) {
        return no(format!("{} can't be made", fpm(v)));
    }
    ok(format!("PHP {v} installed (portable, {name})"));
    Ok(())
}
/// `php-8.4.23-fpm-linux-aarch64.tar.gz`, the highest one.
fn newest_build(page: &str, v: &str, cpu: &str) -> Option<String> {
    let (begin, end) = (format!("php-{v}."), format!("-fpm-linux-{cpu}.tar.gz"));
    let newest = page.split(&begin).skip(1).filter_map(|r| r.split_once(&end)?.0.parse::<u32>().ok()).max()?;
    Some(format!("{begin}{newest}{end}"))
}

/// What a program writes becomes the program `to`. No archive can put anything anywhere else this way.
fn take(from: &mut Command, d: &Private, to: &str) -> Done {
    let new = d.path("program");
    let good = std::fs::File::create(&new).is_ok_and(|f| from.stdout(f).status().is_ok_and(|s| s.success()));
    match std::fs::read(&new) {
        Ok(all) if good && all.starts_with(b"\x7fELF") => write(to, &all, 0o755),
        _ => no("what was downloaded is no program for Linux"),
    }
}

/// Ondřej Surý makes the packages for all versions of PHP.
fn php_source() {
    let ubuntu = os("ID") == "ubuntu";
    let list = |ending: &str| -> Vec<std::path::PathBuf> {
        let all = std::fs::read_dir(SOURCES).into_iter().flatten().flatten().map(|f| f.path());
        all.filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains("ondrej") && n.contains("php") && n.ends_with(ending))).collect()
    };
    let name = os("VERSION_CODENAME");
    if !ubuntu {
        let there = std::fs::read_dir(SOURCES).into_iter().flatten().flatten().any(|f| f.file_name().to_string_lossy().to_lowercase().contains("sury"));
        if there || name.is_empty() {
            return;
        }
        apt_install(&["ca-certificates", "curl"]);
        let key = format!("{KEYS}/sury-php.gpg");
        if source("sury-php", "https://packages.sury.org/php/apt.gpg", &key, &format!("deb [signed-by={key}] https://packages.sury.org/php/ {name} main\n")).is_ok() {
            refresh(true);
        }
        return;
    }
    if list(".sources").is_empty() && list(".list").is_empty() && list(".bhdisabled").is_empty() {
        title("Adding Ondřej Surý's PHP packages");
        apt_install(&["software-properties-common", "ca-certificates"]);
        quiet("add-apt-repository", &["-y", "ppa:ondrej/php"]);
    }
    // Switched off by us because they had nothing for this Ubuntu then. They may have by now.
    for f in list(".bhdisabled") {
        let _ = std::fs::rename(&f, f.with_extension(""));
    }
    for f in [list(".sources"), list(".list")].concat() {
        if let Some((old, new)) = read(&f).and_then(|old| for_release(&old, &name).map(|new| (old, new))) {
            if old != new {
                let _ = write(&f, new.as_bytes(), 0o644);
            }
        }
    }
    let said = asked("apt-get", &apt_words(&["update"])).0.to_lowercase();
    let nothing = said.lines().any(|l| l.contains("ondrej") && (l.contains("404") || l.contains("does not have a release") || l.contains("no release file")));
    if nothing {
        warn(format!("Ondřej Surý has no PHP for '{name}' yet — Ubuntu's own packages are used"));
        for f in [list(".sources"), list(".list")].concat() {
            let mut off = f.clone().into_os_string();
            off.push(".bhdisabled");
            let _ = std::fs::rename(&f, off);
        }
        refresh(true);
    } else {
        refresh(false);
    }
}
/// The source for this release of Ubuntu: after an upgrade of the system it still names the old one.
fn for_release(text: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let line = |l: &str| {
        if l.trim_start().to_lowercase().starts_with("suites:") {
            return format!("{} {name}", l.split_once(':').map_or(l, |(k, _)| k).to_string() + ":");
        }
        let words: Vec<&str> = l.split(' ').collect();
        match words.iter().position(|w| w.trim_end_matches('/').ends_with("/ubuntu")) {
            Some(i) if words.get(i + 2) == Some(&"main") => words.iter().enumerate().map(|(n, w)| if n == i + 1 { name } else { w }).collect::<Vec<_>>().join(" "),
            _ => l.to_string(),
        }
    };
    Some(text.lines().map(line).collect::<Vec<_>>().join("\n") + "\n")
}

/// Packages of their makers: their key, and a line for apt that only believes this key.
pub fn source(name: &str, key_from: &str, key: &str, line: &str) -> Done {
    let d = Private::new()?;
    let new = d.path("key");
    file(key_from, &new)?;
    let text = std::fs::read(&new).unwrap_or_default();
    // Letters, or the bytes a public key begins with.
    if !(text.starts_with(b"-----BEGIN PGP PUBLIC KEY BLOCK-----") || matches!(text.first(), Some(0x98 | 0x99 | 0xc6))) || text.len() > 1 << 20 {
        return no(format!("{key_from} is no signing key"));
    }
    write(key, &text, 0o644)?;
    write(format!("{SOURCES}/{name}.list"), line.as_bytes(), 0o644)
}

/// phpMyAdmin, Adminer and WordPress need `mysqli`.
fn php_mysql(who: &Who, v: &str) -> Done {
    // As the user: a portable build is no package, and root need not run it to look.
    let there = || said(as_user(who, fpm(v)).arg("-m")).0.lines().any(|l| l.trim().eq_ignore_ascii_case("mysqli"));
    if is_portable(v) {
        // The first portable builds lacked it, and none can load it: only a newer build helps.
        if !there() {
            portable_php(v)?;
        }
    } else {
        if !installed(&format!("php{v}-mysql")) {
            from_apt(&format!("MySQL for PHP {v}"), &[&format!("php{v}-mysql")])?;
        }
        quiet("phpenmod", &["-v", v, "mysqli", "pdo_mysql"]);
    }
    if there() { Ok(()) } else { no(format!("PHP {v} still can't use MySQL (its extension mysqli does not load)")) }
}
fn php_mongodb(v: &str) -> Done {
    if is_portable(v) {
        return no(format!("PHP {v} is the portable build, which can't load the MongoDB extension"));
    }
    // It can be there and switched off.
    if !installed(&format!("php{v}-mongodb")) {
        from_apt(&format!("MongoDB for PHP {v}"), &[&format!("php{v}-cli"), &format!("php{v}-mongodb")])?;
    }
    quiet("phpenmod", &["-v", v, "mongodb"]);
    Ok(())
}

/// The loader lies in a folder of root: root's own `php` loads it too.
pub fn ioncube(versions: &[String]) -> Done {
    if loaders(versions)? == 0 { no("ionCube was not switched on for any PHP") } else { Ok(()) }
}
/// For how many it is on now.
fn loaders(versions: &[String]) -> Result<usize, Failed> {
    let folder = format!("{LIBRARY}/ioncube");
    let name = |v: &str| format!("ioncube_loader_lin_{v}.so");
    title("ionCube");
    let d = Private::new()?;
    let packed = d.path("loaders.zip");
    let cpu = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86-64" };
    if !is_program(Path::new("/usr/bin/unzip")) {
        apt_install(&["unzip"]);
    }
    file(&format!("{IONCUBE}/ioncube_loaders_lin_{cpu}.zip"), &packed)?;
    let (mut done, mut on) = (Ok(()), 0);
    for v in versions {
        if is_portable(v) {
            warn(format!("PHP {v} is the portable build, which can't load ionCube"));
            continue;
        }
        let places: Vec<String> = ["fpm", "cli"].iter().map(|s| format!("/etc/php/{v}/{s}/conf.d")).filter(|p| Path::new(p).is_dir()).collect();
        if places.is_empty() {
            warn(format!("PHP {v} is not installed"));
            continue;
        }
        if !asked("unzip", &["-Z1", &packed]).0.lines().any(|l| l == format!("ioncube/{}", name(v))) {
            info(format!("ionCube has no loader for PHP {v} yet"));
            continue;
        }
        let to = format!("{folder}/{}", name(v));
        let one = take(program("unzip").args(["-p", &packed, &format!("ioncube/{}", name(v))]), &d, &to).and_then(|()| {
            places.iter().try_for_each(|p| write(format!("{p}/00-bhserve-ioncube.ini"), format!("zend_extension={to}\n").as_bytes(), 0o644))
        });
        match one {
            Ok(()) => {
                on += 1;
                ok(format!("ionCube is on for PHP {v}"));
            }
            Err(e) => done = Err(e),
        }
    }
    done.map(|()| on)
}

// ── databases ───────────────────────────────────────────────────────────────
fn database(key: &str) -> Done {
    let (other, name) = if key == "mysql" { ("mariadb", "MariaDB") } else { ("mysql", "MySQL") };
    if has(other) {
        warn(format!("{name} is installed. Both can't be: it is removed now, and its files in /var/lib/mysql may have to be converted."));
    }
    from_apt(key, &[&package(key).unwrap_or_default()])?;
    local_only()?;
    quiet("systemctl", &["restart", key]);
    let client = if find("mariadb").is_some() { "mariadb" } else { "mysql" };
    let run = |sql: &str| quiet(client, &["-e", sql]);
    let ready = (0..20).any(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        run("SELECT 1")
    });
    // The user's programs log in as `root` without a password, as on macOS; only this computer reaches the server.
    let open = [
        "ALTER USER 'root'@'localhost' IDENTIFIED VIA mysql_native_password USING ''; FLUSH PRIVILEGES;",
        "ALTER USER 'root'@'localhost' IDENTIFIED WITH mysql_native_password BY ''; FLUSH PRIVILEGES;",
        "SET PASSWORD FOR 'root'@'localhost' = ''; FLUSH PRIVILEGES;",
    ];
    if !ready || !open.iter().any(|sql| run(sql)) {
        warn(format!("{key} runs, but its user root still wants a password or the system's own login"));
    }
    // BHServe starts it when it is wanted.
    quiet("systemctl", &["disable", key]);
    Ok(())
}
fn local_only() -> Done {
    let Some(folder) = ["/etc/mysql/mariadb.conf.d", "/etc/mysql/mysql.conf.d"].iter().find(|d| Path::new(d).is_dir()) else { return Ok(()) };
    let file = format!("{folder}/99-bhserve.cnf");
    if read(&file).is_some_and(|t| t.contains("127.0.0.1")) {
        return Ok(());
    }
    write(file, b"# BHServe - only this computer reaches the database (its root has no password)\n[mysqld]\nbind-address = 127.0.0.1\n", 0o644)
}

/// PostgreSQL asks Linux who somebody is, and only knows its own user `postgres`. The user gets an entry too.
fn postgres_user(who: &Who) {
    if who.is_root() || !is_program(Path::new("/usr/bin/psql")) {
        return;
    }
    let ran = quiet("systemctl", &["is-active", "--quiet", "postgresql"]);
    if !ran {
        quiet("systemctl", &["start", "postgresql"]);
    }
    let Some(postgres) = user("postgres") else { return };
    let ask = |sql: &str| said(as_user(&postgres, "/usr/bin/psql").args(["-qAtc", sql, "postgres"]));
    for _ in 0..20 {
        if ask("select 1").1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    // The name has no sign in it that means something in SQL: `Who` looked at it.
    if ask(&format!("select 1 from pg_roles where rolname='{}'", who.name)).0.trim() != "1" {
        match said(as_user(&postgres, "/usr/bin/createuser").args(["--superuser", "--", &who.name])) {
            (_, true) => ok(format!("PostgreSQL: {} can log in without a password (only on this computer)", who.name)),
            (why, _) => warn(format!("{} got no entry in PostgreSQL: {}", who.name, why.trim())),
        }
    }
    if !ran {
        quiet("systemctl", &["stop", "postgresql"]);
    }
}
fn user(name: &str) -> Option<Who> {
    let uid = asked("id", &["-u", "--", name]).0.trim().parse().ok()?;
    Who::of(uid).ok()
}

fn mongodb() -> Done {
    title(format!("Installing MongoDB {MONGODB}  (from MongoDB's own packages)"));
    let (id, part) = if os("ID") == "ubuntu" { ("ubuntu", "multiverse") } else { ("debian", "main") };
    let (name, cpu) = (os("VERSION_CODENAME"), asked("dpkg", &["--print-architecture"]).0.trim().to_string());
    let from = format!("https://repo.mongodb.org/apt/{id}");
    let list = format!("{from}/dists/{name}/mongodb-org/{MONGODB}/{part}/binary-{cpu}/Packages.gz");
    let answer = asked("curl", &["-q", "--proto", "=https", "--proto-redir", "=https", "-sSIL", "--connect-timeout", "10", "-m", "30", "--retry", "3", "-o", "/dev/null", "-w", "%{http_code}", "--", &list]).0;
    match answer.trim() {
        "200" => {}
        "403" | "404" => return no(format!("MongoDB has no packages for this system ({id} {name}, {cpu})")),
        _ => return no("couldn't reach MongoDB's server (repo.mongodb.org) — check the internet connection and try again"),
    }
    let key = format!("{KEYS}/bhserve-mongodb.asc");
    let major = MONGODB.split('.').next().unwrap_or(MONGODB);
    source("bhserve-mongodb", &format!("https://pgp.mongodb.com/server-{major}.asc"), &key, &format!("deb [arch={cpu} signed-by={key}] {from} {name}/mongodb-org/{MONGODB} {part}\n"))?;
    refresh(true);
    from_apt("mongodb", &["mongodb-org-server"])
}

// ── single programs of their makers ─────────────────────────────────────────
fn fnm() -> Done {
    title("Installing fnm (versions of Node)");
    let missing: Vec<&str> = ["unzip", "curl"].into_iter().filter(|p| find(p).is_none()).collect();
    if !missing.is_empty() {
        apt_install(&missing);
    }
    let name = if cfg!(target_arch = "aarch64") { "fnm-arm64.zip" } else { "fnm-linux.zip" };
    let d = Private::new()?;
    let packed = newest_from_github("Schniz/fnm", name, &d)?;
    take(program("unzip").args(["-p", &packed, "fnm"]), &d, "/usr/local/bin/fnm")?;
    ok("fnm installed");
    Ok(())
}

fn mailpit() -> Done {
    title("Installing Mailpit");
    let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
    let d = Private::new()?;
    let packed = newest_from_github("axllent/mailpit", &format!("mailpit-linux-{cpu}.tar.gz"), &d)?;
    // A new file, not the old one with new contents: Mailpit may be running.
    take(program("tar").args(["-xzOf", &packed, "--", "mailpit"]), &d, "/usr/local/bin/mailpit")?;
    mailpit_unit()?;
    ok("mailpit installed");
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_build() {
        let page = r#"<a href="/static-php-cli/bulk/php-8.4.9-fpm-linux-aarch64.tar.gz">php-8.4.9-fpm-linux-aarch64.tar.gz</a> php-8.4.23-fpm-linux-aarch64.tar.gz php-8.4.99-fpm-linux-x86_64.tar.gz php-8.4.50-cli-linux-aarch64.tar.gz php-8.40.1-fpm-linux-aarch64.tar.gz"#;
        assert_eq!(newest_build(page, "8.4", "aarch64").as_deref(), Some("php-8.4.23-fpm-linux-aarch64.tar.gz"));
        assert_eq!(newest_build(page, "8.3", "aarch64"), None);
        assert_eq!(newest_build("php-8.4../x-fpm-linux-aarch64.tar.gz", "8.4", "aarch64"), None);
    }

    #[test]
    fn a_source_for_this_release() {
        let one = "Types: deb\nURIs: https://ppa.launchpadcontent.net/ondrej/php/ubuntu/\nSuites: jammy\nComponents: main\n";
        assert_eq!(for_release(one, "noble").unwrap(), one.replace("jammy", "noble"));
        let old = "deb https://ppa.launchpadcontent.net/ondrej/php/ubuntu/ jammy main\n# deb-src https://ppa.launchpadcontent.net/ondrej/php/ubuntu/ jammy main\n";
        assert_eq!(for_release(old, "noble").unwrap(), old.replace("jammy", "noble"));
        assert_eq!(for_release(old, ""), None);
    }

    #[test]
    fn every_name_leads_somewhere() {
        for k in ["nginx", "httpd", "openlitespeed", "mariadb", "mysql", "mongodb", "redis", "memcached", "dnsmasq", "mkcert", "certutil", "mailpit", "fnm", "python", "php@8.4", "php-mysql@8.4", "php-mongodb@8.4", "postgresql@16"] {
            assert!(bhserve_admin::tasks::is_package(k), "{k}");
            assert!(package(k).is_some() || matches!(k, "fnm" | "mailpit"), "{k}");
        }
    }
}
