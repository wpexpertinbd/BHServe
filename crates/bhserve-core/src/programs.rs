//! Starting and stopping what runs as the user on macOS and Linux: PHP, Node and Python apps, and the servers of
//! [`crate::servers`]. The old engine calls it
//! with what it knows about this computer, and carries out the `next` lines (see [`crate::report`]):
//!   bhserve-engine _run --prefix P --user U --group G -- node start shop
//!
//! A program is only stopped when it is surely ours: its command line names our folder, or it began at the time that
//! was written down when we started it.

use crate::change::Change;
use crate::processes::{ask, birth_text, children, everything, output_of, Listen, Processes};
use crate::report::Report;
use crate::sites::write;
use crate::unix::{app_settings, php_label};
use crate::{files, settings, Ctx, Output};
use std::fs::{File, OpenOptions};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// What the old engine knows about this computer.
pub(crate) struct Computer {
    pub prefix: String,
    pub user: String,
    pub group: String,
    pub nginx: String,
    pub apache: String,
    pub cloudflared: String,
    /// For PHP: its server program, Mailpit's (empty: not installed), and the socket of MariaDB or MySQL.
    pub fpm: String,
    mailpit: String,
    pub socket: String,
}

pub(crate) struct Run<'a> {
    pub home: &'a Path,
    /// As written in our servers' command lines.
    pub home_text: &'a str,
    pub computer: Computer,
    pub report: Report,
    /// One start or stop at a time: two at once would start it twice, and the first one would be forgotten.
    pub lock: Option<File>,
}

impl Computer {
    /// Found by this engine itself. What depends on the PHP version is set before each start.
    pub fn of(state: &crate::unix::State) -> Computer {
        let word = |args: &[&str]| output_of("id", args).trim().to_string();
        let prefix = state.prefix();
        Computer {
            user: word(&["-un"]),
            group: word(&["-gn"]),
            nginx: state.program("nginx"),
            apache: state.program("httpd"),
            cloudflared: format!("{prefix}/bin/cloudflared"),
            mailpit: if state.is_installed("mailpit") { state.program("mailpit") } else { String::new() },
            fpm: String::new(),
            socket: String::new(),
            prefix,
        }
    }
}

/// Said to the user already.
pub(crate) struct Failed;
pub(crate) type Done = Result<(), Failed>;

/// None: not a command that has moved, the old engine does all of it.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<Output> {
    let split = args.iter().position(|a| a == "--")?;
    let (options, rest) = args.split_at(split);
    let option = |name: &str| options.windows(2).find_map(|w| matches!(w, [n, _] if n == name).then(|| w.last().cloned())?);
    let more = |name: &str| option(name).unwrap_or_default();
    let computer = Computer {
        prefix: option("--prefix")?, user: option("--user")?, group: option("--group")?,
        fpm: more("--fpm"), mailpit: more("--mailpit"), socket: more("--socket"),
        nginx: more("--nginx"), apache: more("--apache"), cloudflared: more("--cloudflared"),
    };
    let words: Vec<&str> = rest.iter().skip(1).map(String::as_str).collect();
    let mut r = Run { home: &ctx.home, home_text: ctx.home.to_str()?, computer, report: Report::default(), lock: None };
    let known = matches!(words.as_slice(), ["node" | "python", "start" | "stop", _] | ["php", "start" | "stop" | "write", _]
        | ["apache", "start" | "stop" | "reload" | "write"] | ["nginx", "start" | "stop" | "reload"] | ["tunnel", "start" | "stop", _]);
    if !known {
        return None;
    }
    let done = match crate::files::lock(&ctx.home, "programs.lock") {
        Err(e) => {
            r.report.no(format!("another start or stop can't be waited for: {e}"));
            Err(Failed)
        }
        Ok(one) => { r.lock = Some(one); match words.as_slice() {
            ["apache", "start"] => r.apache_start(),
            ["apache", "stop"] => r.apache_stop(),
            ["apache", "reload"] => r.apache_reload(),
            ["apache", _] => r.apache_write(),
            ["nginx", "start"] => r.nginx_start(),
            ["nginx", "stop"] => r.nginx_stop(),
            ["nginx", _] => r.nginx_reload(),
            ["tunnel", "start", name] => r.tunnel_start(name),
            ["tunnel", _, name] => r.tunnel_stop(name),
            ["node", "start", name] => r.node_start(name),
            ["node", _, name] => r.node_stop(name),
            ["python", "start", name] => r.python_start(name),
            ["python", _, name] => r.python_stop(name),
            [_, verb, key] if settings::is_php_key(key) => match *verb {
                "start" => r.php_start(key),
                "stop" => r.php_stop(key),
                _ => r.php_write(key),
            },
            [_, _, key] => r.refuse(format!("unknown PHP version: {key}")),
            _ => Err(Failed),
        } }
    };
    Some(Output { code: i32::from(done.is_err()), stdout: r.report.into_text().into_bytes(), stderr: Vec::new() })
}

