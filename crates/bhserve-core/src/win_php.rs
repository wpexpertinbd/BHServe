//! PHP on Windows: what it needs before a start, ionCube, the MongoDB extension, and repairing workers without ionCube.

use crate::change::Change;
use crate::extensions::{complaint, is_list, is_loaded, without_library, NEEDED};
use crate::win_get;
use crate::win_processes::{ask, remove, wait_for};
use crate::win_rules::php_port;
use crate::win_run::{make_folder, windows_folder, Done, Run};
use crate::{fetch, files, win_ini};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// PHP can't be loaded without it, and Windows only says so in a window for every single try.
const RUNTIME: &str = "vcruntime140.dll";
pub const NO_LOADER: &str = "ionCube has no loader for PHP";
/// UTF-8's mark, as the raw text has it.
const MARK: &str = "\u{ef}\u{bb}\u{bf}";

/// The makers' builds of the MongoDB extension for our PHP (NTS, x64).
const MONGODB: &[(&str, &str, &str)] = &[
    ("8.1", "2.5.11/php_mongodb-2.5.11-8.1-nts-vs16-x86_64.zip", "70667f1f34635cb01ef7780d97ec75565ccb95c95c7a13ac8e06dd5dae5426a7"),
    ("8.2", "2.6.0/php_mongodb-2.6.0-8.2-nts-vs16-x86_64.zip", "b5cf517ac4d3a0be0bcaebdce42fb6e9d2add8deed9b4806030d42a7b662ec41"),
    ("8.3", "2.6.0/php_mongodb-2.6.0-8.3-nts-vs16-x86_64.zip", "531f818ccb5f3b3db43521efc954d494697cac248740049ba3f74d1874145b3c"),
    ("8.4", "2.6.0/php_mongodb-2.6.0-8.4-nts-vs17-x86_64.zip", "935c5ecb6025ca0334f19a01521b51abaa37147fa69bca82c67e7c734f6c4bd5"),
    ("8.5", "2.6.0/php_mongodb-2.6.0-8.5-nts-vs17-x86_64.zip", "74dd79442cb1662c918812c05bfafabfb5821f815e518d64039df68c9c37d00f"),
    ("8.6", "2.6.0/php_mongodb-2.6.0-8.6-nts-vs18-x86_64.zip", "b61fd10e5ed661db86f55d583dc86ccb5535fd5f1261468a604e0dd0891904ea"),
];

/// The compiler a PHP was built with: ionCube has a loader for each.
fn compiler(version: &str) -> &'static str {
    match version.split_once('.').map(|(a, b)| (a.parse().unwrap_or(8), b.parse().unwrap_or(0))) {
        Some((..=7, _)) => "vc15",
        Some((8, ..=3)) => "vc16",
        _ => "vc17",
    }
}

impl Run {
    fn installed_php(&self, version: &str) -> Result<PathBuf, String> {
        self.php_exe(version).ok_or_else(|| format!("php {version} not installed — bhserve install php@{version}"))
    }

    // ── php.ini ─────────────────────────────────────────────────────────────

    /// The file this PHP reads; made when there is none.
    pub fn php_ini(&self, version: &str) -> Result<PathBuf, String> {
        let exe = self.installed_php(version)?;
        let folder = exe.parent().unwrap_or(Path::new(""));
        let ini = folder.join("php.ini");
        if !ini.is_file() {
            let brought = ["php.ini-development", "php.ini-production"].iter().find_map(|f| fs::read(folder.join(f)).ok());
            let text = brought.map(|b| win_ini::first(&win_ini::raw(&b))).unwrap_or_else(|| format!("; php.ini of PHP {version}\r\n"));
            save(&ini, &text)?;
        }
        Ok(ini)
    }
    fn read_ini(&self, version: &str) -> Result<(PathBuf, String), String> {
        let ini = self.php_ini(version)?;
        let text = files::bytes(&ini).map_err(|e| format!("could not read {}: {e}", ini.display()))?;
        if text.starts_with(&[0xff, 0xfe]) || text.starts_with(&[0xfe, 0xff]) {
            return Err(format!("{} is saved as UTF-16, which PHP can't read. Save it as UTF-8", ini.display()));
        }
        // Only read here: not everybody who asks has the lock.
        let text = win_ini::raw(&text);
        Ok((ini, text.strip_prefix(MARK).map(str::to_string).unwrap_or(text)))
    }
    /// Under the lock. The mark some editors put before UTF-8 goes: PHP takes it for a part of the first line.
    fn save_ini(&self, ini: &Path, was: &str, new: &str) -> Result<(), String> {
        let marked = || files::bytes(ini).is_ok_and(|b| win_ini::raw(&b).strip_prefix(MARK) == Some(was));
        if new == was && !marked() { Ok(()) } else { save(ini, new) }
    }

