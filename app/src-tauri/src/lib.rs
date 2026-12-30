mod engine;
mod host;
#[cfg(target_os = "macos")]
mod login_items;
mod metrics;
mod replaced;
#[cfg(windows)]
mod win;
pub mod update;

use engine::{Engine, RunResult};
use std::sync::OnceLock;
use tauri::Manager;

static ENGINE: OnceLock<Engine> = OnceLock::new();
/// The release the last check found. Install acts only on this, never on anything the page sends.
static FOUND: std::sync::Mutex<Option<update::Available>> = std::sync::Mutex::new(None);

fn eng() -> Result<&'static Engine, String> {
    ENGINE.get().ok_or_else(|| "engine not ready".to_string())
}

/// The `bhserve api` JSON snapshot the whole UI renders from.
#[tauri::command]
async fn engine_api() -> Result<serde_json::Value, String> {
    let e = eng()?;
    let r = tauri::async_runtime::spawn_blocking(move || e.run(&["api".to_string()], &[], false))
        .await
        .map_err(|e| e.to_string())??;
    if !r.ok {
        // bash prints its errors to stdout
        let why = [r.stderr.trim(), r.stdout.trim()].into_iter().find(|t| !t.is_empty()).map(|t| t.trim_start_matches("✗ ").to_string());
        return Err(why.unwrap_or_else(|| format!("engine exited {}", r.code)));
    }
    // The engine may print a warning line before the JSON; parse from the first '{'.
    let s = r.stdout.find('{').map(|i| &r.stdout[i..]).unwrap_or("");
    serde_json::from_str(s).map_err(|e| format!("bad engine JSON: {e}"))
}

