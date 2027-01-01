//! What the app has to do on Windows only:
//! - stop every BHServe process when Windows ends the session (shutdown / restart / sign-out),
//!   otherwise php-cgi.exe workers hold up shutdown with "this app is preventing shutdown";
//! - after a launch that starts services, one ionCube verify-and-heal pass;
//! - the idempotent "localhost → 127.0.0.1" DB-host repair for imported sites;
//! - let the page rest while its window is closed or minimised.
//!
//! The first is done right here: Windows lets no new program start while it shuts down. The others are hidden verbs of the
//! engine (`__heal-php`, `__dbhost-fix`).

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static ENGINE_EXE: OnceLock<PathBuf> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

fn spawn_hidden(words: &str) -> Option<std::process::Child> {
    let exe = ENGINE_EXE.get()?;
    Command::new(exe).args(words.split(' ')).env("BHSERVE_GUI", "1").creation_flags(CREATE_NO_WINDOW).spawn().ok()
}

/// Wait for a child at most `limit`, then end it. True: it ended by itself, content.
fn wait_for(child: &mut std::process::Child, limit: Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if let Ok(Some(status)) = child.try_wait() {
            return status.success();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    false
}

/// Run one hidden engine verb, no console window; waits at most `limit`. True: it worked.
fn run_hidden(verb: &str, limit: Duration) -> bool {
    spawn_hidden(verb).is_some_and(|mut c| wait_for(&mut c, limit))
}

/// The shutdown stop, started once when Windows first asks (WM_QUERYENDSESSION). It answers with what brings back all that ran.
static SHUTDOWN_STOP: std::sync::Mutex<Option<std::thread::JoinHandle<Vec<Vec<String>>>>> = std::sync::Mutex::new(None);
/// False: the user, or another program, kept Windows running after all.
static ENDING: AtomicBool = AtomicBool::new(false);
/// How often Windows asked. Whoever brings back what ran stops when it asks again.
static ASKED: AtomicU32 = AtomicU32::new(0);
/// What still has to come back, in this order.
static BACK: std::sync::Mutex<Vec<Vec<String>>> = std::sync::Mutex::new(Vec::new());

/// The end was cancelled: start what ran, and what an earlier cancelled end had not got to yet. Several can wait here, and
/// an earlier stop can be the last to finish: each does all there is, one after the other. What does not start gets two
/// more tries after all the others, the computer is busy at that moment, and then the user is told.
fn bring_back(ran: Vec<Vec<String>>) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if let Ok(mut back) = BACK.lock() {
        let earlier: Vec<_> = back.drain(..).filter(|w| !ran.contains(w)).collect();
        *back = ran.into_iter().chain(earlier).collect();
    }
    let _one = ONE.lock();
    let (mut tried, mut failed): (Vec<Vec<String>>, Vec<Vec<String>>) = Default::default();
    while let Some(words) = BACK.lock().ok().and_then(|b| b.first().cloned()) {
        let asked = ASKED.load(SeqCst);
        if ENDING.load(SeqCst) {
            // When this end is cancelled too, the next one goes on here.
            if let Ok(mut back) = BACK.lock() {
                back.extend(failed);
            }
            return;
        }
        let tries = tried.iter().filter(|w| **w == words).count();
        std::thread::sleep(Duration::from_secs(5 * tries as u64));
        let good = ASKED.load(SeqCst) == asked && run_hidden(&words.join(" "), Duration::from_secs(60));
        // Asked in the meantime: Windows may have ended it again. It is started once more.
        if ASKED.load(SeqCst) != asked {
            continue;
        }
        let again = !good && tries < 2;
        if let Ok(mut back) = BACK.lock() {
            back.retain(|w| *w != words);
            if again {
                back.push(words.clone());
            }
        }
        if again {
            tried.push(words);
        } else if !good {
            failed.push(words);
        }
    }
    // The page says it, also later: it is there while the window is hidden.
    let names: Vec<&str> = failed.iter().filter_map(|w| w.last()).map(String::as_str).collect();
    if let Some(app) = APP.get().filter(|_| !names.is_empty()) {
        let _ = app.emit_to("main", "not-back", names.join(", "));
    }
}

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

