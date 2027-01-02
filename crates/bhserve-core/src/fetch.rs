//! Downloads, and putting them in the place of what is there. Shared by all systems; the commands are in `get.rs` (macOS
//! and Linux) and `win_get.rs`.
//!
//! curl and tar (macOS, Linux: unzip) do the work. On Windows they are Microsoft's own, signed programs: a virus scanner
//! that sees BHServe itself fetch programs from the internet takes it for malware.
//!
//! What is in use is only replaced by something that is complete: the new files are made beside it, looked at, and then
//! the folders change their names.

use crate::web_files;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const AGENT: &str = "BHServe/0.1 (+https://github.com/wpexpertinbd/BHServe)";

/// How a server wants to be asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum As {
    BHServe,
    /// Some (MySQL's) refuse every name they don't know.
    #[cfg(any(windows, test))]
    Curl,
}

#[cfg(windows)]
fn program(name: &str) -> Command {
    // Windows' own ones, not what else is called curl or tar in PATH.
    crate::win_processes::quiet(&crate::win_run::windows_folder().join("System32").join(format!("{name}.exe")))
}
#[cfg(unix)]
fn program(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env("LC_ALL", "C");
    c
}

/// Run it to its end: what it printed, or why it failed.
fn output(mut c: Command, name: &str) -> Result<Vec<u8>, String> {
    let out = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().map_err(|e| format!("{name} can't be started: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let why = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("no reason given");
    Err(format!("{name}: {}", why.trim_start_matches(&format!("{name}: "))))
}

/// https only, also where a server sends us on to.
fn curl(url: &str, who: As) -> Result<Command, String> {
    if !url.starts_with("https://") {
        return Err(format!("not a safe address: {url}"));
    }
    let mut c = program("curl");
    c.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "30", "--retry", "3", "--retry-delay", "2"]);
    if who == As::BHServe {
        c.args(["-A", AGENT]);
    }
    Ok(c)
}

/// A small page or list.
pub fn text(url: &str) -> Result<String, String> {
    let mut c = curl(url, As::BHServe)?;
    c.args(["--max-time", "30", "--max-filesize", "33554432"]).arg(url);
    output(c, "curl").map(|b| String::from_utf8_lossy(&b).into_owned())
}
pub fn json(url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(&text(url)?).map_err(|e| format!("{url} gave no usable answer: {e}"))
}