/// One folder deep and nothing else: the name becomes part of file names.
pub(crate) fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// An app of the user, ready to be started.
struct App {
    /// "shop fe"
    title: String,
    /// "node-shop-fe": its pid file and its log.
    file: String,
    folder: String,
    command: String,
    port: String,
    path: String,
    more: Vec<(&'static str, String)>,
}

impl Run<'_> {
    pub(crate) fn refuse(&mut self, why: impl AsRef<str>) -> Done {
        self.report.no(why);
        Err(Failed)
    }
    pub(crate) fn pid_file(&self, name: &str) -> PathBuf {
        self.home.join("run").join(format!("{name}.pid"))
    }

    // ── apps ────────────────────────────────────────────────────────────────

    fn app_file(&mut self, folder: &str, kind: &str, name: &str) -> Result<String, Failed> {
        let text = is_name(name).then(|| files::text(self.home.join(folder).join(format!("{name}.json")))).flatten();
        text.ok_or_else(|| {
            let _ = self.refuse(format!("no {kind} site: {}", if name.is_empty() { "<name>" } else { name }));
            Failed
        })
    }

    fn node_start(&mut self, name: &str) -> Done {
        let get = app_settings(self.app_file("node-sites", "node", name)?);
        let prefix = &self.computer.prefix;
        // Laravel behind a Node site runs with the default PHP.
        let all = settings::read(self.home).unwrap_or_default();
        let php = settings::get(&all, "default_php", "8.5");
        let php = php.strip_prefix("php@").unwrap_or(&php);
        let path = format!("{}/bin:{prefix}/opt/php@{php}/bin:{prefix}/bin:/usr/bin:/bin:/usr/sbin:/sbin", self.home_text);
        let authority = self.certificate_authority();
        let mut begun = Vec::new();
        // The backend first: the frontend may ask it at once.
        for part in ["be", "fe"] {
            let field = |k: &str| get(&format!("{part}_{k}"));
            let file = format!("node-{name}-{part}");
            let ran = Processes::now().app(&self.pid_file(&file));
            let done = self.start_app(&App {
                title: format!("{name} {part}"),
                file: file.clone(),
                folder: field("dir"),
                command: field("cmd"),
                port: field("port"),
                path: path.clone(),
                more: vec![("NODE_EXTRA_CA_CERTS", authority.clone())],
            });
            if done.is_err() {
                // Half a site only holds a port.
                begun.iter().for_each(|f: &String| self.stop_app(f));
                return done;
            }
            if !ran {
                begun.push(file);
            }
        }
        self.report.next("web");
        self.report.ok(format!("node site {name} → https://{}  (first request compiles; give it a few seconds)", get("domain")));
        Ok(())
    }
    /// So that Node trusts our own certificates. mkcert is optional: then there is nothing to trust.
    fn certificate_authority(&self) -> String {
        let mut c = Command::new(format!("{}/bin/mkcert", self.computer.prefix));
        c.arg("-CAROOT").stderr(Stdio::null());
        let (folder, good) = ask(c, Duration::from_secs(10), Listen::ToEnd, everything);
        if good && !folder.trim().is_empty() { format!("{}/rootCA.pem", folder.trim()) } else { String::new() }
    }
    pub(crate) fn node_stop(&mut self, name: &str) -> Done {
        if !is_name(name) {
            return self.refuse("usage: bhserve nodesite stop <name>");
        }
        for part in ["fe", "be"] {
            self.stop_app(&format!("node-{name}-{part}"));
        }
        self.report.ok(format!("node site {name} stopped"));
        Ok(())
    }

