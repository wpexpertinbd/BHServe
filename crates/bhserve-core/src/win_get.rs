//! Downloading and unpacking on Windows. What is said about it, and which servers stop for it, is in win_install.rs.

use crate::fetch::{self, As, Place, Work, PHPMYADMIN};
use crate::win_processes::{ask, quiet, Machine};
use crate::win_rules::{find_program, is_php_key};
use crate::win_run::Run;
use crate::web_files::is_phpmyadmins;
use crate::win_sources::{program, python_newest, sources, Source};
use crate::windows::settings;
use crate::{files, win_ini, Ctx};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

type Done = Result<(), String>;

/// Two that write the same folder wait for each other. A step with the servers can follow while it is held, never the other
/// way round.
pub fn one(home: &Path, what: &str) -> Result<fs::File, String> {
    files::lock(home, &format!("get-{what}.lock")).map_err(|e| format!("another download of BHServe can't be waited for: {e}"))
}

/// The Adminer page alone, put at `to`.
pub fn adminer(home: &Path, to: &Path) -> Done {
    let _one = one(home, "adminer")?;
    let work = Work::new(home, "adminer")?;
    let new = work.0.join("adminer.php");
    fetch::adminer_page(&new)?;
    fetch::put(&new, to)
}
pub fn adminer_mongo(home: &Path, dir: &Path) -> Done {
    let _one = one(home, "adminer")?;
    fetch::adminer_mongo(home, dir)
}
pub fn wordpress(home: &Path, root: &Path, database: &str) -> Done {
    let _one = one(home, "wordpress")?;
    // An address, not a name: Windows tries IPv6 first for "localhost" and waits for it on every page.
    fetch::wordpress(home, root, database, &settings(home).root_password, Some("127.0.0.1")).map(drop)
}

// ── programs ────────────────────────────────────────────────────────────────

