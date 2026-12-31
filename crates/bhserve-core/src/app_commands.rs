//! `nodesite …`, `pysite …` and `node …`: web apps of the user behind nginx, and the Node versions.

use crate::commands::{names_in, Work};
use crate::files;
use crate::processes::all_output;
use crate::programs::{Done, Failed};
use crate::sites::valid_paths;
use crate::unix::{app_settings, is_program};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One of the two kinds.
#[derive(Clone, Copy, PartialEq)]
pub enum App {
    Node,
    Python,
}
use App::{Node, Python};

impl App {
    pub fn folder(self) -> &'static str {
        if self == Node { "node-sites" } else { "py-sites" }
    }
    fn word(self) -> &'static str {
        if self == Node { "node" } else { "python" }
    }
    fn command(self) -> &'static str {
        if self == Node { "nodesite" } else { "pysite" }
    }
    fn other(self) -> App {
        if self == Node { Python } else { Node }
    }
}

/// `--flag value …`: the values in the order of `known`, or the one that counts when nothing is said.
fn values<'a, const N: usize>(words: &[&'a str], known: [(&str, &'a str); N]) -> Result<[&'a str; N], String> {
    let mut all = known.map(|(_, usual)| usual);
    let mut rest = words;
    while let Some((flag, more)) = rest.split_first() {
        let place = known.iter().position(|(name, _)| name == flag).and_then(|i| all.get_mut(i)).ok_or_else(|| format!("unknown flag: {flag}"))?;
        let (value, more) = more.split_first().ok_or_else(|| format!("{flag} needs a value"))?;
        *place = value;
        rest = more;
    }
    Ok(all)
}
fn valid_app(name: &str) -> Result<(), String> {
    let good = name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !name.is_empty() && !name.starts_with('-');
    if good { Ok(()) } else { Err("invalid name (lowercase letters, digits, hyphens)".into()) }
}
fn valid_port(port: &str) -> Result<(), String> {
    let good = !port.starts_with('0') && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok();
    if good { Ok(()) } else { Err(format!("a port must be a number from 1 to 65535: '{port}'")) }
}
fn one_line(all: &[&str]) -> Result<(), String> {
    if all.iter().any(|v| v.contains(char::is_control)) { Err("folders and commands must be on one line".into()) } else { Ok(()) }
}
/// A folder is written down as it is from everywhere, not only from here.
fn from_here(folder: &str) -> Result<String, String> {
    if folder.is_empty() || folder.starts_with('/') {
        return Ok(folder.into());
    }
    let here = std::env::current_dir().map_err(|e| format!("{folder}: {e}"))?;
    here.join(folder).to_str().map(str::to_string).ok_or_else(|| "a name has characters that are not valid text (UTF-8)".into())
}

struct NodeApp<'a> {
    folder: String,
    command: &'a str,
    port: &'a str,
    be_folder: String,
    be_command: &'a str,
    be_port: &'a str,
    node: &'a str,
    paths: &'a str,
}
impl<'a> NodeApp<'a> {
    fn read(name: &str, words: &[&'a str]) -> Result<NodeApp<'a>, String> {
        let [folder, command, port, be_folder, be_command, be_port, node, paths] = values(words, [
            ("--fe-dir", ""), ("--fe-cmd", "npm run dev"), ("--fe-port", ""), ("--be-dir", ""), ("--be-cmd", ""), ("--be-port", ""), ("--node", ""),
            ("--api-paths", "api|storage|sanctum|admin|livewire|vendor|build|up"),
        ])?;
        valid_app(name)?;
        let refused = if folder.is_empty() || port.is_empty() {
            "frontend needs --fe-dir and --fe-port"
        } else if !be_folder.is_empty() && be_port.is_empty() {
            "backend dir given but no --be-port"
        } else if !be_folder.is_empty() && be_command.is_empty() {
            "the backend needs a run command (--be-cmd)"
        } else if port == be_port {
            "frontend and backend need different ports"
        } else {
            ""
        };
        if !refused.is_empty() {
            return Err(refused.into());
        }
        one_line(words)?;
        valid_port(port)?;
        if !be_port.is_empty() {
            valid_port(be_port)?;
        }
        if !valid_paths(paths) {
            return Err("API paths: words separated by | (e.g. api|storage)".into());
        }
        Ok(NodeApp { folder: from_here(folder)?, command, port, be_folder: from_here(be_folder)?, be_command, be_port, node, paths })
    }
}

struct PythonApp<'a> {
    folder: String,
    command: &'a str,
    port: &'a str,
    own: bool,
    version: String,
}
impl<'a> PythonApp<'a> {
    fn read(name: &str, words: &[&'a str]) -> Result<PythonApp<'a>, String> {
        let [folder, command, port, venv, version] = values(words, [("--dir", ""), ("--cmd", "python app.py"), ("--port", ""), ("--venv", "yes"), ("--python", "3.13")])?;
        valid_app(name)?;
        if folder.is_empty() || port.is_empty() {
            return Err("a python site needs --dir and --port".into());
        }
        if !matches!(venv, "yes" | "no") {
            return Err("--venv must be yes or no".into());
        }
        one_line(words)?;
        valid_port(port)?;
        // 3.13, python@3.13 and 13 are the same.
        let version = version.strip_prefix("python@").unwrap_or(version);
        let version = version.strip_prefix("3.").unwrap_or(version);
        // It becomes part of a program's name.
        if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
            return Err("--python must be a version, such as 3.13".into());
        }
        Ok(PythonApp { folder: from_here(folder)?, command, port, own: venv == "yes", version: format!("3.{version}") })
    }
}

impl Work<'_> {
    pub fn node_site(&mut self, words: &[&str]) -> Done {
        match words {
            ["add", name, rest @ ..] => match NodeApp::read(name, rest) {
                Ok(app) => self.node_added(name, &app),
                Err(why) => self.run.refuse(why),
            },
            ["add"] => self.run.refuse("usage: bhserve nodesite add <name> --fe-dir <path> --fe-port <n> [--fe-cmd <cmd>] [--be-dir <path> --be-port <n> --be-cmd <cmd>] [--api-paths <re>]"),
            ["npm", name, rest @ ..] => self.npm(name, rest.first().copied().unwrap_or("fe")),
            _ => self.app(Node, words),
        }
    }
    pub fn python_site(&mut self, words: &[&str]) -> Done {
        match words {
            ["add", name, rest @ ..] => match PythonApp::read(name, rest) {
                Ok(app) => self.python_added(name, &app),
                Err(why) => self.run.refuse(why),
            },
            ["add"] => self.run.refuse("usage: bhserve pysite add <name> --dir <path> --port <n> [--cmd \"<run command>\"] [--venv yes|no] [--python 3.13]"),
            ["pip", name] => self.pip(name),
            _ => self.app(Python, words),
        }
    }