    fn python_start(&mut self, name: &str) -> Done {
        let get = app_settings(self.app_file("py-sites", "python", name)?);
        let prefix = &self.computer.prefix;
        let folder = get("dir");
        let version = Some(get("pyver")).filter(|v| !v.is_empty()).unwrap_or_else(|| "3.13".into());
        // The project's own environment first: `python`, `gunicorn` and `flask` are the ones in there.
        let own = format!("{folder}/.venv/bin");
        let own = if get("venv") == "yes" && Path::new(&own).is_dir() { format!("{own}:") } else { String::new() };
        self.start_app(&App {
            title: name.into(),
            file: format!("py-{name}"),
            command: get("cmd"),
            port: get("port"),
            path: format!("{own}{prefix}/opt/python@{version}/bin:{prefix}/bin:/usr/bin:/bin:/usr/sbin:/sbin"),
            more: vec![("PYTHONUNBUFFERED", "1".into())],
            folder,
        })?;
        self.report.next("web");
        self.report.ok(format!("python site {name} → https://{}", get("domain")));
        Ok(())
    }
    pub(crate) fn python_stop(&mut self, name: &str) -> Done {
        if !is_name(name) {
            return self.refuse("usage: bhserve pysite stop <name>");
        }
        self.stop_app(&format!("py-{name}"));
        self.report.ok(format!("python site {name} stopped"));
        Ok(())
    }

    fn start_app(&mut self, app: &App) -> Done {
        // A Node site needs no backend.
        if app.command.is_empty() || app.folder.is_empty() {
            return Ok(());
        }
        if !Path::new(&app.folder).is_dir() {
            self.report.warn(format!("{}: dir not found ({})", app.title, app.folder));
            return Err(Failed);
        }
        let pid_file = self.pid_file(&app.file);
        if Processes::now().app(&pid_file) {
            self.report.ok(format!("{} already running", app.title));
            return Ok(());
        }
        let log = format!("logs/{}.log", app.file);
        let mut c = Command::new("bash");
        c.arg("-c").arg(&app.command).current_dir(&app.folder);
        c.env("PATH", &app.path).env("PORT", &app.port).envs(app.more.iter().map(|(k, v)| (k, v)));
        match self.launch(c, &pid_file, &self.home.join(&log)) {
            Ok(mut child) => {
                let pid = child.id();
                // A wrong command ends at once. One that ended well can have left its app running.
                let mut end = None;
                wait_for(Duration::from_millis(600), || { end = child.try_wait().ok().flatten(); end.is_some() });
                if end.is_some_and(|e| !e.success()) {
                    remove_pid_file(&pid_file);
                    return self.refuse(format!("{} ended right after its start — see {log}", app.title));
                }
                self.report.ok(format!("{} started (pid {pid}, port {})  → {log}", app.title, app.port));
                Ok(())
            }
            Err(e) => self.refuse(format!("{} could not be started: {e}", app.title)),
        }
    }

