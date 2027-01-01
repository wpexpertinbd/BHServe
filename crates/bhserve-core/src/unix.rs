//! The status on macOS and Linux: `api`, `status` and `doctor`.

use crate::files::text as read;
use crate::processes::{all_output, output_of, test_folder, succeeds, system, Processes};
use crate::site::{tool_version, uses_bare_php, SiteFile};
use crate::{settings, versions, Ctx, Output, NOT_INITIALIZED};
use serde_json::{json, Map, Value};
use bhserve_admin::ports;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAC: bool = cfg!(target_os = "macos");
/// macOS, up to 2.0.2: it let the user run nginx as root.
pub const SUDOERS: &str = "/etc/sudoers.d/bhserve";
/// Linux: what the task `ports on` writes down, and what the system does with it.
const LINUX_PORTS: &str = "/etc/sysctl.d/60-bhserve.conf";
const LINUX_LOWEST: &str = "/proc/sys/net/ipv4/ip_unprivileged_port_start";

pub fn is_root() -> bool {
    // SAFETY: it takes nothing and can't fail.
    unsafe { libc::geteuid() == 0 }
}
/// The folder itself, not what a link points to.
pub fn is_of_root(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == 0)
}
/// Root may run this engine only for a BHServe that belongs to root itself: in the folder of a user, a link he made would
/// lead root somewhere else.
pub fn is_foreign_root(home: &Path) -> bool {
    if !is_root() {
        return false;
    }
    // Before the first setup it is not there yet.
    let nearest = home.ancestors().find(|p| std::fs::symlink_metadata(p).is_ok());
    MAC || caller().is_some() || !nearest.is_some_and(is_of_root)
}
/// Whom `sudo`, `pkexec` or our unit for the start of the computer started this for, when it is not root.
fn caller() -> Option<String> {
    ["SUDO_UID", "PKEXEC_UID", "BHSERVE_OWNER_UID"].iter().find_map(|n| std::env::var(n).ok()).filter(|u| u != "0")
}
/// A file of the system; in a test its stand-in.
pub fn system_file(path: &str) -> PathBuf {
    test_folder().map_or_else(|| path.into(), |t| t.join("system").join(path.trim_start_matches('/')))
}
pub fn is_program(p: &Path) -> bool {
    let Ok(c) = CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: `c` is a valid, ended string for the whole call.
    p.is_file() && unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}
/// The files of a folder with this ending, in the order of their names (no hidden ones), with the name before it.
fn files(dir: &Path, ending: &str) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|f| (f.file_name().to_string_lossy().into_owned(), f.path())).collect())
        .unwrap_or_default();
    v.retain(|(n, p)| !n.starts_with('.') && n.ends_with(ending) && p.exists());
    v.sort();
    v.into_iter().map(|(n, p)| (n.strip_suffix(ending).unwrap_or(&n).to_string(), p)).collect()
}

// ── services ────────────────────────────────────────────────────────────────

struct Service {
    key: String,
    /// The package that brings it.
    formula: String,
    /// The program that tells whether it is installed, and its version.
    bin: PathBuf,
    role: &'static str,
}

/// key, package, program below the prefix, role
type Row = (&'static str, &'static str, &'static str, &'static str);
const MAC_SERVICES: &[Row] = &[
    ("php", "php", "bin/php", "php"),
    ("php@8.6", "php", "opt/php/bin/php", "php"),
    ("php@8.5", "php@8.5", "opt/php@8.5/bin/php", "php"),
    ("php@8.4", "php@8.4", "opt/php@8.4/bin/php", "php"),
    ("php@8.3", "php@8.3", "opt/php@8.3/bin/php", "php"),
    ("php@8.2", "php@8.2", "opt/php@8.2/bin/php", "php"),
    ("php@8.1", "php@8.1", "opt/php@8.1/bin/php", "php"),
    ("php@8.0", "shivammathur/php/php@8.0", "opt/php@8.0/bin/php", "php"),
    ("php@7.4", "shivammathur/php/php@7.4", "opt/php@7.4/bin/php", "php"),
    ("nginx", "nginx", "bin/nginx", "web"),
    ("httpd", "httpd", "bin/httpd", "web"),
    ("mariadb", "mariadb", "opt/mariadb/bin/mariadb", "db"),
    ("mysql", "mysql", "opt/mysql/bin/mysql", "db"),
    ("postgresql@17", "postgresql@17", "opt/postgresql@17/bin/postgres", "db"),
    ("mongodb", "mongodb-community", "opt/mongodb-community/bin/mongod", "db"),
    ("redis", "redis", "bin/redis-server", "cache"),
    ("memcached", "memcached", "bin/memcached", "cache"),
    ("dnsmasq", "dnsmasq", "sbin/dnsmasq", "dns"),
    ("mkcert", "mkcert", "bin/mkcert", "tls"),
    ("mailpit", "mailpit", "bin/mailpit", "mail"),
    ("fnm", "fnm", "bin/fnm", "node"),
    ("python", "python@3.13", "opt/python@3.13/bin/python3.13", "python"),
];
/// @PG@ is the PostgreSQL version of this computer.
const LINUX_SERVICES: &[Row] = &[
    ("php@8.6", "php8.6-fpm", "usr/sbin/php-fpm8.6", "php"),
    ("php@8.5", "php8.5-fpm", "usr/sbin/php-fpm8.5", "php"),
    ("php@8.4", "php8.4-fpm", "usr/sbin/php-fpm8.4", "php"),
    ("php@8.3", "php8.3-fpm", "usr/sbin/php-fpm8.3", "php"),
    ("php@8.2", "php8.2-fpm", "usr/sbin/php-fpm8.2", "php"),
    ("php@8.1", "php8.1-fpm", "usr/sbin/php-fpm8.1", "php"),
    ("php@8.0", "php8.0-fpm", "usr/sbin/php-fpm8.0", "php"),
    ("php@7.4", "php7.4-fpm", "usr/sbin/php-fpm7.4", "php"),
    ("nginx", "nginx", "usr/sbin/nginx", "web"),
    ("httpd", "apache2", "usr/sbin/apache2", "web"),
    ("openlitespeed", "openlitespeed", "usr/local/lsws/bin/lswsctrl", "web"),
    ("mariadb", "mariadb-server", "usr/sbin/mariadbd", "db"),
    ("mysql", "mysql-server", "usr/sbin/mysqld", "db"),
    ("postgresql@@PG@", "postgresql-@PG@", "usr/lib/postgresql/@PG@/bin/postgres", "db"),
    ("mongodb", "mongodb-org-server", "usr/bin/mongod", "db"),
    ("redis", "redis-server", "usr/bin/redis-server", "cache"),
    ("memcached", "memcached", "usr/bin/memcached", "cache"),
    ("dnsmasq", "dnsmasq", "usr/sbin/dnsmasq", "dns"),
    ("mkcert", "mkcert", "usr/bin/mkcert", "tls"),
    ("mailpit", "mailpit", "usr/local/bin/mailpit", "mail"),
    ("fnm", "fnm", "usr/local/bin/fnm", "node"),
    ("python", "python3-venv", "usr/bin/python3", "python"),
];

