//! Windows-only duties the WinUI app carried, now done by the Tauri app on Windows:
//! - stop every BHServe process when Windows ends the session (shutdown / restart / sign-out),
//!   otherwise php-cgi.exe workers hold up shutdown with "this app is preventing shutdown";
//! - after a launch that starts services, one ionCube verify-and-heal pass;
//! - the idempotent "localhost → 127.0.0.1" DB-host repair for imported sites.
//! All of it runs the engine's own hidden verbs (`__shutdown-stop`, `__heal-php`, `__dbhost-fix`).

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static ENGINE_EXE: OnceLock<PathBuf> = OnceLock::new();

fn spawn_hidden(verb: &str) -> Option<std::process::Child> {
    let exe = ENGINE_EXE.get()?;
    Command::new(exe).arg(verb).env("BHSERVE_GUI", "1").creation_flags(CREATE_NO_WINDOW).spawn().ok()
}

/// Wait for a child at most `limit`; `kill` it after that if asked.
fn wait_for(child: &mut std::process::Child, limit: Duration, kill: bool) {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if kill {
        let _ = child.kill();
    }
}

/// Run one hidden engine verb, no console window; waits at most `limit`.
fn run_hidden(verb: &str, limit: Duration) {
    if let Some(mut c) = spawn_hidden(verb) {
        wait_for(&mut c, limit, true);
    }
}

/// The shutdown stop, started once when Windows first asks (WM_QUERYENDSESSION).
static SHUTDOWN_STOP: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);

/// `start_services_on_launch` from %LOCALAPPDATA%\BHServe\config\bhserve.json.
fn starts_services_on_launch() -> bool {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return false };
    let p = PathBuf::from(base).join("BHServe").join("config").join("bhserve.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("start_services_on_launch").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

pub fn init(engine: PathBuf, tray_launch: bool) {
    let _ = ENGINE_EXE.set(engine);
    std::thread::spawn(session_end_watcher);
    std::thread::spawn(move || {
        run_hidden("__dbhost-fix", Duration::from_secs(60));
        if starts_services_on_launch() {
            // The page starts the services; give them (and a login's boot storm) time to settle.
            std::thread::sleep(Duration::from_secs(if tray_launch { 90 } else { 20 }));
            run_hidden("__heal-php", Duration::from_secs(180));
        }
    });
}

// ── session end ───────────────────────────────────────────────────────────────────────
// A hidden top-level window (message-only windows do not get the WM_QUERYENDSESSION broadcast)
// with its own message loop on this thread.
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage, MSG,
    WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
};

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => {
            // Start stopping now, without blocking the answer (same moment the WinUI app's
            // SessionEnding handler ran). The verb stops PHP first, then the rest.
            if let Ok(mut g) = SHUTDOWN_STOP.lock() {
                if g.is_none() {
                    *g = spawn_hidden("__shutdown-stop");
                }
            }
            1 // never block shutdown
        }
        WM_ENDSESSION => {
            // Windows ends the process soon after this returns: give the stop a short, bounded
            // wait (well inside the shutdown budget), and never kill it — it keeps running on its own.
            if wparam != 0 {
                if let Ok(mut g) = SHUTDOWN_STOP.lock() {
                    if let Some(c) = g.as_mut() {
                        wait_for(c, Duration::from_secs(4), false);
                    }
                }
            } else if let Ok(mut g) = SHUTDOWN_STOP.lock() {
                *g = None; // shutdown was cancelled; a later one may stop again
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn session_end_watcher() {
    let class: Vec<u16> = "BHServeSessionEnd\0".encode_utf16().collect();
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPED, // never shown
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
