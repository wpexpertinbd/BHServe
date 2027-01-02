//! The commands of `bhserve.exe`, each from the first word to the last. What is done is said at once; what went wrong comes
//! back as a text and is said at the end, and the exit code is 1 then. A step takes its own locks: never one inside another.

use crate::change::Change;
use crate::report::{print, tell};
use crate::win_app_commands::App;
use crate::win_follow::names_of;
use crate::win_install::{guidance, runtime_missing};
use crate::win_processes::port_open;
use crate::win_rules::without_passwords;
use crate::win_run::Run;
use crate::win_words::local_database;
use crate::windows::{read, settings, start_at_login, starts_at_login};
use crate::{db_rules, files, win_all, win_db, win_sites, windows, Ctx, NOT_INITIALIZED};
use serde_json::Value;
use std::path::Path;

/// Err with nothing in it: the usage was shown instead.
pub type Done = Result<(), String>;

pub struct Work<'a> {
    pub ctx: &'a Ctx,
    /// What is saved, but does not work yet: said at the end, and the command has failed then.
    pub not_done: Vec<String>,
}

pub fn ok(text: impl AsRef<str>) {
    tell("ok", text.as_ref());
}
pub fn warn(text: impl AsRef<str>) {
    tell("warn", text.as_ref());
}
pub fn info(text: impl AsRef<str>) {
    tell("info", text.as_ref());
}
pub fn title(text: impl AsRef<str>) {
    tell("title", text.as_ref());
}

const USAGE: &str = "\
BHServe (Windows) — usage:
  bhserve init | doctor | status | api
  bhserve install <nginx|php@8.4|mkcert>
  bhserve install vcredist            Microsoft Visual C++ runtime (PHP needs it)
  bhserve start|stop|restart [svc|all]      (svc: nginx|mariadb|mailpit|php@X)
  bhserve enable|disable <svc>
  bhserve site add <name> [--php 8.4] [--root path] [--server nginx|apache] [--type wordpress|php|laravel|others] [--https on|off]
  bhserve site plan <name> [--json]           what --purge would delete
  bhserve site rm <name> [--purge [--expect-path <path>] [--expect-db <name>]]
  bhserve site php <name> <ver> | site server <name> <nginx|apache>
  bhserve site subdomain {list|add|rm} <site> [label-or-host]
  bhserve secure <domain>
  bhserve db {list|create|drop} [name]
  bhserve node {list|install|use|uninstall} [version]
  bhserve php {ioncube <ver>|status|ini path|reload <ver>}
  bhserve pma | adminer [install|update|uninstall]  (DB UIs)
  bhserve mailpit                            (mail catcher)
  bhserve tunnel {install|start|stop|url|list} [site]
  bhserve logs [--list | <file> [lines]]
  bhserve config {show | set <key> <value>}
";
pub fn unknown() -> Done {
    print(USAGE.as_bytes());
    Err(String::new())
}

/// None: a command that only reads, and that the app also asks for ([`crate::read`]).
pub fn run(ctx: &Ctx, args: &[String]) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let (verb, rest) = words.split_first()?;
    if matches!(*verb, "api" | "logs") {
        return None;
    }
    let mut work = Work { ctx, not_done: Vec::new() };
    if let Err(why) = work.command(verb, rest) {
        if !why.is_empty() {
            tell("no", &why);
        }
        return Some(1);
    }
    work.not_done.iter().for_each(|why| tell("no", why));
    Some(i32::from(!work.not_done.is_empty()))
}

