//! What is downloaded as the user on macOS and Linux: phpMyAdmin, Adminer, WordPress, ionCube, PHP's MongoDB extension
//! (macOS), cloudflared (Linux), and the Node versions.
//!
//! A download takes a while, so every message is printed at once and as the user sees it. What Homebrew and apt install
//! is not here (`packages.rs`, `linux.rs`).

use crate::fetch::{self, As, Place, Work, PHPMYADMIN};
use crate::web_files::{has_phpmyadmin, is_adminer};
use crate::report::print;
use crate::{db, files};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Done = Result<(), String>;

fn say(text: &str) {
    print(text.as_bytes());
}
fn title(text: &str) {
    say(&format!("\n\x1b[1m{text}\x1b[0m\n"));
}
fn ok(text: &str) {
    say(&format!("  \x1b[32m✓\x1b[0m {text}\n"));
}
fn warn(text: &str) {
    say(&format!("  \x1b[33m!\x1b[0m {text}\n"));
}
fn info(text: &str) {
    say(&format!("  \x1b[2m{text}\x1b[0m\n"));
}

/// `fnm`: the program that has the Node versions.
pub fn run(home: &Path, fnm: &str, words: &[&str]) -> Done {
    let node = Node { fnm: fnm.into(), home };
    // Two that write the same folder wait for each other. Reading the list must not wait for a download.
    let _one = match words {
        ["node", "list" | "remote", ..] => None,
        [what, ..] => Some(files::lock(home, &format!("get-{what}.lock")).map_err(|e| format!("another download of BHServe can't be waited for: {e}"))?),
        [] => None,
    };
    match words {
        ["node", _, v, ..] if v.starts_with('-') && *v != "--json" => Err(format!("not a Node version: {v}")),
        ["phpmyadmin", how @ ("install" | "update")] => phpmyadmin(home, *how == "update"),
        ["adminer", how @ ("install" | "update"), mongo] => adminer(home, *how == "update", *mongo == "mongo"),
        ["wordpress", root, database] => wordpress(home, Path::new(root), database),
        #[cfg(target_os = "macos")]
        ["php-mongodb", version, bin, label, prefix] => php_mongodb(home, version, Path::new(bin), label, prefix),
        #[cfg(target_os = "linux")]
        ["cloudflared"] => cloudflared(home),
        ["node", "list"] => node.list(false),
        ["node", "list", "--json"] => node.list(true),
        ["node", "remote"] => node.remote(),
        ["node", "install", v] => node.install(v),
        ["node", "use", v] => node.choose(v),
        ["node", "uninstall", v] => node.uninstall(v),
        _ => Err(format!("BHServe does not know this download: {}", words.join(" "))),
    }
}

// ── web tools ───────────────────────────────────────────────────────────────

/// `update`: always a fresh copy of the newest one.
fn phpmyadmin(home: &Path, update: bool) -> Done {
    let dir = home.join("apps/phpmyadmin");
    let place = Place::new(&dir);
    place.mend()?;
    if !update && has_phpmyadmin(&dir) {
        ok(&format!("phpMyAdmin already present ({})", dir.display()));
        return Ok(());
    }
    let version = if update { fetch::newest_phpmyadmin().unwrap_or_else(|_| PHPMYADMIN.into()) } else { PHPMYADMIN.into() };
    title(&format!("Downloading phpMyAdmin {version}"));
    // Its settings are written by the next step (tools.rs).
    fetch::phpmyadmin(home, &version, &place, |_| Ok(()))?;
    ok(&format!("phpMyAdmin in {}", dir.display()));
    Ok(())
}

fn adminer(home: &Path, update: bool, mongo: bool) -> Done {
    let dir = home.join("apps/adminer");
    let without = |why: Option<String>| {
        if let Some(why) = why {
            warn(&format!("couldn't download Adminer's MongoDB part ({why}) — the other databases work"));
        }
    };
    if !update && (dir.join("adminer.php").is_file() || is_adminer(&dir.join("index.php"))) {
        ok(&format!("Adminer already present ({})", dir.display()));
        if mongo && !dir.join("mongo.php").is_file() {
            without(fetch::adminer_mongo(home, &dir).err());
        }
        return Ok(());
    }
    title("Downloading Adminer");
    without(fetch::adminer(home, &dir)?);
    Ok(())
}