/// The computer's own packages: Homebrew's folder on macOS, `/` on Linux.
struct Packages {
    prefix: PathBuf,
    /// Homebrew is there (Linux needs none: always).
    found: bool,
    /// Linux: the packages dpkg calls installed, of the few whose program does not tell.
    dpkg: Vec<String>,
}

/// Homebrew's folder.
#[cfg(target_os = "macos")]
pub fn package_folder() -> PathBuf {
    Packages::detect().prefix
}

impl Packages {
    fn detect() -> Packages {
        if !MAC {
            let list = output_of("dpkg-query", &["-W", "-f=${Package} ${Status}\n", "mariadb-server", "mysql-server*", "python3-venv"]);
            let dpkg = list.lines().filter(|l| l.contains("ok installed")).filter_map(|l| l.split(' ').next()).map(str::to_string);
            return Packages { prefix: test_folder().unwrap_or_else(|| "/".into()), found: true, dpkg: dpkg.collect() };
        }
        if let Some(prefix) = test_folder() {
            return Packages { prefix, found: true, dpkg: Vec::new() };
        }
        // An app opened from the Finder has no Homebrew in its PATH.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let usual = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "/usr/local/sbin"].map(PathBuf::from);
        let brew = usual.into_iter().chain(std::env::split_paths(&path)).find(|d| is_program(&d.join("brew")));
        let prefix = brew.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        Packages { found: prefix.is_some(), prefix: prefix.unwrap_or_else(|| "/opt/homebrew".into()), dpkg: Vec::new() }
    }

    fn services(&self) -> Vec<Service> {
        let pg = if MAC { String::new() } else { postgres_version() };
        let rows = if MAC { MAC_SERVICES } else { LINUX_SERVICES };
        rows.iter()
            .map(|(key, formula, bin, role)| Service {
                key: key.replace("@PG@", &pg),
                formula: formula.replace("@PG@", &pg),
                bin: self.prefix.join(bin.replace("@PG@", &pg)),
                role,
            })
            .collect()
    }

    fn installed(&self, s: &Service) -> bool {
        let has = |p: fn(&str) -> bool| self.dpkg.iter().any(|d| p(d));
        match s.key.as_str() {
            // MariaDB brings a `mysqld` too, and Python itself is always there.
            "mariadb" if !MAC => has(|d| d == "mariadb-server"),
            "mysql" if !MAC => has(|d| d.starts_with("mysql-server")),
            "python" if !MAC => has(|d| d == "python3-venv"),
            _ => is_program(&s.bin),
        }
    }
}

/// The installed one, else the one this Ubuntu or Debian ships.
fn postgres_version() -> String {
    let installed = std::fs::read_dir("/usr/lib/postgresql").ok().and_then(|d| {
        d.flatten()
            .filter(|v| is_program(&v.path().join("bin/postgres")))
            .filter_map(|v| v.file_name().to_string_lossy().parse::<u32>().ok())
            .max()
    });
    if let Some(v) = installed {
        return v.to_string();
    }
    let os = read("/etc/os-release").unwrap_or_default();
    let field = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)).unwrap_or_default().trim_matches(['"', '\'']).to_string();
    match format!("{}{}", field("ID="), field("VERSION_ID=")).as_str() {
        "ubuntu22.04" => "14".into(),
        "ubuntu24.04" => "16".into(),
        "ubuntu26.04" => "18".into(),
        "debian12" => "15".into(),
        "debian13" => "17".into(),
        _ => {
            let shipped = output_of("apt-cache", &["depends", "postgresql"]);
            let v = shipped.lines().find_map(|l| l.split_once("Depends: postgresql-")?.1.parse::<u32>().ok());
            v.unwrap_or(16).to_string()
        }
    }
}

