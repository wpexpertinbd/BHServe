//! Linux: the package was updated while the app runs (apt, dpkg, `bhserve self-update`, the app's own
//! updater). The old program then lives on in the tray and every "open BHServe" only shows the old
//! window, so it starts the new one in its place. macOS and Windows installers do this themselves.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static BUSY: AtomicUsize = AtomicUsize::new(0);
static RESTARTING: AtomicBool = AtomicBool::new(false);

/// Held while the app installs or changes something: a restart would cut that off.
pub struct Busy(());
impl Busy {
    pub fn new() -> Self {
        BUSY.fetch_add(1, Ordering::SeqCst);
        Busy(())
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The path to start again when the running program's file was replaced: Linux marks the old one
/// " (deleted)", and a new file is in its place (none = BHServe was uninstalled, or is being updated right now).
fn replaced_path(exe: &str, exists: impl Fn(&str) -> bool) -> Option<&str> {
    exe.strip_suffix(" (deleted)").filter(|p| exists(p))
}

/// True when a restart is under way. `hidden` = come back in the tray only.
pub fn restart_if_replaced(app: &tauri::AppHandle, hidden: bool) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    if RESTARTING.load(Ordering::SeqCst) {
        return true;
    }
    let Ok(exe) = std::fs::read_link("/proc/self/exe") else { return false };
    let exe = exe.to_string_lossy().into_owned();
    let Some(path) = replaced_path(&exe, |p| std::path::Path::new(p).is_file()) else { return false };
    if BUSY.load(Ordering::SeqCst) > 0 || RESTARTING.swap(true, Ordering::SeqCst) {
        return RESTARTING.load(Ordering::SeqCst);
    }
    // Only one BHServe runs at a time, so the new one waits until this one is gone.
    let started = std::process::Command::new("/bin/sh")
        .args(["-c", "n=0; while kill -0 \"$1\" 2>/dev/null && [ $n -lt 100 ]; do n=$((n+1)); sleep 0.1; done; if [ -n \"$3\" ]; then exec \"$2\" \"$3\"; else exec \"$2\"; fi", "sh"])
        .arg(std::process::id().to_string())
        .arg(path)
        .arg(if hidden { "--background" } else { "" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok();
    if started {
        app.exit(0);
    } else {
        RESTARTING.store(false, Ordering::SeqCst);
    }
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_replaced_program_restarts() {
        let app = "/usr/lib/bhserve/BHServe";
        assert_eq!(replaced_path("/usr/lib/bhserve/BHServe (deleted)", |p| p == app), Some(app));
        assert_eq!(replaced_path(app, |_| true), None);
        assert_eq!(replaced_path("/usr/lib/bhserve/BHServe (deleted)", |_| false), None);
    }

    #[test]
    fn busy_counts() {
        let a = Busy::new();
        let b = Busy::new();
        drop(a);
        assert_eq!(BUSY.load(Ordering::SeqCst), 1);
        drop(b);
        assert_eq!(BUSY.load(Ordering::SeqCst), 0);
    }
}