    /// Before every start. Only a missing runtime stops it: PHP also runs without the rest.
    pub fn php_prepare(&mut self, version: &str) -> Result<(), String> {
        let exe = self.installed_php(version)?;
        let folder = exe.parent().unwrap_or(Path::new("")).to_path_buf();
        if ![&folder, &windows_folder().join("System32")].iter().any(|d| d.join(RUNTIME).is_file()) {
            return Err(format!("php {version} can't start: the Microsoft Visual C++ runtime is missing ({RUNTIME}). Install it once with: bhserve install vcredist"));
        }
        let certificates = self.certificates();
        let done = self.read_ini(version).and_then(|(ini, text)| {
            let tmp = self.home("tmp");
            let sessions = tmp.join("php-sessions");
            // Without these PHP uses the TEMP of the program that started it.
            make_folder(Some(&sessions))?;
            let path = |p: &Path| p.to_string_lossy().into_owned();
            let folders = [("session.save_path", path(&sessions)), ("upload_tmp_dir", path(&tmp)), ("sys_temp_dir", path(&tmp))];
            let new = win_ini::prepared(&text, &|name| has_file(&exe, name), &folders, certificates.map(|c| path(&c)).as_deref(), &|p| Path::new(p).exists());
            self.save_ini(&ini, &text, &new)
        });
        if let Err(why) = done {
            self.report.warn(format!("php {version}: {why}"));
        }
        Ok(())
    }

    /// PHP for Windows has no list of certificate authorities with it: without one no https call works (curl error 60).
    /// No connection: the next start tries again.
    fn certificates(&mut self) -> Option<PathBuf> {
        let file = self.home("bin/cacert.pem");
        if !file.is_file() && !std::mem::replace(&mut self.asked_certificates, true) {
            let list = fetch::text_soon("https://curl.se/ca/cacert.pem").ok()?;
            if list.len() > 100_000 && list.contains("-----BEGIN CERTIFICATE-----") {
                save(&file, &win_ini::raw(list.as_bytes())).ok()?;
            }
        }
        Some(file).filter(|f| f.is_file())
    }

    /// Only one that runs: the others read it when they start.
    fn php_again(&mut self, version: &str) -> Result<bool, String> {
        if !self.php_running(version) {
            return Ok(false);
        }
        self.php_stop(version)?;
        self.php_start(version).map(|_| true)
    }
    pub fn php_reload(&mut self, version: &str) -> Done {
        Ok(if self.php_again(version)? { format!("php-cgi {version} reloaded") } else { format!("php {version} not running — changes apply on next start") })
    }

    /// One line for every version that is installed.
    pub fn php_status(&mut self) -> Done {
        let mut lines = Vec::new();
        for version in self.php_versions() {
            let exe = self.installed_php(&version)?;
            let named = !self.loaders(&version).is_empty();
            let mut c = self.php_command(&exe.with_file_name("php.exe"), &version);
            c.arg("-v");
            // Its complaints also have the name in them.
            let loaded = ask(c, "", Duration::from_secs(60)).text().contains("ionCube PHP Loader");
            let running = if self.php_running(&version) { "running" } else { "stopped" };
            lines.push(format!("{version:<8} {running:<8} ionCube: {}", if loaded { "loaded" } else if named { "configured" } else { "no" }));
        }
        let last = lines.pop().unwrap_or_else(|| "no PHP is installed".into());
        lines.iter().for_each(|l| self.report.ok(l));
        Ok(last)
    }

    // ── ionCube ─────────────────────────────────────────────────────────────

