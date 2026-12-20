//! Native helpers the SwiftUI app did through AppKit: folder picker, open in editor / terminal,
//! and a Node app's .env editor. Every path here is either chosen by the user in a native dialog,
//! an existing directory, or derived from the engine's own site list — never a free file path.

use crate::engine::Engine;
use std::path::{Path, PathBuf};
use std::process::Command;

fn existing_dir(path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    if !p.is_absolute() || !p.is_dir() {
        return Err(format!("Not a folder: {path}"));
    }
    Ok(p)
}

fn app_installed(name: &str) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    Path::new(&format!("/Applications/{name}.app")).exists() || home.join(format!("Applications/{name}.app")).exists()
}

fn on_path(bin: &str) -> bool {
    which(bin).is_some()
}

/// First match of `bin` on PATH (`where` on Windows, without a console window).
fn which(bin: &str) -> Option<PathBuf> {
    let mut c = Command::new(if cfg!(windows) { "where" } else { "which" });
    c.arg(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let o = c.output().ok().filter(|o| o.status.success())?;
    let first = String::from_utf8_lossy(&o.stdout).lines().next()?.trim().to_string();
    (!first.is_empty()).then(|| PathBuf::from(first))
}

/// The program to start for an editor command. On Windows VS Code / Cursor put a `bin\code.cmd`
/// launcher on PATH; a batch file cannot be started directly (and should not be run through
/// cmd.exe with a folder name in its arguments), so use the editor's real exe beside `bin\`.
fn editor_program(bin: &str) -> Option<PathBuf> {
    let p = which(bin)?;
    if !cfg!(windows) {
        return Some(p);
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "exe" {
        return Some(p);
    }
    let exe = match bin {
        "code" => "Code.exe",
        "cursor" => "Cursor.exe",
        _ => return None,
    };
    let real = p.parent()?.parent()?.join(exe);
    real.is_file().then_some(real)
}

/// Open a folder in the first installed code editor (VS Code, Cursor, Sublime Text, PhpStorm).
/// Returns the editor's label, or None when none was found and the folder was opened instead.
pub fn open_in_editor(path: &str) -> Result<Option<String>, String> {
    let dir = existing_dir(path)?;
    if cfg!(target_os = "macos") {
        for (app, label) in [
            ("Visual Studio Code", "VS Code"),
            ("Cursor", "Cursor"),
            ("Sublime Text", "Sublime Text"),
            ("PhpStorm", "PhpStorm"),
        ] {
            if app_installed(app) {
                Command::new("/usr/bin/open").args(["-a", app]).arg(&dir).spawn().map_err(|e| e.to_string())?;
                return Ok(Some(label.into()));
            }
        }
    } else {
        for (bin, label) in [("code", "VS Code"), ("cursor", "Cursor"), ("subl", "Sublime Text"), ("phpstorm", "PhpStorm")] {
            if let Some(prog) = editor_program(bin) {
                Command::new(prog).arg(&dir).spawn().map_err(|e| e.to_string())?;
                return Ok(Some(label.into()));
            }
        }
    }
    Ok(None)
}

/// Open an existing folder in the file manager (Finder / Explorer / the desktop's default).
pub fn open_folder(path: &str) -> Result<(), String> {
    let dir = existing_dir(path)?;
    let prog = if cfg!(target_os = "macos") { "/usr/bin/open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    Command::new(prog).arg(&dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Open a terminal at the folder (macOS: iTerm if installed, else Terminal).
pub fn open_terminal(path: &str) -> Result<(), String> {
    let dir = existing_dir(path)?;
    let spawned = if cfg!(target_os = "macos") {
        let term = if app_installed("iTerm") { "iTerm" } else { "Terminal" };
        Command::new("/usr/bin/open").args(["-a", term]).arg(&dir).spawn()
    } else if cfg!(windows) {
        if on_path("wt") {
            Command::new("wt").arg("-d").arg(&dir).spawn()
        } else {
            Command::new("cmd").args(["/c", "start", "cmd"]).current_dir(&dir).spawn()
        }
    } else if on_path("gnome-terminal") {
        Command::new("gnome-terminal").arg(format!("--working-directory={}", dir.display())).spawn()
    } else if on_path("konsole") {
        Command::new("konsole").arg("--workdir").arg(&dir).spawn()
    } else {
        Command::new("x-terminal-emulator").current_dir(&dir).spawn()
    };
    spawned.map(|_| ()).map_err(|e| format!("Couldn't open a terminal: {e}"))
}

/// The .env of a Node app's frontend ("fe") or backend ("be"). The folder comes from the engine's
/// `api` site list, so the page can only name a site + part, never a path.
pub fn env_path(e: &Engine, site: &str, part: &str) -> Result<PathBuf, String> {
    let key = match part {
        "fe" => "feDir",
        "be" => "beDir",
        _ => return Err("part must be fe or be".into()),
    };
    let r = e.run(&["api".into()], &[], false)?;
    let s = r.stdout.find('{').map(|i| &r.stdout[i..]).unwrap_or("");
    let snap: serde_json::Value = serde_json::from_str(s).map_err(|e| format!("bad engine JSON: {e}"))?;
    let dir = snap["sites"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(site)))
        .and_then(|x| x[key].as_str())
        .filter(|d| !d.is_empty())
        .ok_or_else(|| format!("{site} has no {} folder", if part == "fe" { "frontend" } else { "backend" }))?;
    let dir = existing_dir(dir)?;
    let file = dir.join(".env");
    if let Ok(m) = std::fs::symlink_metadata(&file) {
        if !m.file_type().is_file() {
            return Err(format!("{} is not a regular file", file.display()));
        }
    }
    Ok(file)
}

pub fn env_read(e: &Engine, site: &str, part: &str) -> Result<serde_json::Value, String> {
    let file = env_path(e, site, part)?;
    let content = match std::fs::read_to_string(&file) {
        Ok(c) => c,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("{}: {err}", file.display())),
    };
    Ok(serde_json::json!({ "path": file.to_string_lossy(), "content": content }))
}

pub fn env_write(e: &Engine, site: &str, part: &str, content: &str) -> Result<(), String> {
    if content.len() > 1024 * 1024 {
        return Err(".env is too large".into());
    }
    let file = env_path(e, site, part)?;
    atomic_write(&file, content.as_bytes(), 0o600)
}

/// Replace `file` atomically: a new temp file with an unpredictable name in the same folder,
/// created with `create_new` (never opens an existing path or follows a planted symlink) and with a
/// private mode from the first byte (the target's own mode when it exists, else `new_mode`), then
/// renamed over the target.
pub fn atomic_write(file: &Path, content: &[u8], new_mode: u32) -> Result<(), String> {
    use std::io::Write;
    let name = file.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = file.with_file_name(format!(".{name}.bhserve-{}-{nanos}", std::process::id()));
    #[allow(unused_mut)]
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    // Owner-only while being written; the final mode (the target's own, else `new_mode`) is set
    // exactly afterwards with chmod, which the umask cannot narrow.
    #[cfg(unix)]
    let final_mode = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(0o600);
        std::fs::metadata(file).map(|m| m.permissions().mode() & 0o777).unwrap_or(new_mode)
    };
    #[cfg(not(unix))]
    let _ = new_mode;
    let mut f = opts.open(&tmp).map_err(|err| format!("{}: {err}", tmp.display()))?;
    let res = f.write_all(content).and_then(|_| f.sync_all());
    #[cfg(unix)]
    let res = res.and_then(|_| {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(final_mode))
    });
    drop(f);
    if let Err(err) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {err}", tmp.display()));
    }
    std::fs::rename(&tmp, file).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {err}", file.display())
    })
}

