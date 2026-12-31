//! The status on Windows. The rules for its files are in win_rules.rs.

use crate::site::tool_version;
use crate::win_processes::{port_open, process_list, Machine, Process};
use crate::win_rules::{api_paths, has_program, node_site, php_key, python_site, sites, Settings, Vhost};
use crate::Ctx;
use serde_json::{json, Map, Value};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows_sys::core::{GUID, PWSTR};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
    FOLDERID_ProgramFilesX86, FOLDERID_Public, FOLDERID_RoamingAppData, FOLDERID_System, FOLDERID_Windows, SHGetKnownFolderPath,
};

/// `%LOCALAPPDATA%\BHServe`. The variable first: right after the login Windows itself can answer with a wrong folder.
pub fn data_dir() -> Option<PathBuf> {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    var("LOCALAPPDATA").or_else(|| Some(var("USERPROFILE")?.join("AppData").join("Local"))).map(|d| d.join("BHServe"))
}

// ── the snapshot ────────────────────────────────────────────────────────────

struct State<'a> {
    home: &'a Path,
    machine: Machine,
    processes: Vec<Process>,
}

pub fn read(p: impl AsRef<Path>) -> Option<String> {
    let b = crate::files::bytes(p.as_ref()).ok()?;
    // Notepad and PowerShell can save as UTF-16, with a mark in front; C# reads that too.
    let wide = |le: bool| {
        let pairs = b.get(2..).unwrap_or_default().as_chunks::<2>().0.iter();
        let units: Vec<u16> = pairs.map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) }).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match b.as_slice() {
        [0xff, 0xfe, ..] => wide(true),
        [0xfe, 0xff, ..] => wide(false),
        _ => String::from_utf8_lossy(&b).into_owned(),
    };
    Some(text.trim_start_matches('\u{feff}').to_string())
}

