//! The status on Windows. The rules for its files are in win_rules.rs.

use crate::site::tool_version;
use crate::win_rules::{api_paths, has_program, is_under, node_site, php_key, python_site, sites, started_with, Settings, Vhost};
use crate::Ctx;
use serde_json::{json, Map, Value};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// `%LOCALAPPDATA%\BHServe`. The variable first: right after the login Windows itself can answer with a wrong folder.
pub fn data_dir() -> Option<PathBuf> {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    var("LOCALAPPDATA").or_else(|| Some(var("USERPROFILE")?.join("AppData").join("Local"))).map(|d| d.join("BHServe"))
}

// ── processes ───────────────────────────────────────────────────────────────

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle we opened, closed once.
        unsafe { CloseHandle(self.0) };
    }
}
/// A process that still runs.
fn open(pid: u32) -> Option<Handle> {
    // SAFETY: plain values; the result is checked.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    let h = (!h.is_null()).then(|| Handle(h))?;
    let mut code = 0;
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: a valid handle and a place for the answer.
    (unsafe { GetExitCodeProcess(h.0, &mut code) } != 0 && code == STILL_ACTIVE).then_some(h)
}
fn program_of(pid: u32) -> Option<String> {
    let h = open(pid)?;
    let mut buf = vec![0u16; 4096];
    let mut n = buf.len() as u32;
    // SAFETY: `n` is the size of `buf`.
    let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) } != 0;
    ok.then(|| String::from_utf16_lossy(buf.get(..n as usize).unwrap_or_default()))
}
/// In seconds since 1970.
fn start_of(pid: u32) -> Option<f64> {
    let h = open(pid)?;
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut start, mut a, mut b, mut c) = (zero, zero, zero, zero);
    // SAFETY: a valid handle and four places for the answers.
    let ok = unsafe { GetProcessTimes(h.0, &mut start, &mut a, &mut b, &mut c) } != 0;
    let ticks = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    ok.then_some(ticks as f64 / 1e7 - 11_644_473_600.0)
}
/// Name (small letters, with .exe) and number of every process.
fn process_list() -> Vec<(String, u32)> {
    let mut v = Vec::new();
    // SAFETY: plain values; the result is checked.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return v;
    }
    let snap = Handle(snap);
    // SAFETY: a structure of plain numbers, for which zero is valid.
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: a valid snapshot and an entry with its size set.
    let mut more = unsafe { Process32FirstW(snap.0, &mut e) } != 0;
    while more {
        let name: Vec<u16> = e.szExeFile.iter().copied().take_while(|c| *c != 0).collect();
        v.push((String::from_utf16_lossy(&name).to_lowercase(), e.th32ProcessID));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.0, &mut e) } != 0;
    }
    v
}

fn port_open(port: i64) -> bool {
    u16::try_from(port).ok().filter(|p| *p > 0).is_some_and(|p| {
        TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(400)).is_ok()
    })
}

// ── the snapshot ────────────────────────────────────────────────────────────

struct State<'a> {
    home: &'a Path,
    /// Where BHServe's own programs are: the user's downloads, then the ones that came with the app.
    bins: Vec<PathBuf>,
    processes: Vec<(String, u32)>,
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    crate::files::text(p).map(|t| t.trim_start_matches('\u{feff}').to_string())
}

impl State<'_> {
    fn installed(&self, tool: &str, program: &str) -> bool {
        self.bins.iter().any(|b| has_program(&b.join(tool), program))
    }
    /// Is this our copy of the tool? Somebody else's nginx is never ours. The folder can be a link to another place:
    /// Windows then tells where the program really is.
    fn ours(&self, pid: u32, tool: &str) -> bool {
        let Some(path) = program_of(pid) else { return false };
        self.bins.iter().map(|b| b.join(tool)).any(|dir| {
            is_under(&path, &dir.to_string_lossy()) || dir.canonicalize().is_ok_and(|d| is_under(&path, &d.to_string_lossy()))
        })
    }
    fn running(&self, tool: &str, programs: &[&str]) -> bool {
        self.processes.iter().any(|(name, pid)| programs.iter().any(|p| name == p) && self.ours(*pid, tool))
    }
    fn php_running(&self, version: &str) -> bool {
        let run = read(self.home.join("run").join(format!("php-{version}.json")));
        let pid = run.and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.get("Pid")?.as_u64());
        pid.and_then(|p| p.try_into().ok()).is_some_and(|p| self.ours(p, &format!("php/{version}")))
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

    /// Does the process a run file was written for still run?
    fn started(&self, file: &str, number: fn(&str) -> Option<u32>) -> bool {
        let file = self.home.join("run").join(file);
        let written = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let written = written.and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
        let start = read(&file).and_then(|t| number(&t)).and_then(start_of);
        matches!((start, written), (Some(s), Some(w)) if started_with(s, w))
    }
    fn app_started(&self, file: &str) -> bool {
        self.started(file, |t| serde_json::from_str::<Value>(t).ok()?.get("pid")?.as_u64()?.try_into().ok())
    }

    fn site(&self, name: &str, file: &Path, enabled: bool) -> Value {
        let apache = read(self.home.join("apache").join("sites").join(format!("{name}.conf"))).unwrap_or_default();
        let s = Vhost::parse(&read(file).unwrap_or_default(), &apache);
        let tool = matches!(name, "phpmyadmin" | "adminer" | "mailpit");
        let tunnel = if self.started(&format!("tunnel-{name}.pid"), |t| t.trim().parse().ok()) {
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
            put("feRunning", (self.app_started(&format!("nodesite-{name}-frontend.json")) && port_open(port(fe))).into());
            put("beRunning", be.is_some_and(|b| self.app_started(&format!("nodesite-{name}-backend.json")) && port_open(port(b))).into());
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
            put("pyRunning", (self.app_started(&format!("pysite-{name}.json")) && port_open(port(&p))).into());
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

/// The user's "start with Windows" entry.
fn starts_at_login() -> bool {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(r"Software\Microsoft\Windows\CurrentVersion\Run"), wide("BHServe"));
    let null = std::ptr::null_mut();
    // SAFETY: two ended strings; without places for an answer Windows only tells whether the value is there.
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, null, null.cast(), null.cast())
    };
    found == 0
}

pub fn api(ctx: &Ctx) -> Result<Value, String> {
    let user = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let text = read(ctx.home.join("config").join("bhserve.json")).unwrap_or_default();
    let set = Settings::read(&text, &user, &|n| std::env::var(n).ok());
    let mut bins = vec![ctx.home.join("bin")];
    bins.extend(std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("bin"))));
    let s = State { home: &ctx.home, bins, processes: process_list() };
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