pub fn init(app: AppHandle, engine: PathBuf, tray_launch: bool) {
    let _ = APP.set(app);
    let _ = ENGINE_EXE.set(engine);
    // Windows ends programs level by level, all of them begin at 0x280, and it ends a server without asking it. This app is
    // told before them all, and they go on until it has answered.
    // SAFETY: plain numbers.
    unsafe { SetProcessShutdownParameters(0x3FF, 0) };
    std::thread::spawn(session_end_watcher);
    std::thread::spawn(move || {
        run_hidden("__dbhost-fix", Duration::from_secs(60));
        if starts_services_on_launch() {
            // The page starts the services; give them (and a login's boot storm) time to settle.
            std::thread::sleep(Duration::from_secs(if tray_launch { 90 } else { 20 }));
            if !ENDING.load(SeqCst) {
                run_hidden("__heal-php", Duration::from_secs(180));
            }
        }
    });
}

/// WebView2 does not notice by itself that its window is closed or minimised: the page would go on drawing and asking,
/// 5 % of a processor core all day. Told so, it also gets `document.hidden` right, as on macOS and Linux.
pub fn page_follows_window(app: &AppHandle) {
    static SHOWN: AtomicBool = AtomicBool::new(true);
    let Some(w) = app.get_webview_window("main") else { return };
    let seen = w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false);
    if SHOWN.swap(seen, SeqCst) != seen {
        let page: &tauri::Webview = w.as_ref();
        let _ = if seen { page.show() } else { page.hide() };
    }
}

// ── session end ───────────────────────────────────────────────────────────────────────
// A hidden top-level window (message-only windows do not get the WM_QUERYENDSESSION broadcast)
// with its own message loop on this thread.
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::SetProcessShutdownParameters;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics, RegisterClassW, TranslateMessage, MSG, SM_SHUTTINGDOWN,
    WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
};

/// Once Windows ends the servers itself, no database closes its files any more.
fn begin_stop() {
    ENDING.store(true, SeqCst);
    ASKED.fetch_add(1, SeqCst);
    if let Ok(mut g) = SHUTDOWN_STOP.lock() {
        if g.is_none() {
            *g = std::thread::Builder::new().spawn(|| bhserve_core::Ctx::detect().map(|c| bhserve_core::session_ends(&c, &|| ENDING.load(SeqCst))).unwrap_or_default()).ok();
        }
    }
}
/// Windows gives a program 5 seconds.
fn wait_for_stop() {
    let start = std::time::Instant::now();
    let stops = || SHUTDOWN_STOP.lock().is_ok_and(|g| g.as_ref().is_some_and(|t| !t.is_finished()));
    while start.elapsed() < Duration::from_millis(4500) && stops() {
        std::thread::sleep(Duration::from_millis(50));
    }
}
/// The app's own windows hear of the end too, and their library (tao) then ends the whole app at once: not before the stop is
/// done. When the app is quit, nothing is stopped.
pub fn on_exit() {
    // SAFETY: only asks.
    if !ENDING.load(SeqCst) && unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 {
        begin_stop();
    }
    if ENDING.load(SeqCst) {
        wait_for_stop();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => {
            begin_stop();
            1 // never block shutdown
        }
        WM_ENDSESSION => {
            // Windows ends the process soon after this returns: give the stop a short, bounded
            // wait (well inside the shutdown budget).
            if wparam != 0 {
                wait_for_stop();
            } else if let Ok(mut g) = SHUTDOWN_STOP.lock() {
                // Cancelled: what was stopped comes back, and a later end may stop it again.
                ENDING.store(false, SeqCst);
                if let Some(stop) = g.take() {
                    std::thread::spawn(move || bring_back(stop.join().unwrap_or_default()));
                }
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
