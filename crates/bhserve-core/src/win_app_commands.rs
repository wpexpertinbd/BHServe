//! `nodesite …`, `pysite …`, `node …` and `tunnel …` on Windows: web apps of the user behind nginx, the Node versions, and
//! sites that are shown to the internet for a while.

use crate::report::print;
use crate::win_commands::{info, ok, title, unknown, warn, Done, Work};
use crate::win_get;
use crate::win_processes::{ask, quiet, Said};
use crate::win_rules::is_name;
use crate::win_run::{app_port, one, windows_folder, Run};
use crate::win_words::{backend_paths, is_node_version, node_versions, values};
use crate::windows::read;
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One of the two kinds.
#[derive(Clone, Copy, PartialEq)]
pub enum App {
    Node,
    Python,
}
use App::{Node, Python};

impl App {
    fn folder(self) -> &'static str {
        if self == Node { "node-sites" } else { "py-sites" }
    }
    fn word(self) -> &'static str {
        if self == Node { "node" } else { "python" }
    }
}

/// How long `npm install` may take.
const LONG: Duration = Duration::from_secs(3600);

/// 0: not a number.
fn port(text: &str) -> i64 {
    text.parse().unwrap_or(0)
}

impl Work<'_> {
    pub fn app(&mut self, app: App, words: &[&str]) -> Done {
        let at = |i: usize| words.get(i).copied().unwrap_or_default();
        let name = at(1);
        match (at(0), app) {
            ("add", Node) => self.add_node(name, words.get(2..).unwrap_or_default()),
            ("add", Python) => self.add_python(name, words.get(2..).unwrap_or_default()),
            ("start", _) => self.start_app(app, name),
            ("stop", _) => self.stop_app(app, name),
            ("restart", _) => {
                self.stop_app(app, name)?;
                std::thread::sleep(Duration::from_millis(400));
                self.start_app(app, name)
            }
            ("rm" | "remove", _) => {
                self.settings_of(app, name)?;
                self.change(&["site", "remove", name, "", ""])
            }
            ("npm", Node) => self.npm(name, at(2)),
            ("pip", Python) => self.pip(name),
            ("" | "list", _) => {
                self.list_apps(app);
                Ok(())
            }
            _ => unknown(),
        }
    }

    fn settings_of(&self, app: App, name: &str) -> Result<Value, String> {
        Run::new(self.ctx).app_settings(app.folder(), name).ok_or_else(|| format!("no {}-app '{name}'", app.word()))
    }
    fn start_app(&self, app: App, name: &str) -> Done {
        let (mut said, done) = one(self.ctx, &[app.word(), "start", name]);
        said.show();
        done.map(ok)
    }
    fn stop_app(&self, app: App, name: &str) -> Done {
        self.settings_of(app, name)?;
        let (mut said, done) = one(self.ctx, &[app.word(), "stop", name]);
        said.show();
        done.map(ok)
    }
    /// The domain of the app that was saved.
    fn save_app(&mut self, app: App, name: &str, settings: &Value) -> Result<String, String> {
        let good = name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !name.is_empty() && !name.starts_with('-');
        if !good {
            return Err(format!("invalid name '{name}'"));
        }
        self.change(&["site", "app", name, app.word(), &settings.to_string()])?;
        Run::new(self.ctx).site(name).map(|s| s.v.domain).ok_or_else(|| format!("no such site: {name}"))
    }

    fn add_node(&mut self, name: &str, words: &[&str]) -> Done {
        let [dir, command, number, be_dir, be_command, be_number, new, old] = values(words, [
            ("fe-dir", ""), ("fe-cmd", ""), ("fe-port", ""), ("be-dir", ""), ("be-cmd", ""), ("be-port", ""), ("api-paths", ""), ("api", "api"),
        ]);
        let (at, be_at) = (port(number), port(be_number));
        if dir.trim().is_empty() || command.trim().is_empty() || at <= 0 {
            return Err("frontend dir, cmd and port are required".into());
        }
        let backend = !be_dir.trim().is_empty();
        if backend && (be_command.trim().is_empty() || be_at <= 0) {
            return Err("the backend needs a folder, a command and a port".into());
        }
        if backend && at == be_at {
            return Err("frontend and backend need different ports".into());
        }
        let paths = backend_paths(new, old)?;
        let back = if backend { json!({ "Dir": be_dir, "Cmd": be_command, "Port": be_at }) } else { Value::Null };
        let app = json!({ "Name": name, "ApiPath": paths, "Frontend": { "Dir": dir, "Cmd": command, "Port": at }, "Backend": back });
        let domain = self.save_app(Node, name, &app)?;
        title(format!("Node-app '{name}' saved"));
        info(format!("url    : {}://{domain}", self.scheme(&domain)));
        info(format!("frontend: {command}  (dir {dir}, :{at})"));
        if backend {
            info(format!("backend : {be_command}  (dir {be_dir}, :{be_at})  · {paths} → backend"));
        }
        self.start_app(Node, name)
    }

    fn add_python(&mut self, name: &str, words: &[&str]) -> Done {
        let [dir, command, number, venv] = values(words, [("dir", ""), ("cmd", ""), ("port", ""), ("venv", "yes")]);
        let (at, venv) = (port(number), !matches!(venv, "no" | "false" | "0"));
        let command = if command.trim().is_empty() { "python app.py" } else { command };
        if dir.trim().is_empty() || at <= 0 {
            return Err("a project folder and a port are required".into());
        }
        if !Path::new(dir).is_dir() {
            return Err(format!("folder not found: {dir}"));
        }
        let new = self.settings_of(Python, name).is_err();
        let python = Run::new(self.ctx).m.find("python", "python.exe");
        let version = python.as_deref().map(|exe| {
            let mut c = quiet(exe);
            c.arg("--version");
            ask(c, "", Duration::from_secs(30)).text().trim().trim_start_matches("Python ").to_string()
        });
        let app = json!({ "Name": name, "Dir": dir, "Port": at, "Venv": venv, "Cmd": command, "PyVer": version.unwrap_or_default() });
        let domain = self.save_app(Python, name, &app)?;
        if new && self.has_mkcert() {
            if let Err(why) = self.secure(&domain) {
                warn(format!("HTTPS is not on: {why} (the app works over http)"));
            }
        }
        if venv {
            title("Creating virtualenv (.venv)");
            make_environment(python.as_deref(), Path::new(dir)).map_err(|why| format!("the app is saved, but its virtualenv could not be made: {why}"))?;
            ok("virtualenv ready (.venv) — run 'pip install' from the row menu for requirements.txt");
        }
        title(format!("Python-app '{name}' saved"));
        info(format!("url : {}://{domain}", self.scheme(&domain)));
        info(format!("run : {command}  (dir {dir}, :{at})"));
        info(
            "tip : the PORT env var is set for your app — read os.environ['PORT'] in code, or use %PORT% in the command \
             (e.g. \"gunicorn app:app -b 127.0.0.1:%PORT%\").",
        );
        self.start_app(Python, name)
    }

    fn npm(&self, name: &str, part: &str) -> Done {
        let part = match part { "" | "fe" | "frontend" => "frontend", "be" | "backend" => "backend", _ => return Err(format!("unknown part: {part} (fe or be)")) };
        let failed = format!("npm install ({part}) failed for {name}");
        let app = self.settings_of(Node, name).map_err(|why| format!("{failed}: {why}"))?;
        let half = app.get(if part == "backend" { "Backend" } else { "Frontend" }).filter(|p| p.is_object());
        let half = half.ok_or_else(|| format!("{failed}: {name} has no {part}"))?;
        let dir = half.get("Dir").and_then(Value::as_str).unwrap_or_default();
        if !Path::new(dir).is_dir() {
            return Err(format!("{failed}: {part} folder not found: {dir}"));
        }
        let node: Vec<PathBuf> = Run::new(self.ctx).node_folder().into_iter().collect();
        let said = in_folder("npm install", dir, &node, &[]);
        if said.good {
            ok(format!("npm install ({part}) complete for {name}"));
        }
        long_answer(said, failed)
    }

    fn pip(&self, name: &str) -> Done {
        let failed = format!("pip install failed for {name}");
        let app = self.settings_of(Python, name).ok();
        let dir = app.as_ref().and_then(|a| a.get("Dir")?.as_str()).filter(|d| Path::new(d).is_dir());
        let (Some(app), Some(dir)) = (&app, dir) else { return Err(format!("{failed}: no python-app directory")) };
        let what = if Path::new(dir).join("requirements.txt").is_file() { "-r requirements.txt" } else { "--upgrade pip" };
        // The project's own environment first.
        let own = Path::new(dir).join(".venv").join("Scripts");
        let own = Some(own).filter(|o| app.get("Venv").and_then(Value::as_bool).unwrap_or(true) && o.is_dir());
        // `python -m pip`: pip's own program can't replace itself on Windows ("--upgrade pip").
        let command = match &own {
            Some(own) => format!("\"{}\" -m pip install {what}", own.join("python.exe").display()),
            None => format!("python -m pip install {what}"),
        };
        let ours = Run::new(self.ctx).m.find("python", "python.exe").and_then(|e| Some(e.parent()?.to_path_buf()));
        let folders: Vec<PathBuf> = own.into_iter().chain(ours).collect();
        let said = in_folder(&command, dir, &folders, &[("PORT", app_port(app).to_string()), ("PYTHONUNBUFFERED", "1".into())]);
        if said.good {
            ok(format!("pip install complete for {name}"));
        }
        long_answer(said, failed)
    }

    fn list_apps(&self, app: App) {
        let r = Run::new(self.ctx);
        title(if app == Node { "Node-app sites" } else { "Python-app sites" });
        let mut all = r.apps_in(app.folder()).unwrap_or_default().into_iter().map(|(_, name)| name).collect::<Vec<_>>();
        all.sort();
        for name in &all {
            let a = r.app_settings(app.folder(), name).unwrap_or_else(|| json!({}));
            let runs = |file: String| r.m.app(&file).is_some();
            let (runs, more) = if app == Node {
                let part = |k: &str| a.get(k).filter(|p| p.is_object()).map(app_port);
                let back = part("Backend").map(|p| format!(" be:{p}")).unwrap_or_default();
                let runs = runs(format!("nodesite-{name}-frontend.json")) || runs(format!("nodesite-{name}-backend.json"));
                (runs, format!("fe:{}{back}", part("Frontend").unwrap_or_default()))
            } else {
                (runs(format!("pysite-{name}.json")), format!(":{}  {}", app_port(&a), a.get("Cmd").and_then(Value::as_str).unwrap_or("python app.py")))
            };
            ok(format!("{name:<16} {:<8} {more}", if runs { "running" } else { "stopped" }));
        }
        if all.is_empty() {
            info(match app {
                Node => "none — bhserve nodesite add <name> --fe-dir … --fe-cmd … --fe-port …",
                Python => "none — bhserve pysite add <name> --dir … --port … [--cmd …] [--venv yes]",
            });
        }
    }

    // ── Node versions ───────────────────────────────────────────────────────

    pub fn node(&mut self, words: &[&str]) -> Done {
        let at = |i: usize| words.get(i).copied().unwrap_or_default();
        let (sub, version) = (at(0), at(1));
        let there = || Run::new(self.ctx).is_installed("fnm");
        let list = matches!(sub, "" | "list" | "ls");
        if list && words.contains(&"--json") {
            // The app asks for it all the time: nothing is installed for that.
            let said = if there() { win_get::node(self.ctx, &["list"]).unwrap_or_default() } else { String::new() };
            let all: Vec<Value> = node_versions(&said).into_iter().map(|(v, default)| json!({ "version": v, "default": default })).collect();
            print(format!("{}\n", Value::from(all)).as_bytes());
            return Ok(());
        }
        let word = match sub {
            _ if list => "list",
            "install" | "i" => "install",
            "use" | "default" => "default",
            "uninstall" | "rm" | "uni" => "uninstall",
            _ => return Err("usage: bhserve node {list|install|use|uninstall} [version]".into()),
        };
        if !list && !is_node_version(version) {
            return Err(format!("usage: bhserve node {sub} <version>"));
        }
        if !there() {
            title("Installing fnm (Node version manager)");
            win_get::install(self.ctx, "fnm", "", &mut || Ok(()))?;
            ok(format!("fnm: {}", Run::new(self.ctx).exe("fnm", "").unwrap_or_default().display()));
        }
        let words: &[&str] = if list { &["list"] } else { &[word, version] };
        let said = win_get::node(self.ctx, words)?;
        print_whole(&said);
        if word == "install" {
            ok(format!("node {version} installed — run with: fnm use {version} (FNM_DIR={})", self.ctx.home.join("node").display()));
        }
        Ok(())
    }

    // ── tunnels ─────────────────────────────────────────────────────────────

    pub fn tunnel(&mut self, words: &[&str]) -> Done {
        let at = |i: usize| words.get(i).copied().unwrap_or_default();
        let (sub, name) = (at(0), at(1));
        if matches!(sub, "start" | "stop" | "url") && name.is_empty() {
            return Err(format!("usage: bhserve tunnel {sub} <site>"));
        }
        if !name.is_empty() && !is_name(name) {
            return Err(format!("invalid site name '{name}'"));
        }
        let r = Run::new(self.ctx);
        match sub {
            "install" if r.is_installed("cloudflared") => ok("cloudflared already installed"),
            "install" => self.cloudflared("Installing cloudflared")?,
            "start" => {
                let site = r.site(name).ok_or_else(|| format!("no such site: {name}"))?;
                if !site.on {
                    return Err(format!("'{name}' is disabled — enable it first"));
                }
                if !r.nginx_running() {
                    return Err("nginx not running — start it first (bhserve start nginx)".into());
                }
                if !r.is_installed("cloudflared") {
                    self.cloudflared("Setting up public sharing (one-time cloudflared download)")?;
                }
                let domain = &site.v.domain;
                title(format!("Cloudflare tunnel → {domain}"));
                let (mut said, done) = one(self.ctx, &["tunnel", "start", name]);
                said.show();
                let url = done?;
                ok(if url.starts_with("https://") { format!("public URL: {url}") } else { url });
                let (kind, port) = if site.v.secure { ("https", r.set.https_port) } else { ("http", r.set.http_port) };
                info(format!("origin: {kind}://127.0.0.1:{port} (Host: {domain})"));
            }
            "stop" => {
                let (mut said, done) = one(self.ctx, &["tunnel", "stop", name]);
                said.show();
                ok(done?);
            }
            "url" => {
                let open = self.open_tunnels().into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
                print(format!("{}\n", open.map(|(_, url)| url).filter(|u| !u.is_empty()).unwrap_or_else(|| "(no tunnel)".into())).as_bytes());
            }
            "" | "list" | "status" => {
                title("Tunnels");
                let open = self.open_tunnels();
                open.iter().for_each(|(name, url)| ok(format!("{name:<16} {url}")));
                if open.is_empty() {
                    info("none running — bhserve tunnel start <site>");
                }
            }
            _ => return Err("usage: bhserve tunnel {install|start <site>|stop <site>|url <site>|list}".into()),
        }
        Ok(())
    }
    fn cloudflared(&self, why: &str) -> Done {
        title(why);
        win_get::install(self.ctx, "cloudflared", "", &mut || Ok(()))?;
        ok(format!("cloudflared installed: {}", Run::new(self.ctx).exe("cloudflared", "").unwrap_or_default().display()));
        Ok(())
    }
    /// What can be reached from the internet now, and where. Also when its site is gone.
    fn open_tunnels(&self) -> Vec<(String, String)> {
        let r = Run::new(self.ctx);
        let all = r.apps().into_iter().filter(|(kind, name)| *kind == "tunnel" && r.m.started_by(&format!("tunnel-{name}.pid")).is_some());
        all.map(|(_, n)| (read(r.m.run_file(&format!("tunnel-{n}.url"))).unwrap_or_default().trim().to_string(), n)).map(|(url, n)| (n, url)).collect()
    }
}