// ── first-run setup (macOS): Homebrew + "another local server's tools come first in PATH" ──

/// Open Terminal and run the official Homebrew installer (interactive: it handles sudo and the
/// Command Line Tools in plain view). Clean PATH for this one command: Homebrew's installer takes the
/// FIRST git/curl in PATH, and XAMPP/MAMP's old copies broke it. The command is a fixed string.
pub fn open_homebrew_installer() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Homebrew setup is only needed on macOS.".into());
    }
    let cmd = r#"PATH=/usr/bin:/bin:/usr/sbin:/sbin /bin/bash -c "$(/usr/bin/curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)""#;
    let osa = format!("tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell", crate::engine::as_escape(cmd));
    Command::new("/usr/bin/osascript").args(["-e", &osa]).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(serde::Serialize, Debug, PartialEq, Eq)]
pub struct Shadow {
    pub tool: String,
    pub dir: String,
}

/// Bundled-stack servers whose own old git/curl break other tools. Deliberately NOT an allow-list
/// of trusted folders: MacPorts, Nix, asdf, mise… are legitimate and must never be told to leave PATH.
fn is_local_server(path: &str) -> bool {
    let p = format!("{}/", path.to_lowercase());
    ["/xampp/", "/mamp/", "/ampps/", "/lampp/", "/bitnami"].iter().any(|m| p.contains(m))
}

