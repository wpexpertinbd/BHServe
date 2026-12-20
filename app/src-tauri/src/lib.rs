mod engine;

use engine::{Engine, RunResult};
use std::sync::OnceLock;
use tauri::Manager;

static ENGINE: OnceLock<Engine> = OnceLock::new();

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
        return Err(if r.stderr.trim().is_empty() { format!("engine exited {}", r.code) } else { r.stderr });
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
    })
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let _ = ENGINE.set(Engine::locate(app.path().resource_dir().ok()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![engine_api, engine_run, engine_info, host_state])
        .run(tauri::generate_context!())
        .expect("error while running BHServe");
}