/// Run one engine verb (as the user, or with the OS admin prompt when `admin` and allowed).
#[tauri::command]
async fn engine_run(args: Vec<String>, env: Option<Vec<(String, String)>>, admin: Option<bool>) -> Result<RunResult, String> {
    let e = eng()?;
    let env = env.unwrap_or_default();
    let _busy = replaced::Busy::new()?;
    tauri::async_runtime::spawn_blocking(move || e.run(&args, &env, admin.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn engine_info() -> serde_json::Value {
    serde_json::json!({
        "path": ENGINE.get().map(|e| e.path.to_string_lossy().into_owned()).unwrap_or_default(),
        "os": std::env::consts::OS,
        "version": env!("CARGO_PKG_VERSION"),
        // Debug builds only: open on a given page (screenshots without clicking).
        "startPage": if cfg!(debug_assertions) { std::env::var("BHSERVE_DEV_PAGE").unwrap_or_default() } else { String::new() },
    })
}

/// php.ini of one PHP version. The PATH always comes from the engine (`php ini path <key>`), never
/// from the page, so this can only ever touch the file the engine says belongs to that PHP.
fn phpini_path(e: &Engine, key: &str) -> Result<std::path::PathBuf, String> {
    let ok_key = key == "php"
        || key.strip_prefix("php@").is_some_and(|v| {
            let mut p = v.split('.');
            matches!((p.next(), p.next(), p.next()), (Some(a), Some(b), None)
                if !a.is_empty() && !b.is_empty() && a.chars().chain(b.chars()).all(|c| c.is_ascii_digit()))
        });
    if !ok_key {
        return Err(format!("not a PHP version: {key}"));
    }
    let r = e.run(&["php".into(), "ini".into(), "path".into(), key.into()], &[], false)?;
    let p = std::path::PathBuf::from(r.stdout.trim());
    if !r.ok || !p.is_absolute() || p.file_name().and_then(|n| n.to_str()) != Some("php.ini") {
        return Err(format!("Couldn't locate php.ini for {key}."));
    }
    Ok(p)
}

#[tauri::command]
async fn phpini_read(key: String) -> Result<serde_json::Value, String> {
    let e = eng()?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = phpini_path(e, &key)?;
        let content = std::fs::read_to_string(&p).map_err(|err| format!("{}: {err}", p.display()))?;
        Ok(serde_json::json!({ "path": p.to_string_lossy(), "content": content }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Save php.ini (temp file + rename in the same folder), then let the engine restart that FPM.
#[tauri::command]
async fn phpini_write(key: String, content: String) -> Result<RunResult, String> {
    let _busy = replaced::Busy::new()?;
    if content.len() > 4 * 1024 * 1024 {
        return Err("php.ini is too large".into());
    }
    let e = eng()?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = phpini_path(e, &key)?;
        host::atomic_write(&p, content.as_bytes(), 0o644)?;
        e.run(&["php".into(), "ini".into(), "reload".into(), key], &[], false)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Host facts the engine snapshot doesn't carry (same checks as the SwiftUI app's AppState).
/// macOS `dnsNeedsAdmin`: *.tld resolution not yet pointed at the user-run dnsmasq (127.0.0.1:5300),
/// or an old root DNS daemon is still installed — only then does a DNS start need the admin prompt.
#[tauri::command]
fn host_state(tld: String) -> serde_json::Value {
    let mut dns_needs_admin = false;
    if cfg!(target_os = "macos") {
        let tld: String = tld.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let tld = if tld.is_empty() { "test".to_string() } else { tld };
        let have = std::fs::read_to_string(format!("/etc/resolver/{tld}")).unwrap_or_default();
        let legacy = std::path::Path::new("/Library/LaunchDaemons/com.biswashost.bhserve.dnsmasq.plist").exists()
            || std::path::Path::new("/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist").exists();
        dns_needs_admin = have != "nameserver 127.0.0.1\nport 5300\n" || legacy;
    }
    serde_json::json!({ "dnsNeedsAdmin": dns_needs_admin })
}

/// macOS: BHServe's start at login is switched off in System Settings.
#[tauri::command]
async fn login_blocked() -> bool {
    #[cfg(target_os = "macos")]
    return login_items::blocked();
    #[cfg(not(target_os = "macos"))]
    false
}

#[tauri::command]
fn open_login_items() {
    #[cfg(target_os = "macos")]
    login_items::open_settings();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The desktop matches a window to its icon by this name (Wayland app_id / X11 WM_CLASS). Without
    // it the name was the launcher's, and Ubuntu's dock showed a generic gear.
    #[cfg(target_os = "linux")]
    glib::set_prgname(Some("com.biswashost.bhserve"));
    let app = tauri::Builder::default()
        // A second launch (double-click while running) just brings the window back.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let _ = ENGINE.set(Engine::locate(app.path().resource_dir().ok()));
            build_tray(app.handle())?;
            // Menu-bar / tray resident: a login launch stays hidden. macOS + Linux start-at-login
            // pass `--background`; the Windows Run key (kept from the WinUI app) passes `--tray`.
            let hidden = std::env::args().any(|a| a == "--background" || a == "--tray");
            #[cfg(windows)]
            if let Some(e) = ENGINE.get() {
                win::init(e.path.clone(), hidden);
            }
            if hidden {
                set_dock(app.handle(), false);
            } else {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|w, ev| {
            // Closing the window keeps BHServe running in the menu bar (no Dock icon).
            if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                api.prevent_close();
                let _ = w.hide();
                set_dock(w.app_handle(), false);
                replaced::restart_if_replaced(w.app_handle(), true);
            }
            if let tauri::WindowEvent::Focused(true) = ev {
                replaced::restart_if_replaced(w.app_handle(), false);
            }
        })
        .invoke_handler(tauri::generate_handler![
            engine_api, engine_run, engine_info, host_state, login_blocked, open_login_items, phpini_read, phpini_write, app_quit,
            pick_folder, open_in_editor, open_terminal, open_folder, env_read, env_write,
            update_check, update_install, open_homebrew_installer, shell_path_shadows,
            tray_links, system_metrics
        ])
        .build(tauri::generate_context!())
        .expect("error while building BHServe");
    app.run(|handle, ev| {
        // Clicking the Dock / Finder icon while running → open the window.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = ev {
            show_main(handle);
        }
        if let tauri::RunEvent::Exit = ev {
            #[cfg(windows)]
            win::on_exit();
            replaced::on_exit();
        }
        let _ = (handle, ev);
    });
}

#[tauri::command]
async fn pick_folder(app: tauri::AppHandle, start: Option<String>) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file();
        if let Some(s) = start.filter(|s| std::path::Path::new(s).is_dir()) {
            d = d.set_directory(s);
        }
        d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn open_in_editor(path: String) -> Result<Option<String>, String> {
    host::open_in_editor(&path)
}

#[tauri::command]
async fn open_folder(path: String) -> Result<(), String> {
    host::open_folder(&path)
}

#[tauri::command]
async fn open_terminal(path: String) -> Result<(), String> {
    host::open_terminal(&path)
}

#[tauri::command]
async fn env_read(site: String, part: String) -> Result<serde_json::Value, String> {
    let e = eng()?;
    tauri::async_runtime::spawn_blocking(move || host::env_read(e, &site, &part)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn env_write(site: String, part: String, content: String) -> Result<(), String> {
    let _busy = replaced::Busy::new()?;
    let e = eng()?;
    tauri::async_runtime::spawn_blocking(move || host::env_write(e, &site, &part, &content)).await.map_err(|e| e.to_string())?
}

/// Check GitHub for a newer release of this OS's channel. `auto` checks (launch, poll, window open)
/// are throttled to one per 30 min across restarts; a manual check always runs.
#[tauri::command]
async fn update_check(app: tauri::AppHandle, auto: bool) -> Result<serde_json::Value, String> {
    if auto {
        let stamp = app.path().app_data_dir().map_err(|e| e.to_string())?.join("update-check.txt");
        let due = std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_none_or(|age| age.as_secs() >= update::AUTO_CHECK_MIN_SECS);
        if !due {
            return Ok(serde_json::json!({ "status": "throttled" }));
        }
        // Stamp first, so a failed (e.g. rate-limited) check also backs off.
        if let Some(d) = stamp.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&stamp, b"");
    }
    let found = update::fetch(env!("CARGO_PKG_VERSION")).await?;
    *FOUND.lock().map_err(|e| e.to_string())? = found.clone();
    Ok(match found {
        Some(a) => serde_json::json!({ "status": "available", "available": a }),
        None => serde_json::json!({ "status": "upToDate" }),
    })
}

/// Download the release the last check found, verify its signature, then hand it to the OS
/// installer. Returns "quitting" (the app exits so the installer can replace it) or "installed".
#[tauri::command]
async fn update_install(app: tauri::AppHandle) -> Result<String, String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static INSTALLING: AtomicBool = AtomicBool::new(false);
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            INSTALLING.store(false, Ordering::SeqCst);
        }
    }
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("the update is already being installed".into());
    }
    let _release = Release;
    let _busy = replaced::Busy::new()?;
    let a = FOUND.lock().map_err(|e| e.to_string())?.clone().ok_or("check for updates first")?;
    let path = update::download(&a).await?;
    let version = a.version.clone();
    let quit = tauri::async_runtime::spawn_blocking(move || update::install(&path, &version)).await.map_err(|e| e.to_string())??;
    if quit {
        tauri::async_runtime::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_secs(1));
            app.exit(0);
        });
        Ok("quitting".into())
    } else {
        drop(_busy);
        tauri::async_runtime::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_secs(1));
            // Closed meanwhile: come back in the tray only.
            let shown = app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(true);
            replaced::restart_if_replaced(&app, !shown);
        });
        Ok("installed".into())
    }
}