/// The databases, caches and mail catcher that run, by package. macOS: what `brew services list` calls "started", asked
/// from launchd directly (Homebrew needs 0.7 s for it). Linux: systemd.
fn background(services: &[(Service, bool)]) -> Vec<String> {
    let ours = || services.iter().filter(|(s, installed)| matches!(s.role, "db" | "cache" | "mail") && (*installed || MAC)).map(|(s, _)| s);
    if MAC {
        // The login's own list and the one of the user in general, where a service started over SSH can be.
        // SAFETY: it takes nothing and can't fail.
        let uid = unsafe { libc::getuid() };
        let list = ["gui", "user"].map(|d| output_of("launchctl", &["print", &format!("{d}/{uid}")])).concat();
        let running: Vec<&str> = launchd_running(&list).collect();
        return ours().filter(|s| running.contains(&s.formula.as_str())).map(|s| s.formula.clone()).collect();
    }
    let units: Vec<String> = ours().map(|s| unit(&s.key).to_string()).collect();
    if units.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["is-active"];
    args.extend(units.iter().map(String::as_str));
    let states = output_of("systemctl", &args);
    ours().zip(states.lines()).filter(|(_, state)| systemd_active(state)).map(|(s, _)| s.formula.clone()).collect()
}
/// Its name in systemd.
pub fn unit(key: &str) -> &str {
    match key {
        "mongodb" => "mongod",
        "redis" => "redis-server",
        k if k.starts_with("postgresql@") => "postgresql",
        k => k,
    }
}
fn systemd_active(state: &str) -> bool {
    matches!(state.trim(), "active" | "reloading" | "refreshing")
}
/// "722  0  sh.brew.redis" (before Homebrew 5: homebrew.mxcl.redis). No number: loaded, but not running.
fn launchd_running(list: &str) -> impl Iterator<Item = &str> {
    list.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        w.next()?.parse::<u32>().ok().filter(|pid| *pid > 0)?;
        let label = w.nth(1)?;
        label.strip_prefix("sh.brew.").or_else(|| label.strip_prefix("homebrew.mxcl."))
    })
}

// ── everything that is asked once per snapshot ──────────────────────────────

pub(crate) struct State<'a> {
    home: &'a Path,
    /// As written in our servers' command lines.
    home_text: String,
    pub config: Value,
    packages: Packages,
    services: Vec<(Service, bool)>,
    pub processes: Processes,
}