    /// Start a program that stays, and write down which one it is.
    pub(crate) fn launch(&self, mut c: Command, pid_file: &Path, log: &Path) -> Result<Child, String> {
        let log = OpenOptions::new().create(true).append(true).open(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let errors = log.try_clone().map_err(|e| e.to_string())?;
        // Its own group: closing the terminal, or Ctrl+C in it, does not end the app.
        let mut child = c.process_group(0).stdin(Stdio::null()).stdout(log).stderr(errors).spawn().map_err(|e| e.to_string())?;
        let pid = child.id();
        // One that can't be found again could never be stopped: then it does not stay.
        let mark = mark_file(pid_file);
        let noted = std::fs::write(pid_file, format!("{pid}\n")).and_then(|()| std::fs::write(&mark, birth_text(pid)));
        if let Err(e) = noted {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(pid_file);
            return Err(format!("{}: {e}", pid_file.display()));
        }
        Ok(child)
    }

    /// End the app of a pid file with everything it started, and wait until it is gone: its port is free then.
    fn stop_app(&self, file: &str) {
        let pid_file = self.pid_file(file);
        if let Some(pid) = Processes::now().app(&pid_file).then(|| pid_in(&pid_file)).flatten() {
            let all: Vec<(u32, String)> = children(pid).into_iter().map(|p| (p, birth_text(p))).collect();
            for (p, _) in &all {
                signal(*p, libc::SIGTERM);
            }
            wait_for(Duration::from_secs(5), || all.iter().all(|(p, _)| !exists(*p)));
            // By now an ended one's number can belong to another program: only the very same process is forced.
            for (p, born) in &all {
                if !born.trim().is_empty() && birth_text(*p) == *born {
                    signal(*p, libc::SIGKILL);
                }
            }
        }
        remove_pid_file(&pid_file);
    }

    // ── PHP ─────────────────────────────────────────────────────────────────

    fn php_pid(&self, key: &str) -> Option<u32> {
        // By its own settings file: after a restart of the computer another PHP version can have the number.
        let (label, home) = (php_label(key), self.home_text);
        let file = self.pid_file(&format!("php-{label}"));
        Processes::now().server(&file, &format!("{home}/php/php-{label}.conf")).then(|| pid_in(&file)).flatten()
    }

    pub(crate) fn php_start(&mut self, key: &str) -> Done {
        let label = php_label(key).to_string();
        let conf = self.home.join(format!("php/php-{label}.conf"));
        if !Path::new(&self.computer.fpm).is_file() {
            self.report.warn(format!("{key} php-fpm missing"));
            return Err(Failed);
        }
        let own_ini = self.home.join(format!("php/ini/{label}/php.ini"));
        // Written again when it lacks something newer versions of BHServe put there, when Mailpit came or went, and when
        // php.ini was edited since: which of our defaults still apply?
        let fresh = files::text(&conf).is_some_and(|t| {
            let mail = t.lines().find_map(|l| l.strip_prefix("php_admin_value[sendmail_path] = ")?.split(' ').next()).unwrap_or_default();
            ["mysqli.default_socket", "session.save_path", DEFAULTS_NOTE].iter().all(|n| t.contains(n)) && mail == self.computer.mailpit
        });
        if let Some(pid) = self.php_pid(key) {
            if fresh || !may_signal(pid) {
                self.report.ok(format!("php-fpm {key} already running (pid {pid})"));
                return Ok(());
            }
            // One that runs with such an old file starts again with the new one.
            self.php_stop(key)?;
        }
        let ini = self.php_ini(&own_ini);
        let changed = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let edited = ini.as_deref().is_some_and(|ini| changed(ini) > changed(&conf));
        if !fresh || edited {
            if let Err(why) = self.write_pool(key, &conf, ini.as_deref()) {
                // An older file still works.
                if !conf.is_file() {
                    return self.refuse(why);
                }
                self.report.warn(why);
            }
        }
        // Our folder first, then PHP's usual one (the empty name after the colon): ionCube must be loaded before opcache.
        let more = self.home.join(format!("php/conf.d/{label}"));
        if let Err(e) = std::fs::create_dir_all(&more) {
            return self.refuse(format!("{}: {e}", more.display()));
        }
        let mut c = Command::new(&self.computer.fpm);
        if own_ini.is_file() {
            c.arg("-c").arg(&own_ini);
        }
        c.arg("-y").arg(&conf).arg("-p").arg(self.home).env("PHP_INI_SCAN_DIR", format!("{}:", more.display()));
        let (said, good) = self.start_server(c, &format!("php-{label}"));
        if good {
            self.report.ok(format!("php-fpm {key} started"));
            return Ok(());
        }
        for line in said.lines().filter(|l| !l.trim().is_empty()) {
            self.report.no(line);
        }
        self.refuse(format!("php-fpm {key} failed to start"))
    }

    /// Start a program that goes to the background by itself. What it says goes to a file, not to a pipe: the server
    /// that stays behind can hold a pipe open for ever.
    pub(crate) fn start_server(&self, mut c: Command, name: &str) -> (String, bool) {
        let said = self.home.join("run").join(format!("{name}.said"));
        let _ = std::fs::remove_file(&said);
        let result = (|| -> std::io::Result<bool> {
            let out = OpenOptions::new().create_new(true).write(true).open(&said)?;
            let errors = out.try_clone()?;
            Ok(c.stdin(Stdio::null()).stdout(out).stderr(errors).process_group(0).status()?.success())
        })();
        let text = files::text(&said).unwrap_or_default();
        let _ = std::fs::remove_file(&said);
        result.map_or_else(|e| (e.to_string(), false), |good| (text, good))
    }

    pub(crate) fn php_stop(&mut self, key: &str) -> Done {
        let Some(pid) = self.php_pid(key) else {
            self.report.info(format!("php-fpm {key} not running"));
            return Ok(());
        };
        signal(pid, libc::SIGTERM);
        // A start right after this would see the old one and do nothing.
        if !wait_for(Duration::from_secs(5), || !exists(pid)) {
            return self.refuse(format!("php-fpm {key} did not stop"));
        }
        self.report.ok(format!("php-fpm {key} stopped"));
        Ok(())
    }

    /// Write the settings of a version's server; one that runs starts again with them.
    pub(crate) fn php_write(&mut self, key: &str) -> Done {
        if !Path::new(&self.computer.fpm).is_file() {
            self.report.warn(format!("{key} not installed; skipping pool"));
            return Err(Failed);
        }
        let label = php_label(key);
        let conf = self.home.join(format!("php/php-{label}.conf"));
        let ini = self.php_ini(&self.home.join(format!("php/ini/{label}/php.ini")));
        if let Err(why) = self.write_pool(key, &conf, ini.as_deref()) {
            return self.refuse(why);
        }
        self.report.ok(format!("php-fpm pool: {}  (socket {}/run/php-{label}.sock)", conf.display(), self.home_text));
        // Linux in the administrator mode: PHP runs as root there, and root's half starts it again right after this.
        if self.php_pid(key).is_some_and(may_signal) {
            let quiet = std::mem::take(&mut self.report);
            let again = self.php_stop(key).and_then(|()| self.php_start(key));
            let said = std::mem::replace(&mut self.report, quiet);
            if again.is_err() {
                self.report.add(said);
                return Err(Failed);
            }
            self.report.ok(format!("php-fpm {key} reloaded (new settings)"));
        }
        Ok(())
    }

    /// The php.ini this version's sites use.
    fn php_ini(&self, own: &Path) -> Option<PathBuf> {
        if own.is_file() {
            return Some(own.into());
        }
        let mut c = Command::new(&self.computer.fpm);
        c.arg("-i").stderr(Stdio::null());
        let (text, _) = ask(c, Duration::from_secs(10), Listen::ToEnd, everything);
        text.lines().find_map(|l| l.strip_prefix("Loaded Configuration File => ")).filter(|p| p.starts_with('/')).map(PathBuf::from)
    }

    fn write_pool(&self, key: &str, conf: &Path, ini: Option<&Path>) -> Result<(), String> {
        let label = php_label(key);
        let sessions = self.home.join(format!("tmp/php-sessions-{label}"));
        std::fs::create_dir_all(&sessions).map_err(|e| format!("{}: {e}", sessions.display()))?;
        let c = &self.computer;
        let ini = ini.and_then(files::text).unwrap_or_default();
        let mut change = Change::default();
        write(&mut change, conf, &pool(key, self.home_text, &c.user, &c.group, &c.socket, &ini, &c.mailpit))?;
        change.keep();
        Ok(())
    }
}

// ── the text of a pool ──────────────────────────────────────────────────────

const DEFAULTS_NOTE: &str = "; BHServe defaults (a value you change in php.ini wins)";
/// name, ours, what every php.ini comes with
const DEFAULTS: &[(&str, &str, &str)] = &[
    ("upload_max_filesize", "2048M", "2M"),
    ("post_max_size", "2048M", "8M"),
    ("memory_limit", "512M", "128M"),
    ("max_execution_time", "600", "30"),
    ("max_input_time", "600", "60"),
    ("max_input_vars", "10000", "1000"),
    ("date.timezone", "UTC", ""),
    ("opcache.enable", "1", ""),
    ("opcache.memory_consumption", "192", "128"),
    ("opcache.max_accelerated_files", "20000", "10000"),
    ("realpath_cache_size", "4096k", "4096k"),
];

/// Big uploads and app-friendly limits. A value the user changed in php.ini wins; only a missing one, or the one every
/// php.ini comes with, is replaced.
fn defaults(ini: &str) -> String {
    let mut text = format!("{DEFAULTS_NOTE}\n");
    for (name, ours, stock) in DEFAULTS {
        let theirs = ini.lines().rev().find_map(|l| {
            let v = l.trim_start().strip_prefix(name)?.trim_start().strip_prefix('=')?.trim_start();
            let v = v.strip_prefix('"').unwrap_or(v);
            Some(v.split(['"', ';']).next().unwrap_or_default().trim_end())
        });
        if theirs.is_none_or(|v| v.is_empty() || v == *stock) {
            text.push_str(&format!("php_admin_value[{name}] = {ours}\n"));
        }
    }
    text
}

fn pool(key: &str, home: &str, user: &str, group: &str, socket: &str, ini: &str, mailpit: &str) -> String {
    let label = php_label(key);
    let mail = if mailpit.is_empty() { String::new() } else { format!("php_admin_value[sendmail_path] = {mailpit} sendmail -t --smtp-addr 127.0.0.1:1025\n") };
    format!(
        "; BHServe PHP-FPM pool — {key}
[global]
pid = {home}/run/php-{label}.pid
error_log = {home}/logs/php-{label}.log
daemonize = yes

[www]
; Set so php-fpm works whether started as the user (directive ignored) or as root
; via an elevated 'start all' (workers then drop to the user, not root → sockets stay
; user-owned so nginx workers can read them).
user = {user}
group = {group}
listen = {home}/run/php-{label}.sock
listen.owner = {user}
listen.group = {group}
listen.mode = 0660
pm = dynamic
pm.max_children = 12
pm.start_servers = 2
pm.min_spare_servers = 1
pm.max_spare_servers = 4
pm.max_requests = 500
php_admin_value[error_log] = {home}/logs/php-{label}.error.log
php_admin_flag[log_errors] = on
; ── pin sessions/uploads/temp to a BHServe-writable dir. php_admin_value also beats a
;    site's .user.ini, so an imported site carrying a server path (session.save_path=
;    /var/cpanel/php_sessions etc.) can't break sessions here. ──
php_admin_value[session.save_path] = {home}/tmp/php-sessions-{label}
php_admin_value[upload_tmp_dir] = {home}/tmp
php_admin_value[sys_temp_dir] = {home}/tmp
; ── pin the DB socket so DB_HOST=localhost reaches MariaDB on ANY PHP build ──
; (portable static PHP defaults to /tmp/mysql.sock or empty, which misses a distro
;  MariaDB on /run/mysqld/mysqld.sock → WordPress \"Error establishing a DB connection\")
php_admin_value[mysqli.default_socket] = {socket}
php_admin_value[pdo_mysql.default_socket] = {socket}
php_admin_value[mysql.default_socket] = {socket}
{}{mail}",
        defaults(ini)
    )
}

// ── processes ───────────────────────────────────────────────────────────────

pub(crate) fn mark_file(pid_file: &Path) -> PathBuf {
    let mut m = pid_file.as_os_str().to_owned();
    m.push(".at");
    m.into()
}
/// Never 0, 1 or a negative number: a signal to those reaches far more than one program.
pub(crate) fn pid_in(file: &Path) -> Option<u32> {
    files::text(file)?.trim().parse().ok().filter(|p| *p > 1 && i32::try_from(*p).is_ok())
}
pub(crate) fn signal(pid: u32, which: i32) {
    if let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 1) {
        // SAFETY: plain numbers.
        unsafe { libc::kill(pid, which) };
    }
}
/// Is it a program of this user?
fn may_signal(pid: u32) -> bool {
    // SAFETY: plain numbers; signal 0 only asks.
    i32::try_from(pid).is_ok_and(|p| p > 1 && unsafe { libc::kill(p, 0) } == 0)
}
fn exists(pid: u32) -> bool {
    // A program that has ended but was not collected yet has a number still; `Z` is its state.
    let state = output_of("ps", &["-o", "stat=", "-p", &pid.to_string()]);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}
