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
    Command::new(if cfg!(windows) { "where" } else { "which" })
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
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
            if on_path(bin) {
                Command::new(bin).arg(&dir).spawn().map_err(|e| e.to_string())?;
                return Ok(Some(label.into()));
            }
        }
    }
    Ok(None)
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
    let tmp = file.with_file_name(".env.bhserve-tmp");
    std::fs::write(&tmp, content.as_bytes()).map_err(|err| format!("{}: {err}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).map(|m| m.permissions().mode()).unwrap_or(0o600);
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode));
    }
    std::fs::rename(&tmp, &file).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {err}", file.display())
    })
}
