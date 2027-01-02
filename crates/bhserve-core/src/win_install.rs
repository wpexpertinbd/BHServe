//! `install`, `update` and `uninstall` on Windows: what is said, which servers stop for it, and what a new program needs
//! before it is of use. How the files are made is in win_get.rs.

use crate::fetch::{beside, rename};
use crate::report::tell;
use crate::win_all;
use crate::win_commands::{info, ok, title, warn, Done, Work};
use crate::win_follow::as_administrator;
use crate::{win_db, win_get};
use crate::win_php::NO_LOADER;
use crate::win_processes::{ask, quiet, remove};
use crate::win_run::{one, Run};
use crate::win_sites::delete_folder;
use crate::win_sources::program;
use crate::windows::{read, windows_system};
use std::path::Path;
use std::time::Duration;

const RUNTIME: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

/// What a word for a program means.
struct Tool {
    word: String,
    key: String,
    /// Of PHP.
    version: String,
}
impl Tool {
    /// `php@8.4`, `nginx`: the name `start` and `stop` know.
    fn service(&self) -> String {
        if self.version.is_empty() { self.key.clone() } else { format!("php@{}", self.version) }
    }
}

/// What starts again after an update.
enum Again {
    Service(String),
    Python(String),
}

impl Work<'_> {
    pub fn install(&mut self, word: &str) -> Done {
        match word {
            "" => Err("usage: bhserve install <all|nginx|apache|php@8.4|mariadb|redis|memcached|mkcert|mailpit|fnm|cloudflared>".into()),
            "all" => self.for_all(Work::install),
            "vcredist" | "vcruntime" => runtime(word),
            word => {
                let tool = self.tool(word)?;
                self.get(&tool, false, &mut || Ok(()))
            }
        }
    }
    /// Everything a PHP site needs, one by one: each server stops for its own update only.
    fn for_all(&mut self, what: fn(&mut Self, &str) -> Done) -> Done {
        let php = format!("php@{}", Run::new(self.ctx).set.php_version("php"));
        for word in ["nginx", &php, "mariadb", "mkcert"] {
            what(self, word)?;
        }
        Ok(())
    }
    fn tool(&self, word: &str) -> Result<Tool, String> {
        let key = match word { "node" => "fnm", "python3" => "python", "postgres" => "postgresql", w => w };
        let (key, version) = if key.starts_with("php") { ("php", Run::new(self.ctx).php_version(key)?) } else { (key, String::new()) };
        program(key).ok_or_else(|| format!("unknown tool: {word}"))?;
        Ok(Tool { word: word.into(), key: key.into(), version })
    }

    /// `ready`: see [`win_get::install`].
    fn get(&mut self, tool: &Tool, update: bool, ready: &mut dyn FnMut() -> Done) -> Done {
        let Tool { word, key, version } = tool;
        let r = Run::new(self.ctx);
        let there = r.exe(key, version).is_some();
        if there && !update {
            ok(format!("{} already installed", if key == "php" { format!("php {version}") } else { key.clone() }));
        } else {
            title(match key.as_str() {
                "php" => format!("Installing PHP {version} (NTS x64 from windows.php.net)"),
                "apache" => "Installing Apache (Apache Lounge build)".into(),
                _ => format!("{} {key}", if there { "Updating" } else { "Installing" }),
            });
            win_get::install(self.ctx, key, version, ready).map_err(|why| match key.as_str() {
                "apache" => format!(
                    "Apache download failed ({why}). Apache Lounge URLs change per build — grab httpd-2.4.x-win64-VS17.zip from \
                     apachelounge.com and extract into {}.",
                    r.home("bin/apache").display()
                ),
                _ => format!("install {word} failed: {why}"),
            })?;
            let exe = r.exe(key, version).ok_or_else(|| format!("install {word} failed: its program is gone again (removed by a virus scanner?)"))?;
            if key == "php" {
                self.new_php(version, &exe);
            }
            ok(format!("{word} installed: {}", exe.display()));
        }
        // A new PHP comes without the part that talks to MongoDB.
        if key == "mongodb" || (key == "php" && r.is_installed("mongodb")) {
            self.mongo_setup(&if key == "php" { vec![version.clone()] } else { r.php_versions() });
        }
        Ok(())
    }

    /// What sites need: the extensions PHP has with it, and ionCube. Also after an update: an older BHServe did not switch
    /// all of them on. Never a reason to say that PHP was not installed: what is missing is said, and how to get it.
    fn new_php(&self, version: &str, exe: &Path) {
        let missing = runtime_missing(exe.parent());
        if !missing.is_empty() {
            warn(format!("the Microsoft Visual C++ runtime is missing ({missing}) — PHP cannot run without it"));
            if !install_runtime() {
                warn(guidance(&missing));
            }
        }
        if let Err(why) = win_all::run(self.ctx, &["php", "extensions", version]) {
            warn(why);
        }
        if let Err(why) = win_all::run(self.ctx, &["php", "ioncube", version]) {
            // Its makers need some months for a new PHP: nothing is wrong here.
            let tell = if why.starts_with(NO_LOADER) { info } else { warn };
            tell(format!("ionCube not auto-enabled for php {version}: {why} (run later: bhserve php ioncube {version})"));
        }
    }

    /// The default PHP, Adminer's PHP and `more` can talk to MongoDB, and Adminer offers it.
    pub fn mongo_setup(&self, more: &[String]) {
        let r = Run::new(self.ctx);
        let mut versions = vec![r.set.php_version("php")];
        if let Some(site) = r.site("adminer").filter(|_| self.has_adminer()) {
            versions.push(r.set.php_version(&site.v.php));
            self.adminer_mongo();
            self.heal_adminer();
        }
        // An old PHP that nobody asked to use with it has no such extension: nothing to warn about.
        versions.extend(more.iter().filter(|v| Run::mongodb_for(v)).cloned());
        let mut seen = std::collections::BTreeSet::new();
        for version in versions.iter().filter(|v| seen.insert(v.as_str()) && r.php_exe(v).is_some()) {
            if let Err(why) = win_all::run(self.ctx, &["php", "mongodb", version]) {
                warn(why);
            }
        }
    }

    // ── update ──────────────────────────────────────────────────────────────

    /// The newest build in place of the one that is there. The server stops only for the swap, and runs again afterwards if
    /// it ran before, also when the update failed. Databases and settings are never touched.
    pub fn update(&mut self, word: &str) -> Done {
        let tool = match word {
            "" => return Err("usage: bhserve update <tool>".into()),
            "all" => return self.for_all(Work::update),
            "vcredist" | "vcruntime" => return runtime(word),
            word => self.tool(word)?,
        };
        let ctx = self.ctx;
        let mut again = Vec::new();
        let done = self.get(&tool, true, &mut || {
            let r = Run::new(ctx);
            if tool.key == "python" {
                for (_, name) in r.apps().into_iter().filter(|(kind, _)| *kind == "python-app") {
                    one(ctx, &["python", "stop", &name]).1?;
                    again.push(Again::Python(name));
                }
            } else if r.runs(&tool.key, &tool.version) {
                again.push(Again::Service(tool.service()));
                win_all::run(ctx, &["stop", &tool.service()])?;
            }
            // Windows lets go of its files a moment later.
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        });
        let mut wrong = None;
        for what in again {
            let started = match what {
                Again::Service(name) => win_all::run(ctx, &["start", &name]),
                Again::Python(name) => one(ctx, &["python", "start", &name]).1.map(ok),
            };
            if let Err(why) = started {
                tell("no", &why);
                wrong = Some(why);
            }
        }
        done?;
        if let Some(why) = wrong {
            return Err(format!("{word} was updated, but did not start again: {why}"));
        }
        if matches!(tool.key.as_str(), "mariadb" | "mysql") { self.new_database_program(&tool.key) } else { Ok(()) }
    }

    /// Its own tables have to be brought to the new version (MySQL does that itself when it starts). It needs the server, so
    /// one that was off runs for a moment.
    fn new_database_program(&self, engine: &str) -> Done {
        let r = Run::new(self.ctx);
        match r.mysql_engine() {
            Some(e) if e != engine => return Ok(()),
            Some(_) => return self.system_tables(engine),
            None => {}
        }
        let file = r.home("config/db-engine");
        let chosen = read(&file);
        let done = win_all::run(self.ctx, &["start", engine]).and_then(|()| self.system_tables(engine));
        let stopped = win_all::run(self.ctx, &["stop", engine]);
        // To start it here is not to choose it.
        let back = match chosen {
            Some(text) => r.write(&file, &text),
            None => {
                remove(&file);
                Ok(())
            }
        };
        done.and(stopped).and(back)
    }
    fn system_tables(&self, engine: &str) -> Done {
        let r = Run::new(self.ctx);
        let exe = ["mariadb-upgrade.exe", "mysql_upgrade.exe"].iter().find_map(|p| r.m.find("mariadb", p)).filter(|_| engine == "mariadb");
        let Some(exe) = exe else { return Ok(()) };
        // One that never answers: the program's own text says what is wrong (another password, say).
        win_db::ready(self.ctx, Duration::from_secs(60))?;
        let r = Run::new(self.ctx);
        let mut c = quiet(&exe);
        c.args(["-u", "root", "-h", "127.0.0.1", "-P", "3306"]).env_remove("MYSQL_PWD");
        if !r.set.root_password.is_empty() {
            c.env("MYSQL_PWD", &r.set.root_password);
        }
        let said = ask(c, "", Duration::from_secs(1800));
        if !said.good {
            return Err(format!("MariaDB runs, but its system tables were not upgraded: {}", said.text()));
        }
        ok("system tables upgraded (mariadb-upgrade)");
        Ok(())
    }

    // ── uninstall ───────────────────────────────────────────────────────────

    /// The program only: databases, settings and sites stay.
    pub fn uninstall(&mut self, word: &str) -> Done {
        if word.is_empty() {
            return Err("usage: bhserve uninstall <tool>".into());
        }
        let tool = self.tool(word)?;
        let (key, version) = (tool.key.as_str(), tool.version.as_str());
        let name = if version.is_empty() { key.to_string() } else { format!("{key}-{version}") };
        // Nobody installs it, or starts it, while it is taken away.
        let _one = win_get::one(&self.ctx.home, &name)?;
        if Run::new(self.ctx).runs(key, version) {
            win_all::run(self.ctx, &["stop", &tool.service()])?;
        }
        let mut r = Run::new(self.ctx);
        r.lock()?;
        if r.runs(key, version) {
            return Err(format!("uninstall {word}: it was started again in the meantime, nothing was deleted"));
        }
        let bin = r.home("bin");
        let folder = if version.is_empty() { bin.join(key) } else { bin.join(key).join(version) };
        // `.old`: left by an update. `.gone`: by this, when a file could not be deleted.
        let (old, gone) = (beside(&folder, ".old"), beside(&folder, ".gone"));
        let there = folder.is_dir();
        let failed = |why: String| format!("uninstall {word}: {why}");
        // Without the folder `.old` is not left over: an update was cut off, and the next `install` brings it back.
        for left in [&gone, &old].into_iter().take(if there { 2 } else { 1 }) {
            delete_folder(left).map_err(|e| failed(format!("could not delete {}: {e}", left.display())))?;
        }
        if !there {
            warn(format!("{word} not installed"));
            return Ok(());
        }
        // All of it or nothing: while one of its files is in use, Windows does not give the folder another name.
        rename(&folder, &gone).map_err(|_| failed(format!("{} is still in use — close what uses it, then try again. Nothing was deleted", folder.display())))?;
        delete_folder(&gone).map_err(|e| failed(format!("not all of it could be deleted: {e} ({})", gone.display())))?;
        ok(format!("{word} uninstalled"));
        Ok(())
    }
}