/// The newest build of a program, also in place of one that is there. `version`: of PHP. `ready` is called when the new
/// files are made and tried out, and a program can be running from the old ones: it ends that. If it can't, nothing changes.
pub fn install(ctx: &Ctx, key: &str, version: &str, ready: &mut dyn FnMut() -> Done) -> Done {
    if (key == "php") != is_php_key(&format!("php@{version}")) {
        return Err(format!("unknown PHP version '{version}'"));
    }
    let name = if version.is_empty() { key.to_string() } else { format!("{key}-{version}") };
    let name = name.as_str();
    let home = ctx.home.as_path();
    let (exe, shows) = program(key).ok_or("unknown program")?;
    let _one = one(home, name)?;
    let folder = if version.is_empty() { PathBuf::from(key) } else { Path::new(key).join(version) };
    let place = Place::new(&home.join("bin").join(&folder));
    place.mend()?;
    let old = Machine::new(ctx).find(&folder.to_string_lossy(), exe);
    let installed = old.is_some();
    let update = installed || place.dir.is_dir();
    // The version there is, or that last had the databases.
    let was = match key {
        "mysql" => mysql_version(old.as_deref(), &home.join("data"))?,
        "mariadb" => old.as_deref().and_then(|o| version_in(o, key)),
        _ => None,
    };
    let series = match key {
        "postgresql" => postgresql_series(&home.join("pgdata"))?,
        "mysql" => was.as_ref().and_then(|v| v.first()).map(u32::to_string),
        _ => None,
    };
    let work = Work::new(home, name)?;
    let mut tries = sources(key, series.as_deref().unwrap_or(version).trim(), installed)?;
    let mut why = Vec::new();
    let new = loop {
        if tries.is_empty() && key == "python" && why.len() == 1 {
            tries.extend(python_newest());
        }
        if tries.is_empty() {
            return Err(why.join("\n"));
        }
        match fill(key, exe, &tries.remove(0), &work.0, &place) {
            Ok(new) => break new,
            Err(e) => why.push(e),
        }
    };
    // A database server that is older than its databases does not start.
    if let (Some(was), Some(now)) = (was, version_in(&new, key)) {
        if now < was {
            return Err(format!("your {key} databases are from a newer version than the one to download, nothing was changed"));
        }
    }
    if update {
        // Another PHP's settings in our environment say nothing about this one.
        let mut c = if key == "php" { Run::new(ctx).php_command(&new, version) } else { quiet(&new) };
        c.arg(shows);
        let said = ask(c, "", Duration::from_secs(120));
        if !said.good {
            return Err(format!("the new {exe} does not run, the installed one stays: {}", said.text()));
        }
        ready()?;
    }
    // Nothing starts it from the old files between its stop and the new ones.
    let _servers = files::lock(home, "programs.lock").map_err(|e| format!("a start or stop can't be waited for: {e}"))?;
    let server = !matches!(key, "python" | "cloudflared" | "mkcert" | "fnm");
    if update && server && !Machine::new(ctx).running(&folder.to_string_lossy(), &[exe, "php-cgi.exe", "mariadbd.exe"]).is_empty() {
        return Err(format!("{key} was started again in the meantime, the installed one stays. Stop it, then update again"));
    }
    // Once more: the user can have changed his php.ini while this was downloaded.
    if key == "php" {
        php(&php_folder(&place.dir), &place.fresh)?;
    }
    place.swap(&place.fresh)
}
/// `...\mysql-9.7.1-winx64\bin\mysqld.exe`: 9, 7, 1
fn version_in(file: &Path, key: &str) -> Option<Vec<u32>> {
    let text = file.to_string_lossy().into_owned();
    let rest = text.rsplit_once(&format!("\\{key}-"))?.1;
    let version = rest.split(|c: char| !c.is_ascii_digit() && c != '.').next()?;
    version.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>().filter(|v| v.len() > 1)
}
/// The databases that are there say which PostgreSQL can open them. None: there are none.
fn postgresql_series(data: &Path) -> Result<Option<String>, String> {
    if list(data)?.is_empty() {
        return Ok(None);
    }
    let series = files::text(data.join("PG_VERSION")).map(|v| v.trim().to_string()).filter(|v| fetch::is_version(v));
    series.map(Some).ok_or_else(|| format!("{} doesn't say which PostgreSQL its databases need, nothing was changed", data.display()))
}
/// The version of the MySQL that is there, or that last had these databases. None: there are no databases.
fn mysql_version(server: Option<&Path>, data: &Path) -> Result<Option<Vec<u32>>, String> {
    if let Some(v) = server.and_then(|e| version_in(e, "mysql")) {
        return Ok(Some(v));
    }
    if list(data)?.is_empty() {
        return Ok(None);
    }
    // Since 8.4 a list of all versions, before that only the last one.
    let number = |text: &str| -> Option<Vec<u32>> {
        let version = text.split(|c: char| !c.is_ascii_digit() && c != '.').next()?;
        version.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>().filter(|v| v.len() > 1)
    };
    let history = files::text(data.join("mysql_upgrade_history")).and_then(|t| number(t.replace(' ', "").rsplit_once("\"version\":\"")?.1));
    let last = || files::text(data.join("mysql_upgrade_info")).and_then(|t| number(t.trim()));
    history.or_else(last).map(Some).ok_or_else(|| format!("{} doesn't say which MySQL its databases need, nothing was changed", data.display()))
}
/// What is in a folder; nothing when it is not there. What can't be read is an error: it would be lost without a word.
fn list(dir: &Path) -> Result<Vec<fs::DirEntry>, String> {
    match fs::read_dir(dir).and_then(|all| all.collect::<Result<Vec<_>, _>>()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        done => done.map_err(|e| format!("{} can't be read: {e}", dir.display())),
    }
}

/// Everything the new folder needs, and the program in it.
fn fill(key: &str, exe: &str, from: &Source, work: &Path, place: &Place) -> Result<PathBuf, String> {
    let fresh = &place.fresh;
    place.clear()?;
    // A program that is one file: curl puts it there, not we (see fetch.rs).
    let single = from.url.ends_with(".exe");
    let file = if single { fresh.join(exe) } else { work.join("download") };
    fetch::file(&from.url, &file, from.who())?;
    if let Some(sha) = &from.sha {
        fetch::check(&file, sha)?;
    }
    if !single {
        let without: &[&str] = match key {
            // About 1 GB, nearly all of it for its makers.
            "mongodb" => &["*.pdb", "mongos.exe", "*.ps1", "vc_redist*"],
            // A helper of the compiler that virus scanners don't like.
            _ => &["sizes.exe"],
        };
        fetch::unpack(&file, fresh, without)?;
    }
    let program = find_program(fresh, exe).ok_or_else(|| format!("{exe} is not in the download (incomplete, or removed by a virus scanner)"))?;
    match key {
        "php" => php(&php_folder(&place.dir), fresh)?,
        "mysql" | "mariadb" => my_ini(&place.dir, &program)?,
        "python" => python_packages(&place.dir, fresh)?,
        "memcached" => only(fresh, exe),
        _ => {}
    }
    Ok(program)
}