impl State<'_> {
    fn installed(&self, tool: &str, program: &str) -> bool {
        self.machine.bins.iter().any(|b| has_program(&b.join(tool), program))
    }
    fn running(&self, tool: &str, programs: &[&str]) -> bool {
        !self.machine.ours_in(&self.processes, tool, programs).is_empty()
    }
    fn php_running(&self, version: &str) -> bool {
        let run = read(self.home.join("run").join(format!("php-{version}.json")));
        let pid = run.and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.get("Pid")?.as_u64());
        pid.and_then(|p| p.try_into().ok()).is_some_and(|p| self.machine.ours(p, &format!("php/{version}")))
    }

    fn services(&self, set: &Settings) -> Vec<Value> {
        let chosen = read(self.home.join("config").join("enabled"));
        let enabled = |key: &str| match &chosen {
            Some(list) => list.lines().any(|l| l.trim() == key),
            None => matches!(key, "nginx" | "mysql" | "mariadb") || key == set.default_php,
        };
        let row = |key: &str, role: &str, installed: bool, running: bool| {
            json!({ "key": key, "formula": key, "role": role, "installed": installed, "running": running,
                    "enabled": enabled(key), "version": "" })
        };
        let mut v: Vec<Value> = ["8.5", "8.4", "8.3", "8.2", "8.1", "7.4"]
            .iter()
            .map(|n| row(&format!("php@{n}"), "php", self.installed(&format!("php/{n}"), "php-cgi.exe"), self.php_running(n)))
            .collect();
        // MariaDB and MySQL use the same port: only one of them runs, and MariaDB is looked at first.
        let db = if !port_open(3306) { "" } else {
            ["mariadb", "mysql"].into_iter().find(|e| self.running(e, &["mysqld.exe", "mariadbd.exe"])).unwrap_or_default()
        };
        let server = |tool: &str, program: &str, port: i64| self.running(tool, &[program]) && port_open(port);
        let mongodb = self.installed("mongodb", "mongod.exe");
        v.extend([
            row("nginx", "web", self.installed("nginx", "nginx.exe"), self.running("nginx", &["nginx.exe"])),
            row("apache", "web", self.installed("apache", "httpd.exe"), server("apache", "httpd.exe", 8080)),
            row("mysql", "db", self.installed("mysql", "mysqld.exe"), db == "mysql"),
            row("mariadb", "db", self.installed("mariadb", "mysqld.exe"), db == "mariadb"),
            row("postgresql", "db", self.installed("postgresql", "postgres.exe"), server("postgresql", "postgres.exe", 5432)),
            row("mongodb", "db", mongodb, mongodb && server("mongodb", "mongod.exe", 27017)),
            row("redis", "cache", self.installed("redis", "redis-server.exe"), server("redis", "redis-server.exe", 6379)),
            row("memcached", "cache", self.installed("memcached", "memcached.exe"), server("memcached", "memcached.exe", 11211)),
            row("mkcert", "tls", self.installed("mkcert", "mkcert.exe"), false),
            row("mailpit", "mail", self.installed("mailpit", "mailpit.exe"), server("mailpit", "mailpit.exe", 8025)),
            row("fnm", "node", self.installed("fnm", "fnm.exe"), false),
            row("python", "python", self.installed("python", "python.exe"), false),
        ]);
        v
    }

    fn site(&self, name: &str, file: &Path, enabled: bool) -> Value {
        let apache = read(self.home.join("apache").join("sites").join(format!("{name}.conf"))).unwrap_or_default();
        let s = Vhost::parse(&read(file).unwrap_or_default(), &apache);
        let tool = matches!(name, "phpmyadmin" | "adminer" | "mailpit");
        let tunnel = if self.machine.started(&format!("tunnel-{name}.pid"), |t| t.trim().parse().ok()).is_some() {
            read(self.home.join("run").join(format!("tunnel-{name}.url"))).unwrap_or_default().trim().to_string()
        } else {
            String::new()
        };
        let mut o = Map::new();
        let mut put = |k: &str, v: Value| drop(o.insert(k.to_string(), v));
        let app = |dir: &str, rules: fn(&str) -> Option<Value>| rules(&read(self.home.join(dir).join(format!("{name}.json")))?);
        let text = |v: &Value, k: &str, default: &str| v.get(k).and_then(Value::as_str).unwrap_or(default).to_string();
        let port = |v: &Value| v.get("Port").and_then(Value::as_i64).unwrap_or(0);
        let port_text = |p: i64| if p > 0 { p.to_string() } else { String::new() };
        let mut server = if s.kind == "apache" { "apache" } else { "nginx" };
        let mut plain = !tool;
        if tool {
            put("version", tool_version(name, &s.root).into());
        }
        if let Some(n) = app("node-sites", node_site) {
            (server, plain) = ("node", false);
            let none = json!({});
            let (fe, be) = (n.get("Frontend").unwrap_or(&none), n.get("Backend").filter(|b| b.is_object()));
            put("node", true.into());
            put("feRunning", (self.machine.app(&format!("nodesite-{name}-frontend.json")).is_some() && port_open(port(fe))).into());
            put("beRunning", be.is_some_and(|b| self.machine.app(&format!("nodesite-{name}-backend.json")).is_some() && port_open(port(b))).into());
            let be = be.unwrap_or(&none);
            for (part, p) in [("fe", fe), ("be", be)] {
                put(&format!("{part}Port"), port_text(port(p)).into());
                put(&format!("{part}Dir"), text(p, "Dir", "").into());
                put(&format!("{part}Cmd"), text(p, "Cmd", "").into());
            }
            put("apiPaths", api_paths(&text(&n, "ApiPath", "api")).into());
        } else if let Some(p) = app("py-sites", python_site) {
            (server, plain) = ("python", false);
            put("python", true.into());
            put("pyRunning", (self.machine.app(&format!("pysite-{name}.json")).is_some() && port_open(port(&p))).into());
            put("pyPort", port_text(port(&p)).into());
            put("pyDir", text(&p, "Dir", "").into());
            put("pyCmd", text(&p, "Cmd", "python app.py").into());
            put("pyVenv", if p.get("Venv").and_then(Value::as_bool).unwrap_or(true) { "yes" } else { "no" }.into());
            put("pyVer", text(&p, "PyVer", "").into());
        } else if name == "mailpit" {
            server = "proxy";
        }
        let php = if s.php.starts_with("php@") { s.php } else { format!("php@{}", s.php) };
        for (k, v) in [
            ("name", Value::from(name)), ("domain", s.domain.into()), ("aliases", s.aliases.into()),
            ("php", if plain { php } else { "-".into() }.into()), ("root", if plain { s.root } else { String::new() }.into()),
            ("secure", s.secure.into()), ("enabled", enabled.into()), ("server", server.into()), ("tunnel", tunnel.into()),
            ("tool", tool.into()),
        ] {
            put(k, v);
        }
        Value::Object(o)
    }
}