impl State<'_> {
    pub fn new(ctx: &Ctx, config: Value) -> State<'_> {
        let packages = Packages::detect();
        let services = packages.services().into_iter().map(|s| { let i = packages.installed(&s); (s, i) }).collect();
        State { home: &ctx.home, home_text: format!("{}/", ctx.home.to_string_lossy()), config, packages, services, processes: Processes::now() }
    }

    pub fn home(&self) -> &Path {
        self.home
    }
    pub fn setting(&self, key: &str, default: &str) -> String {
        settings::get(&self.config, key, default)
    }
    pub fn is_installed(&self, key: &str) -> bool {
        self.services.iter().any(|(s, i)| s.key == key && *i)
    }
    fn ours(&self, pid_file: &str) -> bool {
        self.processes.server(&self.home.join("run").join(pid_file), &self.home_text)
    }

    pub fn php_running(&self, key: &str) -> bool {
        self.ours(&format!("php-{}.pid", php_label(key)))
    }

    pub fn default_php(&self) -> String {
        default_php_key(&self.config)
    }
    /// What somebody calls a PHP: "8.4", "php@8.4", or "default".
    pub fn php_named(&self, word: &str) -> String {
        if matches!(word, "" | "default") { self.default_php() } else { settings::php_key(word) }
    }

    pub fn enabled(&self, key: &str, chosen: Option<&str>, default_php: &str) -> bool {
        match chosen {
            Some(list) => list.lines().any(|l| l == key),
            // Linux finds *.test through /etc/hosts and keeps dnsmasq off.
            None => matches!(key, "nginx" | "mariadb") || (MAC && key == "dnsmasq") || key == default_php,
        }
    }

    /// Homebrew's unnumbered `php` is one of the numbered versions once more. It is hidden unless something uses it.
    pub fn hide_bare_php(&self) -> bool {
        let Some((bare, true)) = self.services.iter().find(|(s, _)| s.key == "php") else { return false };
        let mentions = |dir: &str, test: fn(&str) -> bool| {
            files(&self.home.join(dir), ".conf").iter().any(|(_, f)| read(f).is_some_and(|t| test(&t)))
        };
        if self.setting("default_php", "8.5") == "php"
            || mentions("nginx/sites", uses_bare_php)
            || mentions("apache/sites", |t| t.contains("php-default.sock"))
        {
            return false;
        }
        let Ok(real) = bare.bin.canonicalize() else { return false };
        self.services.iter().any(|(s, i)| *i && s.key.starts_with("php@") && s.bin.canonicalize().is_ok_and(|p| p == real))
    }

    fn services_json(&self) -> Vec<Value> {
        let hidden = self.hide_bare_php();
        let shown: Vec<&(Service, bool)> = self.services.iter().filter(|(s, _)| !(hidden && s.key == "php")).collect();
        let installed: Vec<PathBuf> = shown.iter().filter(|(_, i)| *i).map(|(s, _)| s.bin.clone()).collect();
        let mut versions = versions::of(&installed).into_iter();
        let background = background(&self.services);
        let chosen = read(self.home.join("config/enabled"));
        let default_php = self.default_php();
        let rows = shown.into_iter().map(|(s, installed)| {
            let running = match s.role {
                "php" => self.php_running(&s.key),
                "web" => match s.key.as_str() {
                    "nginx" => self.ours("nginx.pid"),
                    "httpd" => self.ours("httpd.pid"),
                    _ => *installed && openlitespeed_running(&self.processes),
                },
                // Linux: only a helper there, so it counts as ready once it is installed.
                "dns" => (!MAC && *installed) || succeeds("pgrep", &["-x", "dnsmasq"]),
                // Not servers: ready once installed.
                "tls" | "node" | "python" => *installed,
                _ => background.contains(&s.formula),
            };
            let version = if *installed { versions.next().unwrap_or_default() } else { String::new() };
            json!({ "key": s.key, "formula": s.formula, "role": s.role, "installed": installed, "running": running,
                    "enabled": self.enabled(&s.key, chosen.as_deref(), &default_php), "version": version })
        });
        rows.collect()
    }

    fn sites_json(&self) -> Vec<Value> {
        let dir = self.home.join("nginx/sites");
        let on = files(&dir, ".conf").into_iter().map(|f| (f, true));
        let off = files(&dir, ".conf.disabled").into_iter().map(|f| (f, false));
        on.chain(off).map(|((name, file), enabled)| self.site_json(&name, &read(file).unwrap_or_default(), enabled)).collect()
    }

    fn site_json(&self, name: &str, text: &str, enabled: bool) -> Value {
        let s = SiteFile::parse(text);
        let run = self.home.join("run");
        let shared = self.processes.server(&run.join(format!("tunnel-{name}.pid")), "cloudflared");
        let tunnel = if shared { read(run.join(format!("tunnel-{name}.url"))).unwrap_or_default() } else { String::new() };
        let mut o = Map::new();
        let mut put = |k: &str, v: Value| drop(o.insert(k.to_string(), v));
        match s.server.as_str() {
            "node" => match read(self.home.join(format!("node-sites/{name}.json"))).map(app_settings) {
                None => put("node", false.into()),
                Some(get) => {
                    let part = |p: &str| self.processes.app(&run.join(format!("node-{name}-{p}.pid")));
                    put("node", true.into());
                    put("feRunning", part("fe").into());
                    put("beRunning", (!get("be_dir").is_empty() && part("be")).into());
                    for (k, from) in [("fePort", "fe_port"), ("bePort", "be_port"), ("feDir", "fe_dir"), ("beDir", "be_dir"),
                                      ("feCmd", "fe_cmd"), ("beCmd", "be_cmd"), ("apiPaths", "api_paths")] {
                        put(k, get(from).into());
                    }
                }
            },
            "python" => match read(self.home.join(format!("py-sites/{name}.json"))).map(app_settings) {
                None => put("python", false.into()),
                Some(get) => {
                    put("python", true.into());
                    put("pyRunning", self.processes.app(&run.join(format!("py-{name}.pid"))).into());
                    for (k, from) in [("pyPort", "port"), ("pyDir", "dir"), ("pyCmd", "cmd"), ("pyVenv", "venv"), ("pyVer", "pyver")] {
                        put(k, get(from).into());
                    }
                }
            },
            _ => {}
        }
        let tool = matches!(name, "phpmyadmin" | "adminer" | "mailpit");
        if tool {
            put("version", tool_version(name, &s.root).into());
        }
        for (k, v) in [
            ("name", Value::from(name)), ("domain", s.domain.into()), ("aliases", s.aliases.into()), ("php", s.php.into()),
            ("root", s.root.into()), ("secure", s.secure.into()), ("enabled", enabled.into()), ("server", s.server.into()),
            ("tunnel", tunnel.trim_end_matches('\n').into()), ("tool", tool.into()),
        ] {
            put(k, v);
        }
        Value::Object(o)
    }

    // ── macOS: ports 80 and 443 ─────────────────────────────────────────────
    pub fn ports_ready(&self) -> bool {
        ports_passed_on(self.home, &self.config)
    }

    // ── for starting and stopping (`commands.rs`) ───────────────────────────

    pub fn prefix(&self) -> String {
        // Linux: the packages are in the system's own folders.
        if MAC || self.packages.prefix != Path::new("/") { self.packages.prefix.to_string_lossy().into_owned() } else { String::new() }
    }
    pub fn program(&self, key: &str) -> String {
        self.services.iter().find(|(s, _)| s.key == key).map(|(s, _)| s.bin.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn is_known(&self, key: &str) -> bool {
        self.services.iter().any(|(s, _)| s.key == key)
    }
    /// key, role
    pub fn installed_rows(&self) -> Vec<(String, &'static str)> {
        self.services.iter().filter(|(_, i)| *i).map(|(s, _)| (s.key.clone(), s.role)).collect()
    }
    /// What starts by itself. Without a list of the user it is the usual ones.
    pub fn enabled_keys(&self) -> Vec<String> {
        let default = self.default_php();
        match read(self.home.join("config/enabled")) {
            Some(list) => list.lines().filter(|l| !l.is_empty()).map(str::to_string).collect(),
            None => self.services.iter().filter(|(s, _)| self.enabled(&s.key, None, &default)).map(|(s, _)| s.key.clone()).collect(),
        }
    }
    /// The versions that have settings of ours.
    pub fn php_pools(&self) -> Vec<String> {
        files(&self.home.join("php"), ".conf").iter().filter_map(|(n, _)| n.strip_prefix("php-")).map(key_of_label).collect()
    }
    /// The versions the sites use that are switched on.
    pub fn site_php_keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        for (_, file) in files(&self.home.join("nginx/sites"), ".conf") {
            let text = read(file).unwrap_or_default();
            // Behind Apache or OpenLiteSpeed the socket is in their files: the first line has the version.
            keys.push(SiteFile::parse(&text).php);
            keys.extend(text.split("php-").skip(1).filter_map(|t| t.split_once(".sock")).map(|(label, _)| key_of_label(label)));
        }
        keys.retain(|k| settings::is_php_key(k));
        keys.sort();
        keys.dedup();
        keys
    }
    /// The files of all sites that are switched on, or why this list would not be complete: whatever is made from it would
    /// lose the sites that are missing.
    pub fn site_texts(&self) -> Result<Vec<(String, String)>, String> {
        let folder = self.home.join("nginx/sites");
        let not = |e: std::io::Error| format!("{} can't be read: {e}", folder.display());
        let all = match std::fs::read_dir(&folder) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            all => all.map_err(not)?,
        };
        let mut sites = Vec::new();
        for file in all {
            let file = file.map_err(not)?;
            let name = file.file_name().to_string_lossy().into_owned();
            let Some(name) = name.strip_suffix(".conf").filter(|n| !n.starts_with('.')) else { continue };
            sites.push((name.to_string(), read(file.path()).ok_or_else(|| format!("the site {name} can't be read"))?));
        }
        sites.sort();
        Ok(sites)
    }
    /// The program that serves this version's sites.
    pub fn php_server(&self, key: &str) -> PathBuf {
        if !MAC {
            let version = if key == "php" { self.default_php() } else { key.into() };
            return self.packages.prefix.join(format!("usr/sbin/php-fpm{}", php_label(&version)));
        }
        let formula = self.services.iter().find(|(s, _)| s.key == key).map_or(key, |(s, _)| s.formula.as_str());
        match formula.rsplit('/').next() {
            Some(keg) if key != "php" => self.packages.prefix.join("opt").join(keg).join("sbin/php-fpm"),
            _ => self.packages.prefix.join("sbin/php-fpm"),
        }
    }

    pub fn place(&self, c: &crate::programs::Computer) -> Result<crate::vhost::Place, String> {
        place(self.home, &self.config, c)
    }

    /// May nginx's ports only be used by the administrator, as things are?
    pub fn needs_root_ports(&self) -> bool {
        let port = |key, usual| settings::port(&self.config, key, usual);
        if MAC {
            return (port("http_port", 80) < 1024 || port("https_port", 443) < 1024) && !self.ports_ready();
        }
        !is_root() && port("http_port", 80).min(port("https_port", 443)) < lowest_port()
    }

    /// Asked now, not from the start of this command.
    pub fn is_running_now(&self, key: &str) -> bool {
        let now = Processes::now();
        match key {
            "nginx" => !now.all_with("nginx: master", &format!("{}nginx/nginx.conf", self.home_text)).is_empty(),
            "httpd" => now.server(&self.home.join("run/httpd.pid"), &self.home_text),
            _ => openlitespeed_running(&now),
        }
    }
    pub fn service_runs(&self, key: &str) -> bool {
        if key == "openlitespeed" {
            return self.is_running_now(key);
        }
        self.services.iter().find(|(s, _)| s.key == key).is_some_and(|(s, _)| background(&self.services).contains(&s.formula))
    }

    pub fn has_brew(&self) -> bool {
        self.packages.found
    }
    pub fn brew(&self, args: &[&str]) -> Command {
        let bin = self.packages.prefix.join("bin");
        let mut c = Command::new(bin.join("brew"));
        // An app opened from the Finder has no Homebrew in its PATH.
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
        c.args(args).env("PATH", format!("{}:{}:{path}", bin.display(), self.packages.prefix.join("sbin").display()));
        // Handed over from root we still have these. Homebrew would then use another place, which macOS refuses.
        for name in ["SUDO_USER", "SUDO_UID", "SUDO_GID", "SUDO_COMMAND", "SUDO_HOME"] {
            c.env_remove(name);
        }
        c.stdin(Stdio::null());
        c
    }
    pub fn keys(&self) -> Vec<String> {
        self.services.iter().map(|(s, _)| s.key.clone()).collect()
    }
    pub fn formula(&self, key: &str) -> String {
        self.services.iter().find(|(s, _)| s.key == key).map(|(s, _)| s.formula.clone()).unwrap_or_default()
    }
    /// Which version Homebrew has in use.
    pub fn keg(&self, key: &str) -> Option<PathBuf> {
        let formula = self.formula(key);
        std::fs::read_link(self.packages.prefix.join("opt").join(formula.rsplit('/').next()?)).ok()
    }

    /// Start or stop a database, a cache or Mailpit. What was said, and whether it worked.
    pub fn control(&self, action: &str, key: &str) -> (String, bool) {
        let formula = self.services.iter().find(|(s, _)| s.key == key).map(|(s, _)| s.formula.as_str()).unwrap_or_default();
        let mut c = if MAC {
            self.brew(&["services", action, formula])
        } else {
            // Never with a question: where the rule for these is missing, `bhserve-admin` does it.
            let mut c = system(if is_root() { "systemctl" } else { "sudo" });
            if !is_root() {
                c.args(["-n", "systemctl"]);
            }
            c.args([action, unit(key)]);
            c
        };
        match c.output() {
            Ok(o) => (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.success()),
            Err(e) => (format!("Error: {e}"), false),
        }
    }
}