/// Something a start can do without: it must not hold it up for long.
#[cfg(windows)]
pub fn text_soon(url: &str) -> Result<String, String> {
    let mut c = curl(url, As::BHServe)?;
    c.args(["--connect-timeout", "5", "--max-time", "20", "--retry", "0", "--max-filesize", "4194304"]).arg(url);
    output(c, "curl").map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// A file, however long it takes, as long as something still comes. Nothing is left when it fails.
pub fn file(url: &str, to: &Path, who: As) -> Result<(), String> {
    make_folder(to.parent())?;
    let mut c = curl(url, who)?;
    c.args(["--speed-limit", "2048", "--speed-time", "30", "-o"]).arg(to).arg(url);
    let done = output(c, "curl").and_then(|_| match fs::metadata(to) {
        Ok(m) if m.len() > 0 => Ok(()),
        _ => Err(format!("nothing came from {url}")),
    });
    done.inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

/// Is it the file its makers meant? `sha`: 64 letters and numbers.
pub fn check(file: &Path, sha: &str) -> Result<(), String> {
    let read = || -> io::Result<String> {
        let (mut f, mut sum, mut part) = (fs::File::open(file)?, Sha256::new(), vec![0; 1 << 16]);
        loop {
            match f.read(&mut part)? {
                0 => break,
                n => sum.update(part.get(..n).unwrap_or_default()),
            }
        }
        Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
    };
    match read() {
        Ok(is) if is.eq_ignore_ascii_case(sha) => Ok(()),
        Ok(_) => Err("the download is not what its makers published (wrong checksum), nothing was installed".into()),
        Err(e) => Err(format!("{} can't be read: {e}", file.display())),
    }
}

/// Unpack into a folder. `without`: names that are left out (Windows only).
pub fn unpack(archive: &Path, to: &Path, without: &[&str]) -> Result<(), String> {
    make_folder(Some(to))?;
    #[cfg(windows)]
    {
        let mut c = program("tar");
        for name in without {
            c.args(["--exclude", name]); // before -f, or it does nothing
        }
        c.arg("-xf").arg(archive).arg("-C").arg(to);
        output(c, "tar").map(drop)
    }
    #[cfg(unix)]
    {
        let _ = without;
        let mut c = program("unzip");
        c.arg("-oq").arg(archive).arg("-d").arg(to);
        output(c, "unzip").map(drop).map_err(|e| if e.contains("cannot find") { "the download was cut off, or is not the right file".into() } else { e })
    }
}

// ── folders ─────────────────────────────────────────────────────────────────

pub fn make_folder(dir: Option<&Path>) -> Result<(), String> {
    dir.map_or(Ok(()), |d| fs::create_dir_all(d).map_err(|e| format!("could not make {}: {e}", d.display())))
}
/// Its neighbour with another ending: `phpmyadmin` → `phpmyadmin.new`.
pub fn beside(dir: &Path, ending: &str) -> PathBuf {
    let mut name = dir.as_os_str().to_owned();
    name.push(ending);
    name.into()
}
/// A folder with everything in it; a link itself, never what it points to. Not there: fine.
pub fn delete(dir: &Path) -> Result<(), String> {
    let done = match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_symlink() => fs::remove_file(dir).or_else(|_| fs::remove_dir(dir)),
        Ok(m) if m.is_file() => fs::remove_file(dir),
        Ok(_) => fs::remove_dir_all(dir),
    };
    done.map_err(|e| format!("could not delete {}: {e}", dir.display()))
}
/// The same, when it has to be gone to go on.
fn delete_for_sure(dir: &Path) -> Result<(), String> {
    let mut tries = TRIES;
    loop {
        match delete(dir) {
            Err(_) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            done => return done,
        }
    }
}
/// On Windows others still use files that were just written or tried out: a virus scanner, and on an ARM computer the service
/// that translates Intel programs (XtaCache), which needs more than 5 seconds for a whole PHP. Half a minute.
const TRIES: u32 = if cfg!(windows) { 60 } else { 0 };
pub fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let mut tries = TRIES;
    loop {
        match fs::rename(from, to) {
            Err(e) if tries > 0 && e.kind() != ErrorKind::NotFound => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            done => return done.map_err(|e| format!("could not put {} in place: {e}", to.display())),
        }
    }
}

/// A folder that gets new contents. `fresh`: where they are made; it is gone when this is dropped.
pub struct Place {
    pub dir: PathBuf,
    pub fresh: PathBuf,
    old: PathBuf,
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = delete(&self.fresh);
    }
}
impl Place {
    /// In BHServe's own folder.
    pub fn new(dir: &Path) -> Place {
        Place { dir: dir.into(), fresh: beside(dir, ".new"), old: beside(dir, ".old") }
    }
    /// Among the user's sites (Windows): these begin with a point, which no site's name does.
    #[cfg(any(windows, test))]
    pub fn among_sites(dir: &Path) -> Place {
        let name = |ending: &str| dir.with_file_name(format!(".bhserve-{}-{ending}", dir.file_name().unwrap_or_default().to_string_lossy()));
        Place { dir: dir.into(), fresh: name("new"), old: name("old") }
    }
    /// An earlier swap was cut off between its two renames: the old folder comes back.
    pub fn mend(&self) -> Result<(), String> {
        if fs::symlink_metadata(&self.dir).is_err() && self.old.is_dir() { rename(&self.old, &self.dir) } else { Ok(()) }
    }
    /// An empty `fresh`, without what an earlier try left.
    pub fn clear(&self) -> Result<(), String> {
        delete_for_sure(&self.fresh)?;
        make_folder(Some(&self.fresh))
    }
    /// `from` (`fresh`, or a folder in it) takes the place of `dir`, which comes back when that does not work.
    pub fn swap(&self, from: &Path) -> Result<(), String> {
        self.swap_and(from, |_, _| Ok(()))
    }
    /// `bring(old, new)`: what the user has in there comes along. Until that is done the old folder stays.
    pub fn swap_and(&self, from: &Path, bring: impl Fn(&Path, &Path) -> Result<(), String>) -> Result<(), String> {
        let (dir, old) = (&self.dir, &self.old);
        self.mend()?;
        // One that was cut off before it had brought everything.
        bring(old, dir)?;
        delete_for_sure(old)?;
        let had = fs::symlink_metadata(dir).is_ok();
        if had {
            rename(dir, old)?;
        }
        if let Err(why) = rename(from, dir) {
            return match if had { rename(old, dir) } else { Ok(()) } {
                Ok(()) => Err(why),
                Err(also) => Err(format!("{why}; and {also} (the old files are in {})", old.display())),
            };
        }
        bring(old, dir).map_err(|why| format!("the new files are in {}, but not all of your own: {why} (they are in {})", dir.display(), old.display()))?;
        let _ = delete(old); // a file still in use: the next time
        Ok(())
    }
}