/// Unpacked by hand it can be one folder deeper.
fn php_folder(dir: &Path) -> PathBuf {
    find_program(dir, "php-cgi.exe").and_then(|exe| exe.parent().map(Path::to_path_buf)).unwrap_or_else(|| dir.to_path_buf())
}
/// The user's php.ini and own extensions come along to a new build of the same version.
fn php(old: &Path, new: &Path) -> Done {
    if !new.join("php-cgi.exe").is_file() {
        return Err("php-cgi.exe is not in the download (incomplete, or removed by a virus scanner)".into());
    }
    let (ini, own) = (old.join("php.ini"), new.join("php.ini"));
    let failed = |e: std::io::Error| format!("could not make php.ini: {e}");
    if ini.is_file() {
        take_along(&old.join("ext"), &new.join("ext"), &|_| true)?;
        // Libraries those extensions need, but not PHP's own icu files, which have their version in the name.
        take_along(old, new, &|n| !n.starts_with("icu"))?;
        let has = |name: &str| ["php_", ""].iter().any(|p| new.join("ext").join(format!("{p}{name}.dll")).is_file());
        return fs::write(&own, win_ini::for_new_build(&fs::read(&ini).map_err(failed)?, &has)).map_err(failed);
    }
    if !own.exists() {
        match fs::read(new.join("php.ini-development")) {
            Ok(text) => fs::write(&own, win_ini::first(&String::from_utf8_lossy(&text))).map_err(failed)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(failed(e)),
        }
    }
    Ok(())
}
/// The DLLs that are not in the new folder.
fn take_along(from: &Path, to: &Path, wanted: &dyn Fn(&str) -> bool) -> Done {
    for f in list(from)? {
        let (name, dest) = (f.file_name().to_string_lossy().to_lowercase(), to.join(f.file_name()));
        if name.ends_with(".dll") && wanted(&name) && !dest.exists() {
            fetch::make_folder(Some(to))?;
            fs::copy(f.path(), &dest).map_err(|e| format!("could not write {}: {e}", dest.display()))?;
        }
    }
    Ok(())
}

/// Settings the user (or BHServe) put into the server's own folder.
fn my_ini(old: &Path, server: &Path) -> Done {
    let (Some(ini), Some(to)) = (find_program(old, "my.ini"), server.parent().and_then(Path::parent)) else { return Ok(()) };
    fs::copy(ini, to.join("my.ini")).map(drop).map_err(|e| format!("could not keep my.ini: {e}"))
}

/// What the user installed with pip, when it is the same Python version.
fn python_packages(old: &Path, new: &Path) -> Done {
    // python313.dll says which one it is; python3.dll is in every folder.
    let home = |dir: &Path| -> Option<(PathBuf, String)> {
        let exe = find_program(dir, "python.exe")?;
        let dir = exe.parent()?.to_path_buf();
        let names = fs::read_dir(&dir).ok()?.flatten().map(|f| f.file_name().to_string_lossy().to_lowercase());
        let library = names.filter(|n| n.starts_with("python3") && n.ends_with(".dll") && n != "python3.dll").min_by_key(String::len)?;
        Some((dir, library))
    };
    let (Some((old, a)), Some((new, b))) = (home(old), home(new)) else { return Ok(()) };
    if a != b {
        return Ok(());
    }
    for part in ["Lib\\site-packages", "Scripts"] {
        let (from, to) = (old.join(part), new.join(part));
        for f in list(&from)? {
            let (path, dest) = (f.path(), to.join(f.file_name()));
            // pip is newer in the new build; its folders must not be there twice.
            let pip = path.is_dir() && f.file_name().to_string_lossy().to_lowercase().starts_with("pip");
            if pip || dest.exists() {
                continue;
            }
            if path.is_dir() {
                fetch::copy_into(&path, &dest, false)?;
            } else {
                fetch::make_folder(Some(&to))?;
                fs::copy(&path, &dest).map_err(|e| format!("could not keep {}: {e}", path.display()))?;
            }
        }
    }
    Ok(())
}