pub fn is_exec(p: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        Path::new(p).is_file()
    }
}

/// For git and curl: the FIRST folder in `path` holding an executable copy, reported when that copy
/// (or what its symlink points to) belongs to another local server stack. Port of ShellPathCheck.swift.
pub fn path_shadows(path: &str, is_exec: impl Fn(&str) -> bool) -> Vec<Shadow> {
    let dirs: Vec<&str> = path.split(':').filter(|d| !d.is_empty()).collect();
    let mut out = Vec::new();
    for tool in ["git", "curl"] {
        let Some(first) = dirs.iter().find(|d| is_exec(&format!("{d}/{tool}"))) else { continue };
        let clean = if first.len() > 1 { first.trim_end_matches('/') } else { first };
        let target = std::fs::canonicalize(format!("{clean}/{tool}")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if is_local_server(clean) || is_local_server(&target) {
            out.push(Shadow { tool: tool.into(), dir: clean.into() });
        }
    }
    out
}

/// The PATH the user's Terminal really has (a GUI app gets launchd's minimal one): ask the user's
/// shell as an INTERACTIVE login shell. Bounded: output is read as it arrives and we stop at the end
/// marker or after 5 s — never wait for EOF, since a background job started by the shell config can
/// hold the pipe open for ever. None on any trouble = simply no warning.
pub fn login_shell_path() -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    if !cfg!(target_os = "macos") {
        return None;
    }
    let sh = std::env::var("SHELL").ok().filter(|s| s.starts_with('/')).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(sh)
        .args(["-l", "-i", "-c", "printf '__BHPATH__%s__END__' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    // The reader may block past our deadline (pipe held open); it ends when the pipe closes.
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut data: Vec<u8> = Vec::new();
    let mut result = None;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(chunk) => {
                data.extend_from_slice(&chunk);
                if data.len() > 1_048_576 {
                    break;
                }
                let text = String::from_utf8_lossy(&data);
                if let Some(a) = text.find("__BHPATH__") {
                    if let Some(b) = text[a + 10..].find("__END__") {
                        result = Some(text[a + 10..a + 10 + b].to_string());
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    result
}

#[cfg(test)]
mod setup_tests {
    use super::*;

    #[test]
    fn xampp_git_ahead_of_usr_bin_is_reported() {
        let path = "/Applications/XAMPP/xamppfiles/bin:/usr/bin:/bin";
        let execs = ["/Applications/XAMPP/xamppfiles/bin/git", "/usr/bin/git", "/usr/bin/curl"];
        let s = path_shadows(path, |p| execs.contains(&p));
        assert_eq!(s, vec![Shadow { tool: "git".into(), dir: "/Applications/XAMPP/xamppfiles/bin".into() }]);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_the_mode_and_starts_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("bh-aw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir(&d).unwrap();
        let f = d.join(".env");
        atomic_write(&f, b"A=1\n", 0o600).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
        atomic_write(&f, b"A=2\n", 0o600).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "A=2\n");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temp file left behind");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn macports_and_homebrew_are_never_reported() {
        let path = "/opt/local/bin:/opt/homebrew/bin:/usr/bin";
        let s = path_shadows(path, |p| p.starts_with("/opt/local/bin/") || p.starts_with("/usr/bin/"));
        assert!(s.is_empty());
    }
}