/// Copy a folder's contents into another one. `over`: files that are there already are replaced. Otherwise a file that is
/// there counts as whole, so half of one never gets its name.
pub fn copy_into(from: &Path, to: &Path, over: bool) -> Result<(), String> {
    make_folder(Some(to))?;
    let list = fs::read_dir(from).map_err(|e| format!("{} can't be read: {e}", from.display()))?;
    for f in list {
        let f = f.map_err(|e| format!("{} can't be read: {e}", from.display()))?;
        let (a, b) = (f.path(), to.join(f.file_name()));
        if a.is_dir() {
            copy_into(&a, &b, over)?;
        } else if over {
            fs::copy(&a, &b).map_err(|e| format!("could not write {}: {e}", b.display()))?;
        } else if fs::symlink_metadata(&b).is_err() {
            // A name that no file of the user has.
            let half = to.join(format!(".bhserve-{}.part", std::process::id()));
            fs::copy(&a, &half).and_then(|_| fs::rename(&half, &b)).map_err(|e| {
                let _ = fs::remove_file(&half);
                format!("could not write {}: {e}", b.display())
            })?;
        }
    }
    Ok(())
}

/// A folder for the files of one download, gone when it is dropped.
pub struct Work(pub PathBuf);
impl Work {
    /// Only one of us works under a name at a time (the callers hold a lock): others are left from one that was cut off.
    pub fn new(home: &Path, name: &str) -> Result<Work, String> {
        let (all, start) = (home.join("tmp"), format!("get-{name}-"));
        for f in fs::read_dir(&all).into_iter().flatten().flatten() {
            let number = f.file_name().to_str().and_then(|n| n.strip_prefix(&start)).is_some_and(|n| n.parse::<u32>().is_ok());
            if number {
                let _ = delete(&f.path());
            }
        }
        let dir = all.join(format!("{start}{}", std::process::id()));
        make_folder(Some(&dir))?;
        Ok(Work(dir))
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = delete(&self.0);
    }
}

// ── phpMyAdmin, Adminer, WordPress ──────────────────────────────────────────

/// Where phpMyAdmin's own list can't be read, and for a first install on macOS and Linux.
pub const PHPMYADMIN: &str = "5.2.3";

/// Only numbers and points: it becomes part of an address and of a folder's name.
pub fn is_version(v: &str) -> bool {
    !v.is_empty() && v.starts_with(|c: char| c.is_ascii_digit()) && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}
pub fn newest_phpmyadmin() -> Result<String, String> {
    let all = json("https://www.phpmyadmin.net/home_page/version.json")?;
    let v = all.get("version").and_then(|v| v.as_str()).filter(|v| is_version(v));
    v.map(str::to_string).ok_or_else(|| "phpMyAdmin's newest version is unknown".into())
}