fn key_of_label(label: &str) -> String {
    if label == "default" { "php".into() } else { format!("php@{label}") }
}

/// Is a site switched on that this server runs? ("apache", "ols")
pub fn apache_sites(home: &Path, server: &str) -> bool {
    files(&home.join("nginx/sites"), ".conf").iter().any(|(_, f)| read(f).is_some_and(|t| t.contains(&format!("server={server}"))))
}

/// The default PHP as a key: "8.5" and "php@8.5" are both allowed in the settings.
pub fn default_php_key(config: &Value) -> String {
    let v = settings::get(config, "default_php", "8.5");
    if v == "php" {
        return v;
    }
    let v = v.strip_prefix("php@").unwrap_or(&v);
    // Linux: the default may not exist for this release. Then it is the newest installed one.
    if !MAC && !is_program(Path::new(&format!("/usr/sbin/php-fpm{v}"))) {
        if let Some(v) = newest_php(Path::new("/usr/sbin")) {
            return format!("php@{v}");
        }
    }
    format!("php@{v}")
}

/// What the servers' files are made from.
pub fn place(home: &Path, config: &Value, c: &crate::programs::Computer) -> Result<crate::vhost::Place, String> {
    Ok(crate::vhost::Place {
        home: home.to_str().ok_or("BHServe's folder has a name that can't be written into nginx's files")?.into(),
        prefix: c.prefix.clone(),
        http: settings::port(config, "http_port", 80),
        https: settings::port(config, "https_port", 443),
        ports_passed_on: ports_passed_on(home, config),
        user: c.user.clone(),
        group: c.group.clone(),
    })
}