fn wordpress(home: &Path, root: &Path, database: &str) -> Done {
    if root.join("wp-load.php").is_file() {
        ok("WordPress already present");
        return Ok(());
    }
    title("Downloading WordPress (latest)");
    let password = match db::password_file(home) {
        f if f.is_file() => files::text(&f).ok_or("the saved root password can't be read")?,
        _ => String::new(),
    };
    let own = fetch::wordpress(home, root, database, password.trim_end_matches('\n'), None).map_err(|e| format!("the site is there, but not WordPress: {e}"))?;
    ok(&format!("WordPress extracted to {}", root.display()));
    ok(if own { "wrote wp-config.php — visit the site and just set the title + admin user" } else { "the wp-config.php that was there is kept" });
    Ok(())
}

// ── PHP ─────────────────────────────────────────────────────────────────────

/// The loaders of all PHP versions, in one download. What is there stays when a new one does not work: php.ini names it.
/// The same, waiting for another download of it.
pub fn ioncube_loaders(home: &Path, cpu: &str) -> Done {
    let _one = files::lock(home, "get-ioncube.lock").map_err(|e| format!("another download of BHServe can't be waited for: {e}"))?;
    ioncube(home, cpu)
}
fn ioncube(home: &Path, cpu: &str) -> Done {
    let (system, shown, zip) = match (cfg!(target_os = "macos"), cpu) {
        (true, "arm64") => ("mac", "Apple Silicon", "mac_arm64"),
        (true, "x86-64") => ("mac", "Intel", "mac_x86-64"),
        (false, "arm64") => ("lin", "Linux", "lin_aarch64"),
        (false, "x86-64") => ("lin", "Linux", "lin_x86-64"),
        _ => return Err(format!("ionCube has no loaders for this computer ({cpu})")),
    };
    let dir = home.join("ioncube");
    let there = |d: &Path| d.join("ioncube").join(format!("ioncube_loader_{system}_8.1.so")).is_file();
    // The first bundles for the Mac had 7.4 and 8.1 only, and no such file beside them.
    let marker = format!(".bundle-{system}");
    let place = Place::new(&dir);
    place.mend()?;
    if there(&dir) && (system == "lin" || dir.join(&marker).is_file()) {
        return Ok(());
    }
    title(&format!("Downloading ionCube loaders ({shown})"));
    let work = Work::new(home, "ioncube")?;
    let file = work.0.join("loaders.zip");
    fetch::file(&format!("https://downloads.ioncube.com/loader_downloads/ioncube_loaders_{zip}.zip"), &file, As::BHServe)?;
    place.clear()?;
    fetch::unpack(&file, &place.fresh, &[])?;
    if !there(&place.fresh) {
        return Err("the ionCube download has no loaders in it".into());
    }
    fs::write(place.fresh.join(&marker), "").map_err(|e| format!("could not write in {}: {e}", place.fresh.display()))?;
    place.swap(&place.fresh)?;
    ok(&format!("loaders in {}", dir.join("ioncube").display()));
    Ok(())
}

/// In the user's own folder, so that the first tunnel needs no administrator.
#[cfg(target_os = "linux")]
fn cloudflared(home: &Path) -> Done {
    let cpu = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "arm" => "arm",
        _ => "amd64",
    };
    title(&format!("Installing cloudflared  (linux-{cpu})"));
    let work = Work::new(home, "cloudflared")?;
    let file = work.0.join("cloudflared");
    fetch::file(&format!("https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-{cpu}"), &file, As::BHServe)?;
    let program = home.join("bin/cloudflared");
    fetch::put(&file, &program)?;
    fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| format!("{}: {e}", program.display()))?;
    ok(&format!("cloudflared installed ({})", program.display()));
    Ok(())
}