/// Its config.inc.php comes along: the user may have changed it. So do files of the user. `config`: writes one where
/// there was none.
pub fn phpmyadmin(home: &Path, version: &str, place: &Place, config: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let work = Work::new(home, "phpmyadmin")?;
    let zip = work.0.join("pma.zip");
    let name = format!("phpMyAdmin-{version}-all-languages");
    let address = format!("https://files.phpmyadmin.net/phpMyAdmin/{version}/{name}.zip");
    file(&address, &zip, As::BHServe)?;
    check(&zip, text(&format!("{address}.sha256"))?.split_whitespace().next().unwrap_or_default())?;
    // Beside its place, not in our folder: that can be on another disk, where a folder can't just change its name.
    place.clear()?;
    unpack(&zip, &place.fresh, &[])?;
    let new = place.fresh.join(&name);
    if !new.join("index.php").is_file() {
        return Err("the phpMyAdmin download is not complete".into());
    }
    let (old, own) = (place.dir.join("config.inc.php"), new.join("config.inc.php"));
    if old.is_file() {
        fs::copy(&old, &own).map_err(|e| format!("could not keep phpMyAdmin's settings: {e}"))?;
    } else {
        config(&own)?;
    }
    // Its settings name these two: without them nobody gets in when the next step, which writes them again, does not come.
    for file in ["bhserve-signon.php", "bhserve-logout.php"] {
        if place.dir.join(file).is_file() {
            fs::copy(place.dir.join(file), new.join(file)).map_err(|e| format!("could not keep phpMyAdmin's login: {e}"))?;
        }
    }
    web_files::note(&new)?;
    place.swap_and(&new, web_files::bring_along)
}

fn has(file: &Path, text: &str) -> bool {
    fs::read(file).is_ok_and(|b| b.windows(text.len()).any(|w| w == text.as_bytes()))
}
/// `VERSION="5.4.1"` in Adminer's text: its MongoDB part must be of the same version.
fn adminer_version(text: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    text.match_indices("VERSION").find_map(|(i, w)| {
        let rest = text.get(i + w.len()..)?.trim_start_matches(' ').strip_prefix('=')?.trim_start_matches(' ').strip_prefix('"')?;
        rest.split_once('"').map(|(v, _)| v.to_string()).filter(|v| is_version(v))
    })
}
/// Adminer's MongoDB driver for this copy of Adminer, as a file.
fn adminer_driver(adminer: &Path, to: &Path) -> Result<(), String> {
    let version = fs::read(adminer).ok().and_then(|t| adminer_version(&t)).ok_or("unknown Adminer version")?;
    file(&format!("https://www.adminer.org/static/download/{version}/drivers/mongo.php"), to, As::BHServe)?;
    if has(to, "add_driver(\"mongo\"") { Ok(()) } else { Err("the download is not valid".into()) }
}
/// Adminer alone, the newest one.
pub fn adminer_page(to: &Path) -> Result<(), String> {
    file("https://www.adminer.org/latest.php", to, As::BHServe)?;
    if has(to, "adminer.org") { Ok(()) } else { Err("the Adminer download is not valid, nothing was changed".into()) }
}
/// adminer.php and its MongoDB part (mongo.php). The text in Ok: why the second one is not there.
#[cfg(unix)]
pub fn adminer(home: &Path, dir: &Path) -> Result<Option<String>, String> {
    let work = Work::new(home, "adminer")?;
    let (new, driver) = (work.0.join("adminer.php"), work.0.join("mongo.php"));
    adminer_page(&new)?;
    let mongo = adminer_driver(&new, &driver);
    // The driver of another version would break the page: it goes first and comes last.
    let (had, before) = (dir.join("mongo.php"), work.0.join("before.php"));
    let kept = had.is_file();
    if kept {
        fs::copy(&had, &before).map_err(|e| format!("{} can't be read: {e}", had.display()))?;
    }
    delete(&had)?;
    if let Err(why) = put(&new, &dir.join("adminer.php")) {
        return Err(if kept { put(&before, &had).err().map_or(why.clone(), |also| format!("{why}; and {also}")) } else { why });
    }
    Ok(mongo.and_then(|()| put(&driver, &dir.join("mongo.php"))).err())
}
pub fn adminer_mongo(home: &Path, dir: &Path) -> Result<(), String> {
    let work = Work::new(home, "adminer")?;
    let driver = work.0.join("mongo.php");
    adminer_driver(&dir.join("adminer.php"), &driver)?;
    put(&driver, &dir.join("mongo.php"))
}
/// One file in place of another, never half of it. The other disk again: first a copy beside it.
pub fn put(from: &Path, to: &Path) -> Result<(), String> {
    make_folder(to.parent())?;
    // In a site's folder: what doesn't end in .php would be shown as text.
    let near = beside(to, if to.extension().is_some_and(|e| e == "php") { ".new.php" } else { ".new" });
    fs::copy(from, &near).map_err(|e| format!("could not write {}: {e}", near.display()))?;
    rename(&near, to).inspect_err(|_| {
        let _ = fs::remove_file(&near);
    })
}