#[tauri::command]
fn open_homebrew_installer() -> Result<(), String> {
    host::open_homebrew_installer()
}

#[tauri::command]
async fn shell_path_shadows() -> Vec<host::Shadow> {
    tauri::async_runtime::spawn_blocking(|| host::login_shell_path().map(|p| host::path_shadows(&p, host::is_exec)).unwrap_or_default())
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn app_quit(app: tauri::AppHandle) {
    app.exit(0);
}

fn show_main(app: &tauri::AppHandle) {
    if replaced::restart_if_replaced(app, false) {
        return;
    }
    set_dock(app, true);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// macOS: Dock icon only while the window is open (Regular ↔ Accessory). No-op elsewhere.
fn set_dock(app: &tauri::AppHandle, visible: bool) {
    #[cfg(target_os = "macos")]
    {
        let policy = if visible { tauri::ActivationPolicy::Regular } else { tauri::ActivationPolicy::Accessory };
        let _ = app.set_activation_policy(policy);
    }
    let _ = (app, visible);
}

/// A link the page puts in the tray menu (phpMyAdmin/Adminer/Mailpit, running sites).
#[derive(Clone, PartialEq, serde::Deserialize)]
struct TrayLink {
    title: String,
    url: String,
    /// "tool" (top level) or "site" (Open site submenu)
    kind: String,
}

/// The usage lines of the current tray menu, updated in place by the sampler.
#[derive(Clone)]
struct TrayItems {
    cpu: tauri::menu::MenuItem<tauri::Wry>,
    mem: tauri::menu::MenuItem<tauri::Wry>,
    disk: tauri::menu::MenuItem<tauri::Wry>,
    bat: Option<tauri::menu::MenuItem<tauri::Wry>>,
}
static TRAY_ITEMS: std::sync::Mutex<Option<TrayItems>> = std::sync::Mutex::new(None);
/// The items, with the lock already released. Tauri runs menu work on the main thread and waits for it, and
/// the main thread needs this lock to replace the menu: never call Tauri while holding it.
fn unlocked<T: Clone>(slot: &std::sync::Mutex<Option<T>>) -> Option<T> {
    slot.lock().ok().and_then(|t| t.clone())
}
static TRAY_LINKS: std::sync::Mutex<Vec<TrayLink>> = std::sync::Mutex::new(Vec::new());

fn usage_text(m: &metrics::Metrics) -> (String, String, String, Option<String>) {
    if !m.ready {
        let w = "…".to_string();
        return (format!("CPU  {w}"), format!("RAM  {w}"), format!("Disk  {w}"), None);
    }
    let bat = m.battery.as_ref().map(|b| {
        let st = match b.state.as_str() {
            "charging" => " · charging",
            "full" => " · full",
            "plugged" => " · plugged in",
            _ => "",
        };
        format!("Battery  {}%{st}", b.percent)
    });
    (
        format!("CPU  {:.0}%", m.cpu),
        format!("RAM  {} / {}  ({}%)", metrics::gb(m.mem_used), metrics::gb(m.mem_total), metrics::pct(m.mem_used, m.mem_total)),
        format!("Disk  {} / {}  ({}%)", metrics::gb(m.disk_used), metrics::gb(m.disk_total), metrics::pct(m.disk_used, m.disk_total)),
        bat,
    )
}

fn build_menu(app: &tauri::AppHandle) -> tauri::Result<(tauri::menu::Menu<tauri::Wry>, TrayItems)> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
    let m = metrics::latest();
    let (c, r, d, b) = usage_text(&m);
    let items = TrayItems {
        cpu: MenuItem::with_id(app, "m-cpu", c, false, None::<&str>)?,
        mem: MenuItem::with_id(app, "m-mem", r, false, None::<&str>)?,
        disk: MenuItem::with_id(app, "m-disk", d, false, None::<&str>)?,
        bat: match b { Some(t) => Some(MenuItem::with_id(app, "m-bat", t, false, None::<&str>)?), None => None },
    };
    let links = TRAY_LINKS.lock().map(|l| l.clone()).unwrap_or_default();
    let menu = Menu::new(app)?;
    menu.append(&items.cpu)?;
    menu.append(&items.mem)?;
    menu.append(&items.disk)?;
    if let Some(b) = &items.bat {
        menu.append(b)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "start", "Start All", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "stop", "Stop All", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "restart", "Restart All", true, None::<&str>)?)?;
    let tools: Vec<(usize, &TrayLink)> = links.iter().enumerate().filter(|(_, l)| l.kind == "tool").collect();
    let sites: Vec<(usize, &TrayLink)> = links.iter().enumerate().filter(|(_, l)| l.kind == "site").collect();
    if !tools.is_empty() || !sites.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    for (i, l) in &tools {
        menu.append(&MenuItem::with_id(app, format!("link:{i}"), format!("Open {}", l.title), true, None::<&str>)?)?;
    }
    if !sites.is_empty() {
        let mut entries = Vec::new();
        for (i, l) in &sites {
            entries.push(MenuItem::with_id(app, format!("link:{i}"), &l.title, true, None::<&str>)?);
        }
        let refs: Vec<&dyn IsMenuItem<tauri::Wry>> = entries.iter().map(|e| e as &dyn IsMenuItem<tauri::Wry>).collect();
        menu.append(&Submenu::with_items(app, "Open site", true, &refs)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "open", "Open BHServe", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok((menu, items))
}

fn rebuild_tray(app: &tauri::AppHandle) {
    let Some(tray) = app.tray_by_id("main") else { return };
    if let Ok((menu, items)) = build_menu(app) {
        let _ = tray.set_menu(Some(menu));
        // The old items are dropped after the lock is released: that calls Tauri too.
        let _old = TRAY_ITEMS.lock().ok().and_then(|mut t| t.replace(items));
    }
}

/// The page sends its tool + running-site links after each refresh; the menu is rebuilt only on change.
#[tauri::command]
fn tray_links(app: tauri::AppHandle, links: Vec<TrayLink>) {
    let links: Vec<TrayLink> = links
        .into_iter()
        .filter(|l| (l.url.starts_with("http://") || l.url.starts_with("https://")) && (l.kind == "tool" || l.kind == "site"))
        .take(15)
        .map(|mut l| { l.title = l.title.chars().filter(|c| !c.is_control()).take(80).collect(); l })
        .collect();
    {
        let Ok(mut cur) = TRAY_LINKS.lock() else { return };
        if *cur == links {
            return;
        }
        *cur = links;
    }
    let h = app.clone();
    let _ = app.run_on_main_thread(move || rebuild_tray(&h));
}

/// Latest CPU / memory / disk / battery sample for the Dashboard cards.
#[tauri::command]
fn system_metrics() -> metrics::Metrics {
    metrics::latest()
}

/// Menu-bar / tray menu: live usage lines, Start/Stop/Restart All (through the page: it owns the
/// admin-prompt rule and the busy guard; the hidden window's webview stays alive), tool + site links.
fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::tray::TrayIconBuilder;
    use tauri::Emitter;
    let (menu, items) = build_menu(app)?;
    if let Ok(mut t) = TRAY_ITEMS.lock() {
        *t = Some(items);
    }
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("BHServe")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_main(app),
            "quit" => app.exit(0),
            id @ ("start" | "stop" | "restart") => {
                let _ = app.emit_to("main", "tray-action", id.to_string());
            }
            id if id.starts_with("link:") => {
                let url = id[5..].parse::<usize>().ok()
                    .and_then(|i| TRAY_LINKS.lock().ok().and_then(|l| l.get(i).map(|x| x.url.clone())));
                if let Some(url) = url {
                    use tauri_plugin_opener::OpenerExt;
                    let _ = app.opener().open_url(url, None::<&str>);
                }
            }
            _ => {}
        });
    if cfg!(target_os = "macos") {
        tray = tray.icon_templated(tauri::include_image!("icons/tray-template.png"));
    } else if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    let h = app.clone();
    metrics::start(move |m| {
        let (c, r, d, b) = usage_text(m);
        let Some(t) = unlocked(&TRAY_ITEMS) else { return };
        if t.bat.is_some() != b.is_some() {
            let h2 = h.clone();
            let _ = h.run_on_main_thread(move || rebuild_tray(&h2));
            return;
        }
        let _ = t.cpu.set_text(c);
        let _ = t.mem.set_text(r);
        let _ = t.disk.set_text(d);
        if let (Some(bi), Some(bt)) = (&t.bat, b) {
            let _ = bi.set_text(bt);
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::unlocked;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;

    /// The sampler waits for the "main thread", which first replaces the menu and needs the same lock.
    #[test]
    fn a_sample_and_a_menu_rebuild_do_not_block_each_other() {
        let slot = Arc::new(Mutex::new(Some(1)));
        let (to_main, main_rx) = mpsc::channel::<mpsc::Sender<()>>();
        let (done, finished) = mpsc::channel();
        let (s, d) = (slot.clone(), done.clone());
        std::thread::spawn(move || {
            let _item = unlocked(&s);
            let (reply, wait) = mpsc::channel();
            to_main.send(reply).unwrap(); // set_text: run on the main thread …
            wait.recv().unwrap(); // … and wait for it
            d.send(()).unwrap();
        });
        std::thread::spawn(move || {
            let reply = main_rx.recv().unwrap(); // the sampler is waiting now
            let _old = slot.lock().unwrap().replace(2); // the rebuild comes first
            reply.send(()).unwrap();
            done.send(()).unwrap();
        });
        for _ in 0..2 {
            finished.recv_timeout(Duration::from_secs(5)).expect("deadlock");
        }
    }
}