/// Forget a program that has ended.
pub(crate) fn remove_pid_file(pid_file: &Path) {
    let _ = std::fs::remove_file(pid_file);
    let _ = std::fs::remove_file(mark_file(pid_file));
}
pub(crate) fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_value_in_php_ini_wins() {
        let d = defaults(" memory_limit = 128M ; stock\nmax_input_time=\"90\"\npost_max_size = 1G\npost_max_size = 8M\n;upload_max_filesize = 5M\nmemory_limits = 1\nopcache.enable=\n");
        for (line, there) in [("memory_limit] = 512M", true), ("max_input_time]", false), ("post_max_size] = 2048M", true), ("upload_max_filesize] = 2048M", true), ("opcache.enable] = 1", true)] {
            assert_eq!(d.contains(line), there, "{line}");
        }
    }

    #[test]
    fn names_stay_in_their_folder() {
        assert!(is_name("a.b-c_1"));
        for bad in ["", "../x", "a/b", ".x", "a b", "a\n"] {
            assert!(!is_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn no_signal_to_everybody() {
        let f = std::env::temp_dir().join(format!("bhserve-one-{}", std::process::id()));
        for bad in ["0", "1", "-1", "4294967295", "x", ""] {
            assert!(std::fs::write(&f, bad).is_ok() && pid_in(&f).is_none(), "{bad}");
        }
        let _ = std::fs::remove_file(&f);
    }
}