    // ── both kinds ──────────────────────────────────────────────────────────

    fn app(&mut self, kind: App, words: &[&str]) -> Done {
        match words {
            [] | ["list"] => self.app_list(kind),
            ["rm" | "remove", name] => {
                self.may_be_removed(kind, name)?;
                self.app_removed(kind, name)
            }
            ["start", name] => self.app_start(kind, name),
            ["stop", name] => self.app_stop(kind, name),
            ["restart", name] => {
                let _ = self.quiet(|w| w.app_stop(kind, name));
                self.app_start(kind, name)
            }
            ["status", name] => {
                let get = app_settings(self.run.app_file(kind.folder(), kind.word(), name)?);
                let state = |part: &str| if self.app_runs(kind, name, part) { "running" } else { "stopped" };
                let line = match kind {
                    Node if get("be_dir").is_empty() => format!("{name}  fe: {}   ({})", state("fe"), get("domain")),
                    Node => format!("{name}  fe: {}  be: {}   ({})", state("fe"), state("be"), get("domain")),
                    Python => format!("{name}  app: {}   ({})", state(""), get("domain")),
                };
                self.run.report.ok(line);
                Ok(())
            }
            [verb @ ("rm" | "remove" | "start" | "stop" | "restart" | "status" | "npm" | "pip"), ..] => self.run.refuse(format!("usage: bhserve {} {verb} <name>", kind.command())),
            _ => self.wrong_words(kind.command()),
        }
    }
    fn app_runs(&self, kind: App, name: &str, part: &str) -> bool {
        let file = if kind == Node { format!("node-{name}-{part}") } else { format!("py-{name}") };
        self.state.processes.app(&self.run.pid_file(&file))
    }
    fn app_list(&mut self, kind: App) -> Done {
        let folder = self.ctx.home.join(kind.folder());
        let all = names_in(&folder, "", ".json");
        if all.is_empty() {
            self.run.report.info(if kind == Node { "no node sites — bhserve nodesite add <name> --fe-dir <path> --fe-port <n>" } else { "no python sites — bhserve pysite add <name> --dir <path> --port <n>" });
        }
        for file in all {
            let get = app_settings(files::text(folder.join(format!("{file}.json"))).unwrap_or_default());
            let (name, domain) = (get("name"), get("domain"));
            let state = |part: &str| if self.app_runs(kind, &name, part) { "running" } else { "stopped" };
            let line = match kind {
                Node if get("be_dir").is_empty() => format!("{name:<16} https://{domain}  fe:{}", state("fe")),
                Node => format!("{name:<16} https://{domain}  fe:{} be:{}", state("fe"), state("be")),
                Python => format!("{name:<16} https://{domain}  app:{}", state("")),
            };
            self.run.report.ok(line);
        }
        Ok(())
    }
    fn app_start(&mut self, kind: App, name: &str) -> Done {
        self.run.app_file(kind.folder(), kind.word(), name)?;
        self.run.report.title(&format!("Starting {} site {name}", kind.word()));
        self.show();
        self.step(|w| if kind == Node { w.run.node_start(name) } else { w.run.python_start(name) })
    }
    fn app_stop(&mut self, kind: App, name: &str) -> Done {
        self.step(|w| if kind == Node { w.run.node_stop(name) } else { w.run.python_stop(name) })
    }