/// Built from the makers' release for exactly this PHP. Whether PHP can use it is asked after this.
#[cfg(target_os = "macos")]
fn php_mongodb(home: &Path, version: &str, bin: &Path, label: &str, prefix: &str) -> Done {
    let minor = version.strip_prefix("8.").and_then(|m| m.parse::<u32>().ok());
    let (release, sha) = match minor {
        Some(1) => ("2.5.11", "0c68e831b0a881c9030b606c794ddd89ed1eade5893e8e5822959fbbf89c8d7e"),
        Some(2..=9) => ("2.6.0", "9b7bf8089d09014c4a4b25151424f7304a28e4f90975da54d8d1f63cd2653d29"),
        _ => return Err("PHP's MongoDB extension needs PHP 8.1 or newer".into()),
    };
    if !bin.join("phpize").is_file() {
        return Err(format!("phpize is missing — reinstall PHP {version}"));
    }
    title(&format!("Adding MongoDB to PHP {version} (about half a minute)"));
    let work = Work::new(home, "php-mongodb")?;
    let file = work.0.join("m.tgz");
    fetch::file(&format!("https://github.com/mongodb/mongo-php-driver/releases/download/{release}/mongodb-{release}.tgz"), &file, As::BHServe)?;
    fetch::check(&file, sha)?;
    let log = home.join("logs/php-mongodb-build.log");
    fetch::make_folder(log.parent())?;
    let write = fs::File::create(&log).map_err(|e| format!("could not write {}: {e}", log.display()))?;
    let source = work.0.join(format!("mongodb-{release}"));
    let step = |program: &Path, args: &[String], dir: &Path| -> Done {
        let to = || write.try_clone().map_err(|e| e.to_string());
        let mut c = Command::new(program);
        c.args(args).current_dir(dir).env("CPPFLAGS", format!("-I{prefix}/opt/pcre2/include")).stdin(Stdio::null()).stdout(to()?).stderr(to()?);
        match c.status() {
            Ok(s) if s.success() => Ok(()),
            _ => Err(format!("{} failed — see {}", program.display(), log.display())),
        }
    };
    step(Path::new("/usr/bin/tar"), &["xzf".into(), file.display().to_string()], &work.0)?;
    step(&bin.join("phpize"), &[], &source)?;
    // macOS' own TLS and no zstd: a Homebrew upgrade of openssl or zstd then can't break the extension.
    let config = format!("--with-php-config={}", bin.join("php-config").display());
    step(&source.join("configure"), &[config, "--with-mongodb-ssl=darwin".into(), "--with-mongodb-zstd=no".into()], &source)?;
    let jobs = std::thread::available_parallelism().map_or(4, usize::from);
    step(Path::new("/usr/bin/make"), &[format!("-j{jobs}")], &source)?;
    let library = home.join("php/ext").join(label).join("mongodb.so");
    fetch::put(&source.join("modules/mongodb.so"), &library)?;
    let ini = home.join("php/conf.d").join(label).join("20-mongodb.ini");
    fetch::make_folder(ini.parent())?;
    let rest = crate::extensions::without_library(&files::text(&ini).unwrap_or_default(), "mongodb");
    fs::write(&ini, format!("extension=\"{}\"\n{rest}", library.display())).map_err(|e| format!("could not write {}: {e}", ini.display()))
}

// ── Node versions ───────────────────────────────────────────────────────────

struct Node<'a> {
    fnm: String,
    home: &'a Path,
}

/// The versions in fnm's list, and which one is the default.
fn node_versions(list: &str) -> Vec<(&str, bool)> {
    let version = |line: &str| -> Option<(usize, usize)> {
        line.match_indices('v').find_map(|(i, _)| {
            let n = line.get(i + 1..)?.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
            let numbers = line.get(i + 1..i + 1 + n)?;
            (numbers.split('.').count() == 3 && numbers.split('.').all(|p| !p.is_empty())).then_some((i, i + 1 + n))
        })
    };
    list.lines().filter_map(|l| version(l).and_then(|(a, b)| Some((l.get(a..b)?, l.contains("default"))))).collect()
}