    /// The loader files PHP is told to use; empty: no ionCube here.
    pub fn loaders(&self, version: &str) -> Vec<String> {
        let own = self.php_exe(version).map(|e| e.with_file_name("php.ini"));
        let more = fs::read_dir(self.home("php/conf.d").join(version)).into_iter().flatten().flatten().map(|f| f.path());
        let all = own.into_iter().chain(more.filter(|p| p.extension().is_some_and(|e| e == "ini")));
        all.filter_map(|f| files::bytes(&f).ok()).flat_map(|b| win_ini::loaders(&win_ini::raw(&b))).collect()
    }
    /// Our PHP has no threads: not the file that ends with `_ts.dll`.
    fn loader_file(&self, version: &str) -> Option<PathBuf> {
        self.m.find(&format!("ioncube/nonts-{}", compiler(version)), &format!("ioncube_loader_win_{version}.dll"))
    }
    /// Get the loader when it is not there, and switch it on. Nothing of PHP is held up while it is downloaded.
    pub fn ioncube(&mut self, version: &str) -> Done {
        let exe = self.installed_php(version)?;
        let compiler = compiler(version);
        self.unlock();
        if version == "8.0" {
            return Err(format!("{NO_LOADER} {version}")); // its makers left this one out: no download can bring it
        }
        if self.loader_file(version).is_none() {
            win_get::ioncube_loaders(&self.m.home, compiler).map_err(|e| format!("the ionCube loader could not be downloaded ({compiler}): {e}"))?;
        }
        let file = self.loader_file(version).ok_or_else(|| format!("{NO_LOADER} {version}"))?;
        // An update of this PHP takes its php.ini along: not while we change it.
        let _one = win_get::one(&self.m.home, &format!("php-{version}"))?;
        self.lock()?;
        let (ini, text) = self.read_ini(version)?;
        let new = win_ini::with_loader(&text, &file.to_string_lossy());
        save(&ini, &new)?;
        // How older versions did it. It is read after OPcache, and the loader then refuses to work.
        let old = self.home("php/conf.d").join(version).join("00-ioncube.ini");
        if let Ok(bytes) = files::bytes(&old) {
            let rest = without_library(&win_ini::raw(&bytes), "ioncube_loader");
            if rest.trim().is_empty() { remove(&old) } else { save(&old, &rest)? }
        }
        if let Err(why) = self.loads(&exe, version, "ioncube") {
            if files::bytes(&ini).is_ok_and(|b| b == win_ini::bytes(&new)) {
                save(&ini, &text)?;
            }
            return Err(format!("PHP {version} can't load ionCube: {why}"));
        }
        self.report.ok(format!("ionCube enabled for php {version}: {}", file.display()));
        Ok(if self.php_again(version)? { format!("php-cgi {version} reloaded with ionCube") } else { format!("php {version} loads it at its next start") })
    }

    /// Do all the workers of this version have ionCube? Asked through the port the web server uses: each of them loads it
    /// by itself, right after a login some can fail, and a `php -v` says nothing about those that run.
    fn has_ioncube(&self, version: &str) -> bool {
        let page = self.home("tmp/_bh_icprobe.php");
        let text = "<?php echo extension_loaded('ionCube Loader') ? 'ICOK' : 'ICNO';";
        if make_folder(page.parent()).is_err() || fs::write(&page, text).is_err() {
            return true; // we can't ask: no reason to end a PHP that works
        }
        // Right after a start the first answer can take a moment.
        let first = std::cell::RefCell::new(None);
        let asked = || page_of(php_port(version), &page);
        wait_for(Duration::from_secs(10), || { *first.borrow_mut() = asked(); first.borrow().is_some() || !self.php_running(version) });
        let mut answers = 0;
        for said in std::iter::once(first.take()).chain((0..20).map(|_| asked())) {
            match said {
                Some(said) if !said.contains("ICOK") => return false,
                Some(_) => answers += 1,
                None if answers == 0 => return false,
                None => std::thread::sleep(Duration::from_millis(150)),
            }
        }
        answers > 0
    }