    /// Removing "the Node site x" is not for a site of another kind: its settings and records would go too.
    fn may_be_removed(&mut self, kind: App, name: &str) -> Done {
        if let Err(why) = valid_app(name) {
            return self.run.refuse(why);
        }
        let Some(site) = self.site_says(name) else { return Ok(()) };
        // Up to 2.0.2 a change of the port wrote "proxy" for both kinds: then the settings tell.
        let there = |k: App| self.ctx.home.join(k.folder()).join(format!("{name}.json")).is_file();
        let mine = site.server == kind.word() || (site.server == "proxy" && (there(kind) || !there(kind.other())));
        if mine { Ok(()) } else { self.run.refuse(format!("'{name}' is not a {} site — remove it with: bhserve site rm {name}", kind.word())) }
    }
    /// Its site and settings, whatever kind of site has this name.
    pub fn app_removed(&mut self, kind: App, name: &str) -> Done {
        // Up to 2.7 one of each kind could have the same name. The settings of both go.
        let two = self.ctx.home.join(kind.other().folder()).join(format!("{name}.json")).is_file();
        self.files(&["site", "forget", name])?;
        // Not before: a refused removal leaves it running.
        let _ = self.quiet(|w| w.app_stop(kind, name));
        if two {
            let _ = self.quiet(|w| w.app_stop(kind.other(), name));
        }
        let closed = self.step(|w| w.run.tunnel_gone(name));
        self.web_if_running();
        self.run.report.ok(format!("removed {} site {name} (project files on disk kept)", kind.word()));
        closed
    }
    /// A site came or went. One that is started later tells nginx again.
    fn web_if_running(&mut self) {
        if self.state.is_running_now("nginx") && self.quiet(Work::web_now).is_err() {
            self.run.report.warn("nginx does not have this change yet — try again: bhserve reload");
        }
    }
    fn app_written(&mut self, kind: App, name: &str, values: &[&str]) -> Done {
        let domain = self.domain(name);
        if self.state.is_installed("mkcert") {
            let _ = self.quiet(|w| w.files(&["cert", "file", &domain]));
        }
        self.files(&[&["site", "add-app", kind.word(), name], values].concat())?;
        // Adding an existing site is an edit: what runs still has the old command, folder and port.
        let _ = self.quiet(|w| w.app_stop(kind, name));
        self.web_if_running();
        Ok(())
    }

    // ── Node ────────────────────────────────────────────────────────────────