impl Work<'_> {
    fn command(&mut self, verb: &str, rest: &[&str]) -> Done {
        let at = |i: usize| rest.get(i).copied().unwrap_or_default();
        // Without a folder of ours yet.
        match verb {
            "init" => {
                title(format!("Initializing BHServe at {}", self.ctx.home.display()));
                return win_all::run(self.ctx, &["init"]);
            }
            "status" => return self.status(),
            "doctor" => return self.doctor(),
            "loginitem" => return login_item(at(0)),
            // Parts of the other systems: there is nothing to do here.
            "helper" | "dns" | "bootstrap" => {
                print(format!("  · {verb}: not needed on Windows\n").as_bytes());
                return Ok(());
            }
            "install" | "update" | "uninstall" | "start" | "stop" | "restart" | "enable" | "disable" if matches!(at(0), "dnsmasq" | "dns") => {
                print(format!("  · {}: not used on Windows (names resolve through the hosts file)\n", at(0)).as_bytes());
                return Ok(());
            }
            "help" | "-h" | "--help" => {
                print(USAGE.as_bytes());
                return Ok(());
            }
            "__dbhost-fix" => {
                fast_database_addresses(Path::new(&settings(&self.ctx.home).sites_root));
                return Ok(());
            }
            _ => {}
        }
        if !self.ctx.initialized() {
            return Err(NOT_INITIALIZED.into());
        }
        // The app names services as macOS and Linux do.
        let key = match at(0) {
            "httpd" => "apache",
            k if k.starts_with("postgresql@") => "postgresql",
            k => k,
        };
        match verb {
            "install" => self.install(key),
            "update" => self.update(key),
            "uninstall" => self.uninstall(key),
            "start" | "stop" | "restart" => {
                let key = if rest.is_empty() { "all" } else { key };
                if key == "all" && verb != "stop" {
                    self.heal_adminer();
                    self.heal_phpmyadmin();
                }
                win_all::run(self.ctx, &[verb, key])
            }
            "enable" | "disable" => win_all::run(self.ctx, &[verb, key]),
            "site" => self.site(rest),
            "secure" | "resecure" => self.secure(at(0)),
            "unsecure" => {
                let did = win_sites::change(self.ctx, &["site", "unsecure", at(0)]);
                if did.1.is_ok() {
                    title(format!("Removing HTTPS from {}", at(0)));
                }
                self.follow(did)
            }
            "nodesite" => self.app(App::Node, rest),
            "pysite" => self.app(App::Python, rest),
            "node" => self.node(rest),
            "tunnel" => self.tunnel(rest),
            "pma" | "phpmyadmin" => self.web_tool("phpmyadmin", at(0)),
            "adminer" => self.web_tool("adminer", at(0)),
            "mailpit" => self.mailpit(),
            "db" => self.database(rest),
            "pg" => self.postgres(rest),
            "php" => self.php(at(0), at(1), at(2)),
            "config" => match at(0) {
                "" | "show" => {
                    let file = self.ctx.home.join("config").join("bhserve.json");
                    let text = read(&file).ok_or_else(|| format!("{} can't be read", file.display()))?;
                    let text = without_passwords(&text).ok_or_else(|| format!("{} is damaged", file.display()))?;
                    print(format!("{text}\n").as_bytes());
                    Ok(())
                }
                "set" => self.set(at(1), at(2)),
                _ => unknown(),
            },
            // The app, some time after the login. Without nginx no site needs PHP: the user stopped everything meanwhile.
            "__heal-php" if !Run::new(self.ctx).nginx_running() => Ok(()),
            "__heal-php" => win_all::php_heal(self.ctx).map(|_| ()),
            // The same for a script: is ionCube there in every version that has it in its php.ini?
            "ioncube" | "enable-ioncube" if matches!(at(0), "" | "enable" | "reload") => {
                let said = win_all::php_heal(self.ctx)?;
                if said.contains('✗') { Err(said) } else { ok(said); Ok(()) }
            }
            _ => unknown(),
        }
    }

    fn php(&mut self, what: &str, more: &str, version: &str) -> Done {
        match (what, more) {
            ("ini", "path") => {
                print(format!("{}\n", win_all::php_ini(self.ctx, version)?).as_bytes());
                Ok(())
            }
            ("ini", "reload") => win_all::run(self.ctx, &["php", "reload", version]),
            ("reload" | "mongodb" | "extensions", v) => win_all::run(self.ctx, &["php", what, v]),
            ("ioncube", v) => {
                title(format!("Enabling ionCube for PHP {}", Run::new(self.ctx).php_version(v)?));
                win_all::run(self.ctx, &["php", "ioncube", v])
            }
            ("" | "status", _) => {
                title("PHP versions");
                win_all::run(self.ctx, &["php", "status"])
            }
            _ => unknown(),
        }
    }

    // ── settings ────────────────────────────────────────────────────────────

    fn set(&mut self, key: &str, value: &str) -> Done {
        let old = settings(&self.ctx.home).tld;
        let folder = self.ctx.home.join("certs");
        let certificates = || std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>();
        let before = certificates();
        let (mut said, done) = win_sites::change(self.ctx, &["config", "set", key, value]);
        if key != "tld" || done.is_err() {
            return self.follow((said, done));
        }
        // Names that Windows does not know lead nowhere: without them the old ending comes back.
        let (add, take) = names_of(&said);
        let missing = self.names(&add, &take);
        if missing.is_empty() {
            said.show();
            return Ok(());
        }
        // Back to the old names, if some were changed.
        self.names(&take, &add.iter().filter(|n| !missing.contains(n)).cloned().collect::<Vec<_>>());
        let left = format!("the hosts file could not be updated ({} missing)", missing.join(", "));
        // Another command can have chosen one meanwhile: that one stays.
        if settings(&self.ctx.home).tld != value {
            return Err(left);
        }
        match win_sites::change(self.ctx, &["config", "set", "tld", &old]).1 {
            Ok(()) => {
                // Those of the new names are of no use then.
                for file in certificates().into_iter().filter(|f| !before.contains(f)) {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    if add.iter().any(|n| name == format!("{n}.pem") || name == format!("{n}-key.pem")) {
                        let _ = std::fs::remove_file(&file);
                    }
                }
                Err(format!("nothing was changed: {left}"))
            }
            Err(_) => Err(format!("{left}, and the old domain ending could not be set again — try: bhserve config set tld {old}")),
        }
    }

    // ── databases ───────────────────────────────────────────────────────────

    /// `db <sub> [name] [--engine mysql|pg|mongodb] [--json] [--password PW]`; the app gives the password in the environment,
    /// where no other user can read it.
    fn database(&mut self, words: &[&str]) -> Done {
        let (mut engine, mut password, mut json, mut plain) = ("mysql", None, false, Vec::new());
        let mut words = words.iter().copied();
        while let Some(word) = words.next() {
            match word {
                "--json" => json = true,
                "--engine" => engine = words.next().ok_or("--engine needs a value")?,
                "--password" => password = Some(words.next().ok_or("--password needs a value")?.to_string()),
                word => plain.push(word),
            }
        }
        let at = |i: usize| plain.get(i).copied().unwrap_or_default();
        let (sub, name) = (at(0), at(1));
        let kind = db_rules::engine(engine)?;
        // The older `db create <name> <password>`.
        let password = match password.or_else(|| plain.get(2).map(|p| p.to_string())) {
            Some(password) => password,
            None => match std::env::var("BHSERVE_DB_PASSWORD") {
                Err(std::env::VarError::NotUnicode(_)) => return Err("the password has characters that are not valid text (UTF-8)".into()),
                password => password.unwrap_or_default(),
            },
        };
        match sub {
            "" | "list" => {
                let all = Run::new(self.ctx).databases()?;
                if json {
                    print(format!("{all}\n").as_bytes());
                    return Ok(());
                }
                let of = |engine: &str| names_in(&all, engine);
                title("Databases (MySQL/MariaDB)");
                list("mariadb", &of("mysql"));
                if Run::new(self.ctx).postgres_running() {
                    title("Databases (PostgreSQL)");
                    list("postgresql", &of("pg"));
                }
                of("mongodb").iter().for_each(|name| ok(format!("{name} (MongoDB)")));
                Ok(())
            }
            "create" | "drop" | "passwd" if name.is_empty() => Err(match (sub, kind) {
                (_, db_rules::Engine::Mongo) => format!("usage: bhserve db {sub} <name> --engine mongodb"),
                ("create", _) => "usage: bhserve db create <name> [--engine mysql|pg]".into(),
                ("drop", _) => "usage: bhserve db drop <name>".into(),
                _ => "usage: bhserve db passwd <name> --password PW".into(),
            }),
            "create" | "drop" | "passwd" => self.follow(win_db::change(self.ctx, &password, &[sub, name, engine])),
            "root-passwd" => self.follow(win_db::change(self.ctx, &password, &["root-passwd"])),
            "root-status" => {
                print(format!("{}\n", win_db::root_status(self.ctx)).as_bytes());
                Ok(())
            }
            "fast" if matches!(name, "" | "status") => {
                print(b"off\n");
                Ok(())
            }
            "fast" => Err("the fast dev database setting is not available on Windows".into()),
            _ => Err("usage: bhserve db {list|create|drop|passwd|root-status|root-passwd|fast} [name] [--engine mysql|pg|mongodb] [--password PW]".into()),
        }
    }
    /// The older words for PostgreSQL.
    fn postgres(&mut self, words: &[&str]) -> Done {
        match words {
            [] | ["" | "list"] => {
                title("Databases (PostgreSQL)");
                list("postgresql", &Run::new(self.ctx).postgres_names());
                Ok(())
            }
            [what @ ("create" | "drop"), name, ..] if !name.is_empty() => self.follow(win_db::change(self.ctx, "", &[what, name, "pg"])),
            [what @ ("create" | "drop"), ..] => Err(format!("usage: bhserve pg {what} <name>")),
            _ => Err("usage: bhserve pg {list|create|drop} [name]".into()),
        }
    }

    // ── what there is ───────────────────────────────────────────────────────

    pub fn status(&self) -> Done {
        let all = windows::api(self.ctx)?;
        let rows = |key: &str| all.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let is = |row: &Value, key: &str| row.get(key).and_then(Value::as_bool).unwrap_or(false);
        title("Services");
        for s in rows("services") {
            let (there, runs, starts) = (is(&s, "installed"), is(&s, "running"), is(&s, "enabled"));
            if there || runs || starts {
                let line = format!(
                    "  {} {:<12} {:<10} {:<8} {}",
                    if runs { "●" } else { "○" },
                    text(&s, "key"),
                    if there { "installed" } else { "—" },
                    if runs { "running" } else { "stopped" },
                    if starts { "auto" } else { "" }
                );
                print(format!("{}\n", line.trim_end()).as_bytes());
            }
        }
        title("Sites");
        let sites = rows("sites");
        if sites.is_empty() {
            info("no sites yet — bhserve site add <name>");
        }
        for s in &sites {
            let (php, web) = (text(s, "php"), if is(s, "secure") { "https" } else { "http" });
            ok(format!("{:<18} {}  [{}]  {web}", text(s, "name"), text(s, "domain"), php));
        }
        Ok(())
    }

    fn doctor(&self) -> Done {
        let r = Run::new(self.ctx);
        title("Tools");
        let php = r.set.php_version("php");
        let tools = [
            ("nginx".to_string(), r.exe("nginx", "")), (format!("php {php}"), r.exe("php", &php)), ("mysqld".into(), r.exe("mariadb", "").or_else(|| r.exe("mysql", ""))),
            ("mkcert".into(), r.exe("mkcert", "")), ("mailpit".into(), r.exe("mailpit", "")), ("fnm".into(), r.exe("fnm", "")),
        ];
        for (name, exe) in tools {
            match exe {
                Some(exe) => ok(format!("{name:<12} {}", exe.display())),
                None => warn(format!("{name:<12} not found (install via bhserve install / the GUI)")),
            }
        }
        // PHP can't start without it.
        match runtime_missing(None) {
            none if none.is_empty() => ok("Microsoft Visual C++ runtime"),
            missing => tell("no", &format!("Microsoft Visual C++ runtime MISSING ({missing}) — {}", guidance(&missing))),
        }

        title("Ports");
        for (name, port) in [("HTTP ", i64::from(r.set.http_port)), ("HTTPS", i64::from(r.set.https_port)), ("MySQL", 3306)] {
            if port_open(port) { ok(format!("{name} :{port}  in use (a server is listening)")) } else { info(format!("{name} :{port}  free")) }
        }

        title("Environment");
        info(format!("data dir : {}", self.ctx.home.display()));
        info(format!("initialized: {}", self.ctx.initialized()));

        title("Database host (Windows localhost stall)");
        let changed = fast_database_addresses(Path::new(&r.set.sites_root));
        if changed.is_empty() {
            ok("all site configs already use 127.0.0.1 (no slow localhost lookups)");
        }
        changed.iter().for_each(|file| ok(format!("fixed localhost -> 127.0.0.1 : {file}")));
        Ok(())
    }
}