    /// Every active version that should have ionCube gets it: a missing file is downloaded again, workers without it are
    /// replaced once.
    pub fn php_heal(&mut self) -> Done {
        // Two at once would end each other's workers.
        let _one = files::lock(&self.m.home, "php-heal.lock").map_err(|e| format!("another repair can't be waited for: {e}"))?;
        let mut said = Vec::new();
        for version in self.active_php() {
            let named = self.loaders(&version);
            if self.php_exe(&version).is_none() || named.is_empty() {
                continue;
            }
            // It is no real program: a virus scanner can take it away.
            if named.iter().any(|f| Path::new(f).is_absolute() && !Path::new(f).is_file()) {
                self.heal_log(&format!("php {version}: its ionCube loader is gone, getting it again"));
                if let Err(e) = self.ioncube(&version) {
                    self.heal_log(&format!("php {version}: {e}"));
                }
                self.unlock();
            }
            let mut good = self.has_ioncube(&version);
            if !good && !crate::win_all::windows_is_ending() {
                self.heal_log(&format!("php {version}: workers without ionCube, starting it again"));
                self.lock()?;
                if let Err(e) = self.php_stop(&version).and_then(|_| self.php_start(&version)) {
                    self.heal_log(&e);
                }
                self.unlock();
                good = self.has_ioncube(&version);
            }
            said.push(format!("PHP {version} {}", if good { "✓" } else { "✗" }));
        }
        let text = if said.is_empty() { "No PHP version has ionCube configured.".to_string() } else { said.join("   ") };
        self.heal_log(&text);
        Ok(text)
    }
    fn heal_log(&self, text: &str) {
        // SAFETY: a structure of plain numbers, which Windows fills.
        let t = unsafe {
            let mut t = std::mem::zeroed();
            GetLocalTime(&mut t);
            t
        };
        let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} [{}] {text}\r\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, std::process::id());
        let file = fs::create_dir_all(self.home("logs")).and_then(|()| fs::OpenOptions::new().append(true).create(true).open(self.home("logs/php-heal.log")));
        let _ = file.and_then(|mut f| f.write_all(line.as_bytes()));
    }

    // ── MongoDB ─────────────────────────────────────────────────────────────

    pub fn php_mongodb(&mut self, version: &str) -> Done {
        let exe = self.installed_php(version)?;
        // An update of this PHP takes its extensions and php.ini along: not in the middle of this.
        self.unlock();
        let _one = win_get::one(&self.m.home, &format!("php-{version}"))?;
        let library = exe.with_file_name("ext").join("php_mongodb.dll");
        let (ini, text) = self.read_ini(version)?;
        let done = format!("PHP {version} can use MongoDB");
        // Asked, not only read: the line can name a file that is gone.
        if library.is_file() && win_ini::has_extension(&text, "mongodb") && is_loaded(&self.modules(&exe, version, &[]), "mongodb") {
            return Ok(done);
        }
        let (_, file, sum) = MONGODB.iter().find(|(v, ..)| *v == version).ok_or_else(|| format!("PHP's MongoDB extension needs PHP 8.1 or newer (this is {version})"))?;
        // One that is there can be damaged, or is from another build: then it does not help to keep it.
        if !library.is_file() || !is_loaded(&self.modules(&exe, version, &["-d", "extension=mongodb"]), "mongodb") {
            win_get::php_mongodb(&self.m.home, file, sum, &library, &format!("php-mongodb-{version}"))
                .map_err(|e| format!("PHP {version} did not get its MongoDB extension: {e}"))?;
        }
        self.lock()?;
        let (_, text) = self.read_ini(version)?;
        let new = if win_ini::has_extension(&text, "mongodb") { text.clone() } else { win_ini::with_extension(&text, "mongodb") };
        self.save_ini(&ini, &text, &new)?;
        if let Err(why) = self.loads(&exe, version, "mongodb") {
            // Never leave a PHP that complains at every start. What the user wrote in the meantime stays.
            if new != text && files::bytes(&ini).is_ok_and(|b| b == win_ini::bytes(&new)) {
                save(&ini, &text)?;
            }
            return Err(format!("PHP {version} can't load the MongoDB extension: {why} ({})", library.display()));
        }
        self.php_again(version)?;
        Ok(done)
    }
    /// Is there a MongoDB extension for this version?
    pub fn mongodb_for(version: &str) -> bool {
        MONGODB.iter().any(|(v, ..)| *v == version)
    }

    // ── extensions ──────────────────────────────────────────────────────────

    /// What `php -m` says, asked with the settings the workers have. Its complaints are in it too.
    pub fn modules(&self, exe: &Path, version: &str, more: &[&str]) -> String {
        let mut c = self.php_command(&exe.with_file_name("php.exe"), version);
        c.args(["-d", "display_errors=1", "-d", "display_startup_errors=1", "-d", "html_errors=0"]).args(more).arg("-m");
        ask(c, "", Duration::from_secs(60)).text()
    }
    /// Does PHP load it? If not: why. A virus scanner can hold a file that has just come for a moment.
    fn loads(&self, exe: &Path, version: &str, name: &str) -> Result<(), String> {
        let mut said = self.modules(exe, version, &[]);
        for _ in 0..2 {
            if !is_loaded(&said, name) {
                std::thread::sleep(Duration::from_secs(2));
                said = self.modules(exe, version, &[]);
            }
        }
        if is_loaded(&said, name) { Ok(()) } else { Err(complaint(&said, name)) }
    }

    /// What sites need and this PHP has, but did not load: on. PHP is asked afterwards, and what it can't load goes off
    /// again: never leave a PHP that complains at every start.
    pub fn php_extensions(&mut self, version: &str) -> Done {
        let exe = self.installed_php(version)?;
        self.unlock();
        let _one = win_get::one(&self.m.home, &format!("php-{version}"))?;
        self.lock()?;
        let (ini, first) = self.read_ini(version)?;
        let before = self.modules(&exe, version, &[]);
        if !is_list(&before) {
            return Err(format!("PHP {version} can't say which extensions it has: {}", complaint(&before, "")));
        }
        // A first start switches some on too, without asking PHP: here, so that they can go off again and stay off.
        self.php_prepare(version)?;
        let (_, text) = self.read_ini(version)?;
        let missing = |name: &str| has_file(&exe, name) && !is_loaded(&before, name);
        let new = win_ini::with_needed(&text, &missing);
        self.save_ini(&ini, &text, &new)?;
        let said = if new == first { before.clone() } else { self.modules(&exe, version, &[]) };
        let all = || NEEDED.into_iter().chain(["opcache"]);
        let (good, bad): (Vec<&str>, Vec<&str>) = all().filter(|n| missing(n)).partition(|n| is_loaded(&said, n));
        // One that was on before is the user's. A PHP that does not run at all does not say which one it was.
        let off: Vec<&str> = if is_list(&said) { bad.clone() } else { all().collect() };
        let back = off.into_iter().filter(|n| !win_ini::is_on(&first, n)).fold(new.clone(), |t, n| win_ini::without_extension(&t, n));
        if back != new && files::bytes(&ini).is_ok_and(|b| b == win_ini::bytes(&new)) {
            save(&ini, &back)?;
        }
        for name in &bad {
            self.report.warn(format!("PHP {version} can't load {name}: {}", complaint(&said, name)));
        }
        // gd was gd2 up to PHP 7.
        let gone: Vec<&str> = NEEDED.into_iter().filter(|n| *n != "gd2" && !is_loaded(&said, n) && !has_file(&exe, n) && !(*n == "gd" && has_file(&exe, "gd2"))).collect();
        if !gone.is_empty() {
            self.report.warn(format!("PHP {version} has no file for: {} — click Update / reinstall for it", gone.join(", ")));
        }
        if good.is_empty() {
            return Ok(format!("PHP {version} has {} extensions sites need", if bad.is_empty() && gone.is_empty() { "all the" } else { "the other" }));
        }
        self.php_again(version)?;
        Ok(format!("PHP {version} has more extensions now: {}", good.join(", ")))
    }
}