impl Node<'_> {
    fn fnm(&self, args: &[&str]) -> Result<Command, String> {
        if !Path::new(&self.fnm).is_file() {
            return Err("fnm not installed — bhserve install fnm".into());
        }
        let dir = self.home.join("fnm");
        fetch::make_folder(Some(&dir))?;
        let mut c = Command::new(&self.fnm);
        c.env("FNM_DIR", &dir).arg("--fnm-dir").arg(&dir).args(args).stdin(Stdio::null());
        Ok(c)
    }
    fn ask(&self, args: &[&str]) -> Result<String, String> {
        let out = self.fnm(args)?.stderr(Stdio::null()).output().map_err(|e| format!("fnm can't be started: {e}"))?;
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(format!("fnm {} failed", args.join(" "))) }
    }
    /// Its own words are shown while it works.
    fn show(&self, args: &[&str]) -> Result<bool, String> {
        self.fnm(args)?.status().map(|s| s.success()).map_err(|e| format!("fnm can't be started: {e}"))
    }

    fn list(&self, json: bool) -> Done {
        if !json {
            title("Installed Node versions");
            say(&format!("{}\n", self.ask(&["list"])?.trim_end_matches('\n')));
            return Ok(());
        }
        // For the app: without fnm there simply are none.
        let list = self.ask(&["list"]).unwrap_or_default();
        let rows: Vec<String> = node_versions(&list).iter().map(|(v, default)| format!("{{\"version\":\"{v}\",\"default\":{default}}}")).collect();
        say(&format!("[{}]\n", rows.join(",")));
        Ok(())
    }
    fn remote(&self) -> Done {
        let all = self.ask(&["list-remote", "--lts"])?;
        let lines: Vec<&str> = all.lines().collect();
        lines.iter().skip(lines.len().saturating_sub(40)).for_each(|l| say(&format!("{l}\n")));
        Ok(())
    }
    fn install(&self, v: &str) -> Done {
        title(&format!("Installing Node {v}"));
        if !self.show(&["install", v])? {
            return Err("install failed".into());
        }
        ok(&format!("node {v} installed"));
        Ok(())
    }
    fn uninstall(&self, v: &str) -> Done {
        if !self.show(&["uninstall", v])? {
            return Err("uninstall failed".into());
        }
        ok(&format!("node {v} uninstalled"));
        Ok(())
    }
    /// Node, npm and npx of the default version are linked into BHServe's own bin folder, which the user has in PATH.
    fn choose(&self, v: &str) -> Done {
        if !self.show(&["default", v])? {
            return Err(format!("set default failed (is {v} installed?)"));
        }
        let using = format!("--using={v}");
        let said = self.ask(&["exec", &using, "--", "node", "-e", "console.log(process.execPath)"])?;
        let program = said.lines().last().map(PathBuf::from).filter(|p| p.is_absolute());
        let from = program.as_deref().and_then(Path::parent).ok_or_else(|| format!("could not resolve node {v}"))?;
        let bin = self.home.join("bin");
        fetch::make_folder(Some(&bin))?;
        for name in ["node", "npm", "npx", "corepack"] {
            let (to, link) = (from.join(name), bin.join(name));
            if to.exists() {
                let _ = fs::remove_file(&link);
                std::os::unix::fs::symlink(&to, &link).map_err(|e| format!("could not link {}: {e}", link.display()))?;
            }
        }
        ok(&format!("default node = {v}"));
        info(&format!("linked node/npm/npx into {0} — add to PATH: export PATH=\"{0}:$PATH\"", bin.display()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnm_s_list() {
        let list = "* v22.23.1 default, lts-latest\n* v8.0.10\n* system\n* very v1.2 odd\n";
        assert_eq!(node_versions(list), [("v22.23.1", true), ("v8.0.10", false)]);
        assert!(node_versions("").is_empty());
    }
}