/// WordPress into a site's folder. `host`: another name for the database's computer. Ok(true): it wrote wp-config.php.
pub fn wordpress(home: &Path, root: &Path, database: &str, password: &str, host: Option<&str>) -> Result<bool, String> {
    // BHServe's own first page goes, and WordPress' from a try that was cut off; another one is a site of the user.
    let index = root.join("index.php");
    let free = || {
        let mine = fs::symlink_metadata(&index).is_ok() && !has(&index, "BHServe default page") && !has(&index, "wp-blog-header.php");
        if mine { Err(format!("{} belongs to another site, nothing was changed", index.display())) } else { Ok(()) }
    };
    free()?;
    let work = Work::new(home, "wordpress")?;
    let zip = work.0.join("wp.zip");
    file("https://wordpress.org/latest.zip", &zip, As::BHServe)?;
    unpack(&zip, &work.0, &[])?;
    let new = work.0.join("wordpress");
    // This file says "WordPress is there": only when all the others are.
    let (last, aside) = (new.join("wp-load.php"), work.0.join("wp-load.php"));
    rename(&last, &aside).map_err(|_| "the WordPress download is not complete".to_string())?;
    // What the user has in these stays: his themes and plugins, or the readme of his project. All else is WordPress' own,
    // and what is there of it can be from an older one that was cut off.
    let users = work.0.join("users");
    make_folder(Some(&users))?;
    for name in ["wp-content", "readme.html", "license.txt"].into_iter().filter(|n| new.join(n).exists()) {
        rename(&new.join(name), &users.join(name))?;
    }
    free()?; // the download took a while
    copy_into(&new, root, true)?;
    copy_into(&users, root, false)?;
    let config = root.join("wp-config.php");
    let mut own = !config.exists();
    if own {
        let sample = fs::read_to_string(new.join("wp-config-sample.php")).map_err(|e| format!("WordPress' sample settings can't be read: {e}"))?;
        // Without an answer the sample's own words stay: WordPress then makes keys of its own.
        let keys = text("https://api.wordpress.org/secret-key/1.1/salt/").unwrap_or_default();
        let made = work.0.join("wp-config.php");
        fs::write(&made, wp_config(&sample, database, password, host, &keys)).map_err(|e| format!("could not write {}: {e}", made.display()))?;
        // The keys took a while: the user can have saved his own meanwhile.
        own = !config.exists();
        if own {
            put(&made, &config)?;
        }
    }
    put(&aside, &root.join("wp-load.php")).map(|()| own)
}