/// Its makers' small helpers make virus scanners nervous.
fn only(dir: &Path, exe: &str) {
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_lowercase();
        if f.path().is_dir() {
            only(&f.path(), exe);
        } else if name.ends_with(".exe") && name != exe {
            let _ = fs::remove_file(f.path());
        }
    }
}

// ── for PHP ─────────────────────────────────────────────────────────────────

/// The loaders for one compiler ("nonts": for a PHP without threads, which is what BHServe runs).
pub fn ioncube_loaders(home: &Path, vc: &str) -> Done {
    let _one = one(home, &format!("ioncube-{vc}"))?;
    ioncube(home, vc, &format!("ioncube-{vc}"))
}
fn ioncube(home: &Path, vc: &str, name: &str) -> Done {
    let place = Place::new(&home.join("bin").join("ioncube").join(format!("nonts-{vc}")));
    let work = Work::new(home, name)?;
    let zip = work.0.join("download");
    fetch::file(&format!("https://downloads.ioncube.com/loader_downloads/ioncube_loaders_win_nonts_{vc}_x86-64.zip"), &zip, As::BHServe)?;
    place.clear()?;
    fetch::unpack(&zip, &place.fresh, &["sizes.exe"])?;
    if !place.fresh.join("ioncube").is_dir() {
        return Err("the ionCube download has no loaders in it".into());
    }
    place.swap(&place.fresh)
}

pub fn php_mongodb(home: &Path, file: &str, sha: &str, to: &Path, name: &str) -> Done {
    let work = Work::new(home, name)?;
    let (zip, dir) = (work.0.join("download"), work.0.join("files"));
    fetch::file(&format!("https://github.com/mongodb/mongo-php-driver/releases/download/{file}"), &zip, As::BHServe)?;
    fetch::check(&zip, sha)?;
    fetch::unpack(&zip, &dir, &[])?;
    // It is named after its version in there.
    let is = |n: &str| n.starts_with("php_mongodb") && n.ends_with(".dll");
    let library = fs::read_dir(&dir).into_iter().flatten().flatten().find(|f| is(&f.file_name().to_string_lossy().to_lowercase()));
    fetch::put(&library.ok_or("the download has no extension in it")?.path(), to)
}

// ── phpMyAdmin ──────────────────────────────────────────────────────────────

pub fn phpmyadmin(ctx: &Ctx, dir: &Path) -> Done {
    let _one = one(&ctx.home, "phpmyadmin")?;
    let place = Place::among_sites(dir);
    place.mend()?;
    let empty = !dir.exists() || fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    if !empty && !is_phpmyadmins(dir) {
        return Err(format!("{} holds other files — move them somewhere else first, nothing was changed", dir.display()));
    }
    let version = fetch::newest_phpmyadmin().unwrap_or_else(|_| PHPMYADMIN.into());
    fetch::phpmyadmin(&ctx.home, &version, &place, |to| {
        let text = format!(
            "<?php\n$cfg['blowfish_secret'] = '{}';\n$i = 0; $i++;\n$cfg['Servers'][$i]['host'] = '127.0.0.1';\n$cfg['Servers'][$i]['port'] = '3306';\n\
             $cfg['Servers'][$i]['auth_type'] = 'cookie';\n$cfg['Servers'][$i]['AllowNoPassword'] = true;\n",
            random()?
        );
        fs::write(to, text).map_err(|e| format!("could not write phpMyAdmin's settings: {e}"))
    })
}
pub fn random() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    // SAFETY: the pointer and the length are those of `bytes`.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status != 0 {
        return Err("Windows gave no random numbers".into());
    }
    Ok(bytes.iter().map(|b| format!("{b:02X}")).collect())
}

// ── Node versions ───────────────────────────────────────────────────────────