/// A virtualenv for the project, made by our Python. One that is there stays.
fn make_environment(python: Option<&Path>, dir: &Path) -> Done {
    let python = python.ok_or("python not installed — bhserve install python")?;
    let own = dir.join(".venv");
    if own.join("Scripts").is_dir() {
        return Ok(());
    }
    let mut c = quiet(python);
    c.args(["-m", "venv"]).arg(&own).current_dir(dir);
    let said = ask(c, "", LONG);
    if said.good { Ok(()) } else { Err(said.text().trim().into()) }
}

/// A command of the project, as it would be typed there. `first`: folders before the usual PATH.
fn in_folder(command: &str, dir: &str, first: &[PathBuf], more: &[(&str, String)]) -> Said {
    let mut c = quiet(&windows_folder().join("System32").join("cmd.exe"));
    let old = std::env::var("PATH").unwrap_or_default();
    let path: Vec<String> = first.iter().map(|p| p.to_string_lossy().into_owned()).chain([old]).collect();
    c.raw_arg(format!("/c \"{command}\"")).current_dir(dir).env("PATH", path.join(";"));
    c.envs(more.iter().map(|(k, v)| (*k, v.as_str())));
    ask(c, "", LONG)
}
/// The app shows the error, so a short reason goes into it; a long answer is printed as it is.
fn long_answer(said: Said, failed: String) -> Done {
    let text = said.text().trim().to_string();
    if said.good {
        print_whole(&text);
        return Ok(());
    }
    if !text.is_empty() && text.chars().count() < 300 {
        return Err(format!("{failed}: {text}"));
    }
    print_whole(&text);
    Err(failed)
}
fn print_whole(text: &str) {
    if !text.trim().is_empty() {
        print(format!("{}\n", text.trim_end()).as_bytes());
    }
}
