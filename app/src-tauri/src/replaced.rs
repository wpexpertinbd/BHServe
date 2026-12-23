//! Linux: the package was updated while the app runs (apt, dpkg, `bhserve self-update`, the app's own
//! updater). The old program then lives on in the tray and every "open BHServe" only shows the old
//! window, so it starts the new one in its place. macOS and Windows installers do this themselves.
use std::sync::Mutex;

struct State {
    busy: usize,
    /// Set once: the program to become when the app has shut down, and whether to stay in the tray.
    next: Option<(String, bool)>,
}
static STATE: Mutex<State> = Mutex::new(State { busy: 0, next: None });
fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Held while the app installs or changes something: a restart would cut that off. None can start any
/// more once a restart is under way.
pub struct Busy(());
impl Busy {
    pub fn new() -> Result<Self, String> {
        let mut s = state();
        if s.next.is_some() {
            return Err("BHServe was updated and is restarting — try again in a moment".into());
        }
        s.busy += 1;
        Ok(Busy(()))
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        state().busy -= 1;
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
    let Ok(exe) = std::fs::read_link("/proc/self/exe") else { return false };
    let exe = exe.to_string_lossy().into_owned();
    let Some(path) = replaced_path(&exe, |p| std::path::Path::new(p).is_file()) else { return false };
    {
        let mut s = state();
        if s.next.is_some() {
            return true;
        }
        if s.busy > 0 {
            return false;
        }
        s.next = Some((path.to_string(), hidden));
    }
    app.exit(0);
    true
}

/// Called when the app has shut down: become the new program, in this same process. (A helper that waits for us to
/// end could be stopped together with us, when systemd started BHServe at login.)
pub fn on_exit() {
    #[cfg(target_os = "linux")]
    if let Some((path, hidden)) = state().next.take() {
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new(path);
        if hidden {
            c.arg("--background");
        }
        eprintln!("BHServe was updated but could not start again: {}", c.exec());
    }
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
        let a = Busy::new().unwrap();
        let b = Busy::new().unwrap();
        drop(a);
        assert_eq!(state().busy, 1);
        drop(b);
        assert_eq!(state().busy, 0);
        state().next = Some(("/x".into(), false));
        assert!(Busy::new().is_err());
        state().next = None;
    }
}