/// macOS sends ports 80 and 443 to nginx, which then runs as the user.
pub fn ports_passed_on(home: &Path, config: &Value) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(rules) = read(system_file(ports::RULES)).filter(|_| MAC && system_file(ports::DAEMON).is_file()) else { return false };
    let uid = std::fs::metadata(home).map_or(0, |m| m.uid());
    let wanted = ports::rules(settings::port(config, "http_port", 80), settings::port(config, "https_port", 443), uid);
    rules.trim_end() == wanted.trim_end()
}

/// Linux: from this port on every user may listen.
fn lowest_port() -> u16 {
    read(system_file(LINUX_LOWEST)).and_then(|p| p.trim().parse().ok()).unwrap_or(1024)
}
fn ports_owner() -> Option<u32> {
    read(system_file(LINUX_PORTS))?.lines().find_map(|l| l.strip_prefix("# bhserve-user-uid=")?.parse().ok())
}
/// Linux: nginx runs as this user, who may use port 80, and who may start and stop the databases.
pub fn linux_without_password() -> bool {
    // SAFETY: it takes nothing and can't fail.
    lowest_port() <= 80 && ports_owner() == Some(unsafe { libc::getuid() })
}
/// Linux: this system keeps the ports below 1024 for the administrator, whatever is set (`ports on` found out).
pub fn linux_ports_refused() -> bool {
    // SAFETY: as above.
    let mine = ports_owner() == Some(unsafe { libc::getuid() });
    mine && lowest_port() > 80 && read(system_file(LINUX_PORTS)).is_some_and(|t| t.lines().any(|l| l == ports::REFUSED))
}
/// Linux: another user of this computer has that. It is for one.
pub fn linux_of_another() -> bool {
    // SAFETY: the first can't fail, and of the second's answer only "somebody" or "nobody" is used.
    ports_owner().is_some_and(|u| unsafe { u != libc::getuid() && !libc::getpwuid(u).is_null() })
}

/// Linux: servers of ours that belong to root, from a BHServe up to 2.6: "php@8.5", "httpd", "nginx", in the order in which
/// they have to start.
pub fn servers_of_root(home: &Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    if MAC || is_root() {
        return Vec::new();
    }
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter(|p| p.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()));
    let of_root = all.filter(|p| std::fs::metadata(p.path()).is_ok_and(|m| m.uid() == 0));
    let lines = of_root.filter_map(|p| Some(String::from_utf8_lossy(&std::fs::read(p.path().join("cmdline")).ok()?).replace('\0', " ")));
    let mut found: Vec<String> = lines.filter(|l| ports::is_ours(l, home)).map(|l| server_of(&l)).collect();
    found.sort_by_key(|k| (!k.starts_with("php"), k.clone()));
    found.dedup();
    found
}
fn server_of(line: &str) -> String {
    if line.starts_with("nginx") {
        return "nginx".into();
    }
    match line.split_once("/php-").and_then(|(_, l)| l.split_once(".conf")).filter(|_| line.starts_with("php-fpm")) {
        Some((label, _)) => key_of_label(label),
        None => "httpd".into(),
    }
}

fn openlitespeed_running(p: &Processes) -> bool {
    let answers = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], 8088).into(), std::time::Duration::from_millis(500)).is_ok();
    answers
        || ["/var/run/openlitespeed.pid", "/tmp/lshttpd/lshttpd.pid"].iter().any(|f| ["litespeed", "lshttpd"].iter().any(|n| p.server(Path::new(f), n)))
        || succeeds("pgrep", &["-x", "litespeed"])
}

fn newest_php(dir: &Path) -> Option<String> {
    let number = |v: &str| Some((v.split_once('.')?.0.parse::<u32>().ok()?, v.split_once('.')?.1.parse::<u32>().ok()?));
    let all = std::fs::read_dir(dir).ok()?.flatten();
    let versions = all.filter_map(|f| f.file_name().to_string_lossy().strip_prefix("php-fpm").and_then(number));
    versions.max().map(|(major, minor)| format!("{major}.{minor}"))
}
pub fn php_label(key: &str) -> &str {
    if key == "php" { "default" } else { key.strip_prefix("php@").unwrap_or(key) }
}