/// For Windows: its own letters, with a zero at the end.
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The user's "start with Windows" entry: made with this command, or taken away.
pub fn start_at_login(command: Option<&str>) -> std::io::Result<()> {
    let (key, name) = (wide(RUN), wide("BHServe"));
    // SAFETY: ended strings; the size is the one of the text, in bytes.
    let code = unsafe {
        match command.map(wide) {
            Some(text) => RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, text.as_ptr().cast(), size_of_val(text.as_slice()) as u32),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()),
        }
    };
    let gone = command.is_none() && code == ERROR_FILE_NOT_FOUND;
    if code == 0 || gone { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code as i32)) }
}
pub fn starts_at_login() -> bool {
    let (key, name) = (wide(RUN), wide("BHServe"));
    let null = std::ptr::null_mut();
    // SAFETY: two ended strings; without places for an answer Windows only tells whether the value is there.
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, null, null.cast(), null.cast())
    };
    found == 0
}

pub fn settings(home: &Path) -> Settings {
    let user = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let text = read(home.join("config").join("bhserve.json")).unwrap_or_default();
    Settings::read(&text, &user, &|n| std::env::var(n).ok())
}

pub fn api(ctx: &Ctx) -> Result<Value, String> {
    let set = settings(&ctx.home);
    let s = State { home: &ctx.home, machine: Machine::new(ctx), processes: process_list() };
    // A closed port on this computer takes the full waiting time on Windows: the app sites are asked side by side.
    let list = sites(&ctx.home.join("nginx").join("sites"));
    let sites: Vec<Value> = std::thread::scope(|t| {
        let s = &s;
        let asked: Vec<_> = list
            .iter()
            .map(|(name, file, on)| {
                let app = ["node-sites", "py-sites"].iter().any(|d| ctx.home.join(d).join(format!("{name}.json")).is_file());
                (name, file, on, app.then(|| std::thread::Builder::new().spawn_scoped(t, move || s.site(name, file, *on)).ok()).flatten())
            })
            .collect();
        asked.into_iter().map(|(n, f, on, h)| h.and_then(|h| h.join().ok()).unwrap_or_else(|| s.site(n, f, *on))).collect()
    });
    Ok(json!({
        "config": {
            "tld": set.tld, "http_port": set.http_port, "https_port": set.https_port, "default_php": php_key(&set.default_php),
            "default_web": set.default_web, "brew_prefix": "", "sites_root": set.sites_root,
            // On Windows this switch has always been start_services_on_launch.
            "autostart": set.start_on_launch,
        },
        "services": s.services(&set),
        "sites": sites,
        "helper": true, // none on Windows: the engine asks for the administrator itself
        "brew": true,   // no Homebrew on Windows: never "missing"
        "cloudflared": s.installed("cloudflared", "cloudflared.exe"),
        "loginitem": starts_at_login(),
        "dbfast": false,
        "dbfastSupported": false,
    }))
}

/// The folders Windows itself gives the user or a program: never deleted, whatever is served from them.
pub fn known_folders() -> Vec<PathBuf> {
    let all = [
        &FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_RoamingAppData, &FOLDERID_LocalAppData, &FOLDERID_Profile, &FOLDERID_Windows,
        &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData, &FOLDERID_Public,
    ];
    all.into_iter().filter_map(known_folder).collect()
}
/// `C:\Windows\System32`, whatever the environment says.
pub fn windows_system() -> Option<PathBuf> {
    known_folder(&FOLDERID_System)
}
fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut text: PWSTR = std::ptr::null_mut();
    // SAFETY: a valid id and a place for the answer, which is a text that ends with 0 and is ours to free.
    unsafe {
        let good = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut text) >= 0 && !text.is_null();
        let path = good.then(|| {
            let len = (0..).take_while(|i| *text.add(*i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(text, len)))
        });
        CoTaskMemFree(text.cast());
        path
    }
}