// ── Microsoft's Visual C++ runtime ──────────────────────────────────────────

/// PHP for Windows needs these, and a new Windows does not have them. They can also lie beside the program.
pub fn runtime_missing(beside: Option<&Path>) -> String {
    let system = windows_system();
    let there = |file: &str| [beside, system.as_deref()].into_iter().flatten().any(|d| d.join(file).is_file());
    ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"].into_iter().filter(|f| !there(f)).collect::<Vec<_>>().join(", ")
}
pub fn guidance(missing: &str) -> String {
    format!(
        "PHP can't start: the Microsoft Visual C++ runtime is missing ({missing}). Install it once from {RUNTIME} (or run: bhserve install vcredist), then start PHP again."
    )
}
fn runtime(word: &str) -> Done {
    if !install_runtime() {
        return Err(guidance("vcruntime140.dll"));
    }
    ok(format!("{word} installed: Microsoft Visual C++ runtime"));
    Ok(())
}
/// Microsoft's own setup, after one question of Windows. It is downloaded and checked where only the administrator can
/// change it.
fn install_runtime() -> bool {
    if runtime_missing(None).is_empty() {
        info("Visual C++ runtime already installed");
        return true;
    }
    info("downloading and installing Microsoft's Visual C++ runtime (Windows asks for permission)…");
    if let Err(why) = as_administrator(&["runtime".into()]) {
        info(format!("install did not complete: {why}"));
    }
    let good = runtime_missing(None).is_empty();
    info(if good { "Visual C++ runtime installed".into() } else { format!("still missing — install it manually from {RUNTIME}") });
    good
}