/// The settings of a Node or Python app: one `"key": "value"` per line.
pub fn app_settings(text: String) -> impl Fn(&str) -> String {
    move |key| {
        let start = format!("\"{key}\": \"");
        let value = text.lines().find_map(|l| Some(l.strip_prefix(&start)?.rsplit_once('"')?.0)).unwrap_or_default();
        let mut out = String::new();
        let mut chars = value.chars().peekable();
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some('"' | '\\') if c == '\\' => out.extend(chars.next()),
                _ => out.push(c),
            }
        }
        out
    }
}

// ── the commands ────────────────────────────────────────────────────────────

pub fn api(ctx: &Ctx) -> Result<Value, String> {
    if !ctx.initialized() {
        return Err(NOT_INITIALIZED.into());
    }
    let s = State::new(ctx, settings::read(&ctx.home)?);
    let etc = s.packages.prefix.join("etc/my.cnf.d");
    let user = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let fast = ["bhserve-fast.cnf", "dev-speed.cnf"].iter().any(|f| etc.join(f).is_file());
    let ready = s.ports_ready();
    let sudoers = MAC && system_file(SUDOERS).is_file();
    let (cloudflared, login) = if MAC {
        (s.packages.prefix.join("bin/cloudflared"), user.join("Library/LaunchAgents/com.biswashost.bhserve.login.plist").is_file())
    } else {
        (ctx.home.join("bin/cloudflared"), succeeds("systemctl", &["is-enabled", "bhserve.service"]))
    };
    Ok(json!({
        "services": s.services_json(),
        "sites": s.sites_json(),
        "helper": if MAC { ready || sudoers } else { linux_without_password() },
        "brew": s.packages.found,
        "cloudflared": is_program(&cloudflared),
        "loginitem": login,
        "dbfast": fast,
        "dbfastSupported": MAC && s.is_installed("mariadb"),
        // The old password-less rule is still in use: nginx runs as root until the one-time step.
        "rootNginx": sudoers && !ready,
        "config": s.config,
    }))
}

/// Text for the terminal.
struct Page(String);
impl Page {
    fn put(&mut self, s: &str) {
        self.0.push_str(s);
        self.0.push('\n');
    }
    fn title(&mut self, s: &str) {
        self.put(&format!("\n\x1b[1m{s}\x1b[0m"));
    }
    fn ok(&mut self, s: &str) {
        self.put(&format!("  \x1b[32m✓\x1b[0m {s}"));
    }
    fn no(&mut self, s: &str) {
        self.put(&format!("  \x1b[31m✗\x1b[0m {s}"));
    }
    fn warn(&mut self, s: &str) {
        self.put(&format!("  \x1b[33m!\x1b[0m {s}"));
    }
    fn info(&mut self, s: &str) {
        self.put(&format!("  \x1b[2m{s}\x1b[0m"));
    }
}

pub fn status(ctx: &Ctx) -> Output {
    let mut p = Page(String::new());
    p.title("BHServe status");
    let Some(text) = read(ctx.home.join("config/bhserve.json")) else {
        p.put("  not initialized (run: bhserve init)");
        return Output::text(p.0);
    };
    p.0.push_str(&text);
    let processes = Processes::now();
    let run = ctx.home.join("run");
    let ours = format!("{}/", ctx.home.to_string_lossy());
    let line = |p: &mut Page, name: &str, file: &str| {
        let file = run.join(file);
        if processes.server(&file, &ours) {
            p.ok(&format!("{name} (pid {})", read(&file).unwrap_or_default().trim()));
        } else {
            p.info(&format!("{name} stopped"));
        }
    };
    p.title("Running");
    line(&mut p, "nginx", "nginx.pid");
    for (pool, _) in files(&ctx.home.join("php"), ".conf") {
        if let Some(label) = pool.strip_prefix("php-") {
            let key = if label == "default" { "php".to_string() } else { format!("php@{label}") };
            line(&mut p, &format!("php-fpm {key}"), &format!("php-{label}.pid"));
        }
    }
    p.0.push_str(&site_list(ctx));
    Output::text(p.0)
}

pub fn site_list(ctx: &Ctx) -> String {
    let mut p = Page(String::new());
    p.title("BHServe sites");
    let sites = files(&ctx.home.join("nginx/sites"), ".conf");
    for (name, file) in &sites {
        let s = SiteFile::parse(&read(file).unwrap_or_default());
        let scheme = if s.secure { "https" } else { "http" };
        p.ok(&format!("{name:<18} \x1b[2m{}  [{}]  {scheme}\x1b[0m", s.domain, s.php));
    }
    if sites.is_empty() {
        p.info("no sites yet — bhserve site add <name>");
    }
    p.0
}

pub fn doctor(ctx: &Ctx) -> Output {
    let mut p = Page(String::new());
    let packages = Packages::detect();
    let services: Vec<(Service, bool)> = packages.services().into_iter().map(|s| { let i = packages.installed(&s); (s, i) }).collect();
    let bins: Vec<PathBuf> = services.iter().filter(|(_, i)| *i).map(|(s, _)| s.bin.clone()).collect();
    let mut versions = versions::of(&bins).into_iter();
    if MAC {
        doctor_mac(ctx, &mut p, &packages, &services, &mut versions);
    } else {
        doctor_linux(&mut p, &services, &mut versions);
    }
    Output::text(p.0)
}