fn wp_config(sample: &str, database: &str, password: &str, host: Option<&str>, keys: &str) -> String {
    let keys: Vec<&str> = keys.lines().filter(|l| l.starts_with("define(") && l.trim_end().ends_with(");")).collect();
    let password = format!("'{}'", password.replace('\\', "\\\\").replace('\'', "\\'"));
    let (mut text, mut done) = (String::new(), keys.len() < 8);
    let all = !done;
    for line in sample.split_inclusive('\n') {
        if all && line.contains("put your unique phrase here") {
            if !done {
                keys.iter().for_each(|k| text.push_str(&format!("{}\n", k.trim_end())));
                done = true;
            }
            continue;
        }
        // Each word stands on a line of its own, so a password that looks like one of them stays what it is.
        text.push_str(&if line.contains("'password_here'") {
            line.replace("'password_here'", &password)
        } else {
            match host {
                _ if line.contains("database_name_here") => line.replace("database_name_here", database),
                Some(h) if line.contains("DB_HOST") => line.replace("localhost", h),
                _ => line.replace("username_here", "root"),
            }
        });
    }
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bhserve-fetch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir(&d).unwrap();
        d
    }

    #[test]
    fn only_https() {
        for bad in ["http://a.test/x", "file:///etc/passwd", "-o/tmp/x", ""] {
            assert!(text(bad).is_err_and(|e| e.contains("not a safe address")), "{bad}");
        }
    }

    #[test]
    fn a_checksum() {
        let d = folder("sum");
        fs::write(d.join("a"), "abc").unwrap();
        let abc = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert!(check(&d.join("a"), abc).is_ok());
        assert!(check(&d.join("a"), &abc.replace('B', "C")).is_err());
        assert!(check(&d.join("a"), "").is_err() && check(&d.join("none"), abc).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_takes_the_place_of_another() {
        for place in [Place::new, Place::among_sites] {
            takes_the_place(place);
        }
    }
    fn takes_the_place(place: fn(&Path) -> Place) {
        let d = folder("swap");
        let place = place(&d.join("tool"));
        let (dir, fresh, old) = (place.dir.clone(), place.fresh.clone(), place.old.clone());
        let swap = |from: &Path, _: &Path| place.swap(from);
        let make = |p: &Path, text: &str| {
            fs::create_dir_all(p.join("sub")).unwrap();
            fs::write(p.join("sub/x"), text).unwrap();
        };
        let now = || fs::read_to_string(dir.join("sub/x")).unwrap_or_default();
        make(&fresh, "1");
        swap(&fresh, &dir).unwrap();
        assert_eq!((now().as_str(), fresh.exists(), old.exists()), ("1", false, false));
        make(&fresh, "2");
        make(&old, "0");
        swap(&fresh, &dir).unwrap();
        assert_eq!((now().as_str(), fresh.exists(), old.exists()), ("2", false, false));
        // Nothing to put there: what was there stays.
        assert!(swap(&fresh, &dir).is_err());
        assert_eq!((now().as_str(), old.exists()), ("2", false));
        // Cut off in the middle.
        fs::rename(&dir, &old).unwrap();
        assert!(swap(&fresh, &dir).is_err());
        assert_eq!(now(), "2");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn copies() {
        let d = folder("copy");
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::create_dir_all(d.join("t")).unwrap();
        fs::write(d.join("a/b/x"), "new").unwrap();
        fs::write(d.join("a/y"), "new").unwrap();
        fs::write(d.join("t/y"), "mine").unwrap();
        fs::write(d.join("t/z"), "mine").unwrap();
        let read = |f: &str| fs::read_to_string(d.join("t").join(f)).unwrap();
        copy_into(&d.join("a"), &d.join("t"), false).unwrap();
        assert_eq!([read("b/x"), read("y"), read("z")], ["new", "mine", "mine"]);
        copy_into(&d.join("a"), &d.join("t"), true).unwrap();
        assert_eq!([read("b/x"), read("y"), read("z")], ["new", "new", "mine"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn versions() {
        assert!(is_version("5.2.3") && is_version("5"));
        assert!(!is_version("") && !is_version("5.2/../x") && !is_version(".5") && !is_version("5 -o x"));
        assert_eq!(adminer_version(b"x\xff const VERSION = \"5.4.1\"; VERSION=\"6\"").as_deref(), Some("5.4.1"));
        assert_eq!(adminer_version(b"VERSION; VERSION=\"5.5.0\""), Some("5.5.0".into()));
        assert_eq!(adminer_version(b"VERSION=\"../x\""), None);
    }

    #[test]
    fn wordpress_settings() {
        let sample = "<?php\r\ndefine( 'DB_NAME', 'database_name_here' );\r\ndefine( 'DB_USER', 'username_here' );\r\ndefine( 'DB_PASSWORD', 'password_here' );\r\n\
                      define( 'DB_HOST', 'localhost' );\r\ndefine( 'AUTH_KEY', 'put your unique phrase here' );\r\ndefine( 'NONCE_SALT', 'put your unique phrase here' );\r\nend\r\n";
        let keys: String = (0..8).map(|i| format!("define('K{i}', '$1 & \\\\0 username_here');\n")).collect();
        let t = wp_config(sample, "shop", r"a'b\username_here", Some("127.0.0.1"), &keys);
        assert!(t.contains("'DB_NAME', 'shop'") && t.contains("'DB_USER', 'root'") && t.contains("'DB_HOST', '127.0.0.1'"));
        assert!(t.contains(r"'DB_PASSWORD', 'a\'b\\username_here' )"), "{t}");
        assert!(t.contains(&keys) && !t.contains("unique phrase") && t.ends_with("end\r\n"));
        // An error page instead of the keys.
        let t = wp_config(sample, "shop", "", None, "<html>");
        assert!(t.contains("'DB_PASSWORD', ''") && t.contains("'localhost'") && t.matches("unique phrase").count() == 2);
    }
}