    fn node_added(&mut self, name: &str, app: &NodeApp) -> Done {
        self.app_written(Node, name, &[&app.folder, app.command, app.port, &app.be_folder, app.be_command, app.be_port, app.node, app.paths])?;
        let domain = self.domain(name);
        let r = &mut self.run.report;
        r.title(&format!("Node site '{name}' added"));
        r.info(format!("url    : https://{domain}"));
        r.info(format!("fe     : :{}  ({})", app.port, app.folder));
        if !app.be_folder.is_empty() {
            r.info(format!("be     : :{}  ({})", app.be_port, app.be_folder));
        }
        r.info(format!("start  : bhserve nodesite start {name}"));
        Ok(())
    }
    fn npm(&mut self, name: &str, part: &str) -> Done {
        let get = app_settings(self.run.app_file("node-sites", "node", name)?);
        let part = match part {
            "fe" | "frontend" => "fe",
            "be" | "backend" => "be",
            _ => return self.run.refuse(format!("unknown part: {part} (fe or be)")),
        };
        let folder = get(&format!("{part}_dir"));
        if folder.is_empty() || !Path::new(&folder).is_dir() {
            return self.run.refuse(format!("{part} dir not found: {folder}"));
        }
        self.run.report.title(&format!("npm install — {name}/{part}  ({folder})"));
        let path = self.run.node_path();
        let mut c = Command::new("/usr/bin/env");
        c.args(["npm", "install"]).current_dir(&folder).env("PATH", path);
        if !self.runs(c) {
            return self.run.refuse("npm install failed");
        }
        self.run.report.ok(format!("npm install complete for {name}/{part}"));
        Ok(())
    }
    /// Its own words are on the screen while it works.
    fn runs(&mut self, mut c: Command) -> bool {
        self.show();
        c.stdin(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    /// `node …`: the versions of Node.
    pub fn node(&mut self, words: &[&str]) -> Done {
        match words {
            [] | ["list"] => self.get(&["node", "list"]),
            ["list", "--json"] => self.get(&["node", "list", "--json"]),
            ["remote"] => self.get(&["node", "remote"]),
            ["install" | "i", version] => self.get(&["node", "install", version]),
            ["use" | "default", version] => self.get(&["node", "use", version]),
            ["uninstall" | "rm" | "uni", version] => self.get(&["node", "uninstall", version]),
            [verb @ ("install" | "use" | "uninstall")] => self.run.refuse(format!("usage: bhserve node {verb} <version>")),
            _ => self.wrong_words("node"),
        }
    }

    // ── Python ──────────────────────────────────────────────────────────────

    fn python_added(&mut self, name: &str, app: &PythonApp) -> Done {
        if let Err(e) = std::fs::create_dir_all(&app.folder) {
            return self.run.refuse(format!("could not make the folder {}: {e}", app.folder));
        }
        if app.own {
            let _ = self.own_python(&app.folder, &app.version);
        }
        self.app_written(Python, name, &[&app.folder, app.command, app.port, if app.own { "yes" } else { "no" }, &app.version])?;
        let domain = self.domain(name);
        let r = &mut self.run.report;
        r.title(&format!("Python site '{name}' added"));
        r.info(format!("url    : https://{domain}"));
        r.info(format!("app    : :{}  ({})", app.port, app.folder));
        r.info(format!("run    : {}", app.command));
        if app.own {
            r.info(format!("deps   : bhserve pysite pip {name}   (installs requirements.txt into .venv)"));
        }
        r.info(format!("start  : bhserve pysite start {name}"));
        Ok(())
    }
    /// The one BHServe installed, or else any other.
    fn python(&self, version: &str) -> PathBuf {
        let prefix = &self.run.computer.prefix;
        let usual = [format!("{prefix}/opt/python@{version}/bin/python{version}"), format!("{prefix}/bin/python{version}"), format!("{prefix}/usr/bin/python{version}"), format!("{prefix}/bin/python3")];
        let path = std::env::var_os("PATH").unwrap_or_default();
        let others = std::env::split_paths(&path).filter(|f| f.is_absolute()).map(|f| f.join("python3"));
        usual.iter().map(PathBuf::from).chain(others).find(|p| is_program(p)).unwrap_or_else(|| "/usr/bin/python3".into())
    }
    /// The project's own environment. One that is there stays; a half-made one is completed, and nothing in it is deleted.
    fn own_python(&mut self, folder: &str, version: &str) -> Done {
        let there = Path::new(folder).join(".venv/bin/python");
        if works(&there, &["-c", ""]) {
            return Ok(());
        }
        let python = self.python(version);
        let mut c = Command::new(&python);
        c.arg("--version").stderr(Stdio::null());
        let said = all_output(c).0.trim().to_string();
        if !said.strip_prefix("Python ").is_some_and(|v| v == version || v.starts_with(&format!("{version}."))) {
            self.run.report.warn(format!("Python {version} is not installed, using {said}"));
        }
        self.run.report.title(&format!("Creating virtualenv (.venv) with {said}"));
        let mut c = Command::new(&python);
        c.args(["-m", "venv", ".venv"]).current_dir(folder);
        if !self.runs(c) {
            self.run.report.warn("venv creation failed — the app will run with the system python");
            return Err(Failed);
        }
        self.run.report.ok(format!("virtualenv ready: {folder}/.venv"));
        Ok(())
    }
    /// What the project's requirements.txt names.
    fn pip(&mut self, name: &str) -> Done {
        let get = app_settings(self.run.app_file("py-sites", "python", name)?);
        let folder = get("dir");
        if !Path::new(&folder).is_dir() {
            return self.run.refuse(format!("dir not found: {folder}"));
        }
        if get("venv") != "yes" {
            return self.run.refuse("this site has no virtualenv (--venv no); install deps yourself");
        }
        let version = Some(get("pyver")).filter(|v| !v.is_empty()).unwrap_or_else(|| "3.13".into());
        if self.own_python(&folder, &version).is_err() {
            return self.run.refuse(format!("no virtualenv in {folder}"));
        }
        let bin = Path::new(&folder).join(".venv/bin");
        let find = || ["pip", "pip3"].iter().map(|p| bin.join(p)).find(|p| is_program(p));
        let pip = find().or_else(|| {
            works(&bin.join("python"), &["-m", "ensurepip"]);
            find()
        });
        let Some(pip) = pip else { return self.run.refuse("this virtualenv has no pip and it could not be added — install Python under Services, then try again") };
        self.run.report.title(&format!("pip install — {name}  ({folder})"));
        self.show();
        if !Path::new(&folder).join("requirements.txt").is_file() {
            self.run.report.warn(format!("no requirements.txt in {folder} — nothing to install"));
            return Ok(());
        }
        works(&pip, &["install", "--upgrade", "pip"]);
        let mut c = Command::new(&pip);
        c.args(["install", "-r", "requirements.txt"]).current_dir(&folder);
        if !self.runs(c) {
            return self.run.refuse("pip install failed");
        }
        self.run.report.ok(format!("dependencies installed for {name}"));
        Ok(())
    }
}

/// Without a word.
fn works(program: &Path, args: &[&str]) -> bool {
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_a_node_app() {
        let app = NodeApp::read("shop", &["--fe-dir", "/a b", "--fe-port", "3000"]).ok();
        assert!(app.is_some_and(|a| (a.folder.as_str(), a.command, a.be_port) == ("/a b", "npm run dev", "")));
        for (name, bad) in [
            ("shop", &["--fe-dir", "/a"][..]), ("Shop", &["--fe-dir", "/a", "--fe-port", "3000"]), ("a.b", &["--fe-dir", "/a", "--fe-port", "3000"]),
            ("shop", &["--fe-dir", "/a", "--fe-port", "0"]), ("shop", &["--fe-dir", "/a", "--fe-port", "70000"]), ("shop", &["--fe-dir", "/a", "--fe-port", "+80"]),
            ("shop", &["--fe-dir", "/a", "--fe-port", "3000", "--be-dir", "/b", "--be-port", "3000", "--be-cmd", "x"]), ("shop", &["--fe-dir", "/a", "--fe-port", "3000", "--be-dir", "/b", "--be-port", "3001"]),
            ("shop", &["--fe-dir", "/a", "--fe-port", "3000", "--fe-cmd", "a\nb"]), ("shop", &["--fe-dir", "/a", "--fe-port", "3000", "--api-paths", "a;b"]), ("shop", &["--fe-dir"]),
        ] {
            assert!(NodeApp::read(name, bad).is_err(), "{name} {bad:?}");
        }
    }

    #[test]
    fn words_of_a_python_app() {
        for given in ["13", "3.13", "python@3.13"] {
            assert!(PythonApp::read("x", &["--dir", "/a", "--port", "80", "--python", given]).is_ok_and(|a| a.version == "3.13" && a.own), "{given}");
        }
        for bad in [&["--dir", "/a"][..], &["--dir", "/a", "--port", "80", "--venv", "maybe"], &["--dir", "/a", "--port", "80", "--python", "../3"], &["--dir", "/a", "--port", "80", "--python", ""]] {
            assert!(PythonApp::read("x", bad).is_err(), "{bad:?}");
        }
        assert!(from_here("a").is_ok_and(|f| f.starts_with('/') && f.ends_with("/a")));
    }
}