/// What fnm says to these words. Only looking at the list needs no turn.
pub fn node(ctx: &Ctx, words: &[&str]) -> Result<String, String> {
    let _one = if words == ["list"] { None } else { Some(one(&ctx.home, "node")?) };
    let fnm = Machine::new(ctx).find("fnm", "fnm.exe").ok_or("fnm is not installed: bhserve install fnm")?;
    let dir = ctx.home.join("node");
    fetch::make_folder(Some(&dir))?;
    let mut c = quiet(&fnm);
    c.current_dir(&dir).env("FNM_DIR", &dir).args(words);
    let said = ask(c, "", Duration::from_secs(1800));
    if said.good { Ok(said.text()) } else { Err(format!("fnm {} failed: {}", words.join(" "), said.text())) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A folder of its own with these files; `new` beside it.
    fn folders(name: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("bhserve get {name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (file, text) in files {
            let file = dir.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        (dir.join("old"), dir.join("new"), dir)
    }

    #[test]
    fn an_update_of_php_keeps_settings_and_extensions() {
        let ini = "memory_limit = 3G\r\nextension=redis\r\nextension=curl\r\nextension=gone\r\nzend_extension = \"C:\\x\\ioncube.dll\"\r\n";
        let (old, new, dir) = folders("php", &[
            ("old/php.ini", ini), ("old/ext/php_redis.dll", "mine"), ("old/ext/php_curl.dll", "old"), ("old/libmine.dll", "mine"),
            ("old/icudt70.dll", "old"), ("new/ext/php_curl.dll", "new"), ("new/php.ini-development", "memory_limit = 128M\r\n"),
        ]);
        assert!(php(&old, &new).unwrap_err().contains("php-cgi.exe is not in the download"));
        fs::write(new.join("php-cgi.exe"), "").unwrap();
        php(&old, &new).unwrap();
        let read = |f: &str| fs::read_to_string(new.join(f)).unwrap();
        assert!(read("php.ini").contains(&ini.replace("extension=gone", ";extension=gone")), "{}", read("php.ini"));
        assert_eq!((read("ext/php_redis.dll"), read("ext/php_curl.dll"), read("libmine.dll")), ("mine".into(), "new".into(), "mine".into()));
        assert!(!new.join("icudt70.dll").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_update_of_python_keeps_packages() {
        let (old, new, dir) = folders("python", &[
            ("old/python/python.exe", ""), ("old/python/python3.dll", ""), ("old/python/python313.dll", ""),
            ("old/python/Lib/site-packages/flask/x.py", "f"), ("old/python/Lib/site-packages/pip-1.dist-info/x", ""),
            ("old/python/Scripts/flask.exe", "s"), ("new/python/python.exe", ""), ("new/python/python3.dll", ""),
            ("new/python/python314.dll", ""), ("new/python/Lib/site-packages/pip/x", ""),
        ]);
        let packages = new.join("python/Lib/site-packages");
        python_packages(&old, &new).unwrap();
        assert!(!packages.join("flask").exists(), "those of another Python version do not fit");
        fs::rename(new.join("python/python314.dll"), new.join("python/python313.dll")).unwrap();
        python_packages(&old, &new).unwrap();
        assert!(packages.join("flask/x.py").is_file() && new.join("python/Scripts/flask.exe").is_file());
        assert!(!packages.join("pip-1.dist-info").exists(), "one pip");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn databases_know_their_server() {
        let (old, new, dir) = folders("databases", &[
            ("old/mysql_upgrade_history", "{\"upgrade_history\":[{\"version\":\"8.4.0\"},{\"version\":\"9.1.0\",\"x\":1}]}"), ("new/PG_VERSION", "17\n"),
        ]);
        assert_eq!(mysql_version(None, &old), Ok(Some(vec![9, 1, 0])));
        assert_eq!(mysql_version(Some(Path::new("C:\\b\\mysql-9.7.1-winx64\\bin\\mysqld.exe")), &old), Ok(Some(vec![9, 7, 1])));
        assert_eq!(mysql_version(None, &dir.join("none")), Ok(None));
        assert!(mysql_version(None, &new).unwrap_err().contains("nothing was changed"));
        assert_eq!(postgresql_series(&new), Ok(Some("17".into())));
        assert!(postgresql_series(&old).unwrap_err().contains("nothing was changed"));
        fs::remove_dir_all(dir).unwrap();
    }
}