fn names_in(all: &Value, engine: &str) -> Vec<String> {
    let rows = all.as_array().into_iter().flatten().filter(|d| d.get("engine").and_then(Value::as_str) == Some(engine));
    rows.filter_map(|d| d.get("name")?.as_str()).map(str::to_string).collect()
}
fn list(server: &str, names: &[String]) {
    names.iter().for_each(ok);
    if names.is_empty() {
        info(format!("none — start the server (bhserve start {server}) then create one"));
    }
}

/// The app starts with Windows, in the tray.
fn login_item(what: &str) -> Done {
    let failed = |e: std::io::Error| format!("start at login could not be changed: {e}");
    match what {
        "enable" => {
            let folder = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())).unwrap_or_default();
            let app = folder.join("BHServe.App.exe");
            if !app.is_file() {
                return Err(format!("BHServe.App.exe not found next to bhserve.exe ({})", folder.display()));
            }
            start_at_login(Some(&format!("\"{}\" --tray", app.display()))).map_err(failed)?;
            ok("BHServe starts at login (tray)");
        }
        "disable" => {
            start_at_login(None).map_err(failed)?;
            ok("start at login off");
        }
        "" | "status" => print(if starts_at_login() { b"enabled\n" } else { b"disabled\n" }),
        _ => return Err("usage: bhserve loginitem {enable|disable|status}".into()),
    }
    Ok(())
}

/// See [`local_database`]: in all sites, also those that were brought along from another program. Links are not followed.
/// The files that were changed.
fn fast_database_addresses(sites: &Path) -> Vec<String> {
    let (mut folders, mut changed) = (vec![sites.to_path_buf()], Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                // Libraries have files of the same names.
                if !matches!(name.as_str(), "vendor" | "node_modules" | "storage") {
                    folders.push(path);
                }
                continue;
            }
            // For Windows WP-CONFIG.PHP is the same name.
            let name = name.to_ascii_lowercase();
            let new = matches!(name.as_str(), "wp-config.php" | "config.php" | ".env").then(|| local_database(&name, &files::bytes(&path).ok()?)).flatten();
            let Some(new) = new else { continue };
            let mut change = Change::default();
            if change.write_bytes(&path, &new).is_ok() {
                change.keep();
                changed.push(path.to_string_lossy().into_owned());
            }
        }
    }
    changed.sort();
    changed
}