/// Did PHP come with a file for this extension?
fn has_file(exe: &Path, name: &str) -> bool {
    ["php_", ""].iter().any(|p| exe.with_file_name("ext").join(format!("{p}{name}.dll")).is_file())
}

/// `text` is a raw one, see [`win_ini`].
fn save(file: &Path, text: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("could not write {}: {e}", file.display());
    make_folder(file.parent())?;
    let mut c = Change::default();
    c.write_bytes(file, &win_ini::bytes(text)).map_err(failed)?;
    c.keep();
    Ok(())
}

/// Ask PHP for a page as a web server does (FastCGI). None: nobody answers there.
fn page_of(port: u16, page: &Path) -> Option<String> {
    let record = |kind: u8, data: &[u8]| {
        let size = u16::try_from(data.len()).unwrap_or(0).to_be_bytes();
        [&[1, kind, 0, 1][..], &size, &[0, 0], data].concat()
    };
    let mut names = Vec::new();
    let file = page.to_string_lossy().replace('\\', "/");
    for (k, v) in [("SCRIPT_FILENAME", file.as_str()), ("REQUEST_METHOD", "GET"), ("SERVER_PROTOCOL", "HTTP/1.1"), ("GATEWAY_INTERFACE", "CGI/1.1"), ("SCRIPT_NAME", "/_bh_icprobe.php"), ("QUERY_STRING", "")] {
        for part in [k, v] {
            // A long one has its size in four bytes, with the highest bit set.
            let size = u32::try_from(part.len()).ok()?;
            if size < 128 { names.push(size as u8) } else { names.extend((size | 0x8000_0000).to_be_bytes()) }
        }
        names.extend(k.as_bytes());
        names.extend(v.as_bytes());
    }
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(&[record(1, &[0, 1, 0, 0, 0, 0, 0, 0]), record(4, &names), record(4, &[]), record(5, &[])].concat()).ok()?;
    let mut said = Vec::new();
    let until = Instant::now() + Duration::from_secs(15);
    // The answer is four letters: whatever sends without end is not our page.
    while said.len() < 100_000 && Instant::now() < until {
        let mut head = [0; 8];
        if s.read_exact(&mut head).is_err() {
            break;
        }
        let [_, kind, _, _, a, b, more, _] = head;
        let size = usize::from(u16::from_be_bytes([a, b]));
        let mut data = vec![0; size + usize::from(more)];
        if s.read_exact(&mut data).is_err() || kind == 3 {
            break;
        }
        if kind == 6 {
            said.extend(data.get(..size).unwrap_or_default());
        }
    }
    (!said.is_empty()).then(|| String::from_utf8_lossy(&said).into_owned())
}