fn doctor_mac(ctx: &Ctx, p: &mut Page, packages: &Packages, services: &[(Service, bool)], versions: &mut dyn Iterator<Item = String>) {
    let first = |s: String| s.lines().next().unwrap_or_default().to_string();
    p.title("BHServe doctor — environment");
    if packages.found {
        let brew = packages.prefix.join("bin/brew");
        let mut ask = std::process::Command::new(brew);
        ask.arg("--version").stderr(std::process::Stdio::null());
        let v = all_output(ask).0;
        p.ok(&format!("Homebrew: {}  (prefix {})", first(v), packages.prefix.display()));
    } else {
        p.no("Homebrew NOT found — install from https://brew.sh");
    }
    match first(output_of("xcode-select", &["-p"])).as_str() {
        "" => p.warn("Xcode/CLT not found (only needed to build the GUI app)"),
        dir => p.ok(&format!("Xcode CLT: {dir}")),
    }
    if ctx.home.is_dir() {
        p.ok(&format!("config root: {}", ctx.home.display()));
    } else {
        p.warn("not initialized — run: bhserve init");
    }
    p.title("Engines (installed via Homebrew)");
    for (s, installed) in services {
        if *installed {
            p.ok(&format!("{:<14} \x1b[2m{}\x1b[0m", s.key, versions.next().unwrap_or_default()));
        } else {
            p.no(&format!("{:<14} \x1b[2mnot installed (bhserve install {})\x1b[0m", s.key, s.key));
        }
    }
    p.title("Ports & coexistence");
    for port in [80, 443] {
        if succeeds("lsof", &["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN"]) {
            p.warn(&format!("port {port} is in use (likely ServBay/another server) — free it before BHServe binds it"));
        } else {
            p.ok(&format!("port {port} is free"));
        }
    }
    if succeeds("pgrep", &["-lf", "-i", "servbay"]) {
        p.warn("ServBay is running — stop it before starting BHServe web/DNS (you chose: own 80/443/.test)");
    } else {
        p.ok("ServBay not running");
    }
    p.put("\n\x1b[2mNext: bhserve init · install <svc> · site add <name> · secure <name>.test · dns · start\x1b[0m");
}

fn doctor_linux(p: &mut Page, services: &[(Service, bool)], versions: &mut dyn Iterator<Item = String>) {
    p.title("BHServe doctor  (Linux / apt)");
    match output_of("apt-get", &["--version"]).lines().next() {
        Some(v) => p.ok(&format!("apt: {v}")),
        None => p.no("apt-get not found"),
    }
    if succeeds("systemctl", &["is-system-running"]) {
        p.ok("systemd is running");
    } else {
        p.warn("systemd not the init system (some features need it)");
    }
    p.title("Installed services");
    for (s, _) in services.iter().filter(|(_, i)| *i) {
        p.ok(&format!("{}  ({})", s.key, versions.next().unwrap_or_default()));
    }
    p.title("Port / daemon conflicts");
    for port in [80, 443, 3306, 53] {
        if !output_of("ss", &["-ltnH", &format!("( sport = :{port} )")]).is_empty() {
            p.info(&format!("something is listening on :{port}"));
        }
    }
    if succeeds("systemctl", &["is-enabled", "--quiet", "nginx"]) {
        p.warn("the distro 'nginx' unit is enabled — BHServe runs its own; run: sudo systemctl disable --now nginx");
    }
    if succeeds("systemctl", &["is-enabled", "--quiet", "apache2"]) {
        p.warn("the distro 'apache2' unit is enabled — disable it: sudo systemctl disable --now apache2");
    }
    if succeeds("systemctl", &["is-active", "--quiet", "systemd-resolved"]) {
        p.info("systemd-resolved owns 127.0.0.53:53 — BHServe uses /etc/hosts for *.test by default (wildcard dnsmasq is opt-in)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_running_homebrew_services_count() {
        let list = "PID\tStatus\tLabel\n722\t0\tsh.brew.redis\n-\t2\thomebrew.mxcl.dnsmasq\n9\t0\thomebrew.mxcl.mariadb\n5\t0\tcom.apple.x\n";
        assert_eq!(launchd_running(list).collect::<Vec<_>>(), ["redis", "mariadb"]);
        assert!(systemd_active("active") && !systemd_active("activating") && !systemd_active("inactive"));
    }

    #[test]
    fn app_settings_keep_quotes_and_backslashes() {
        let get = app_settings("{\n\"fe_dir\": \"/a b\",\n\"fe_cmd\": \"say \\\"hi\\\" C:\\\\x\",\n\"be_dir\": \"\"\n}".into());
        assert_eq!((get("fe_dir"), get("fe_cmd"), get("be_dir"), get("none")), ("/a b".into(), "say \"hi\" C:\\x".into(), String::new(), String::new()));
    }

    #[test]
    fn whose_server() {
        for (line, key) in [
            ("nginx: master process /usr/sbin/nginx -c /home/u/.bhserve/nginx/nginx.conf", "nginx"),
            ("php-fpm: master process (/home/u/.bhserve/php/php-8.4.conf)", "php@8.4"),
            ("/usr/sbin/apache2 -f /home/u/.bhserve/apache/httpd.conf -k start", "httpd"),
        ] {
            assert_eq!(server_of(line), key);
        }
    }
}
