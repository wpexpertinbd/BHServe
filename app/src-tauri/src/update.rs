//! In-app updater: finds the newest BHServe release for THIS OS on GitHub, downloads its installer
//! and checks BiswasHost's Ed25519 signature before anything opens it.
//!
//! Compatible with the per-OS apps' updaters, which existing users still run (they must keep finding
//! the new releases): macOS = the repo's "Latest" release + its `.pkg`; Windows = newest `win-v*`
//! release + its `.exe`; Linux = newest `linux-v*` release + its `.deb`.
//!
//! Signature (family rule, see the BHAI updater): `<asset>.sig` = base64 Ed25519 over
//! `"BHServe release installer v1\0" + file name + "\0" + sha256(file)`. The label is per app, so a
//! signature of another BH app's installer never passes here. An installer without a valid
//! signature is never offered as installable and never opened.

use serde::Serialize;
use serde_json::Value;

pub const REPO: &str = "wpexpertinbd/BHServe";
pub const RELEASES_PAGE: &str = "https://github.com/wpexpertinbd/BHServe/releases/latest";
/// Every official installer lives under this prefix. Being on GitHub is not enough: anyone can
/// publish a release in their own repository.
pub const ASSET_PREFIX: &str = "https://github.com/wpexpertinbd/BHServe/releases/download/";
/// Automatic checks hit GitHub at most once per 30 min (unauthenticated API = 60 requests/hour/IP).
pub const AUTO_CHECK_MIN_SECS: u64 = 30 * 60;
const MAX_INSTALLER: u64 = 1_000_000_000;

pub use bhserve_admin::signature::{signature_ok, signed_message, SIGNING_KEY};

/// Numeric, component-wise; a pre-release suffix is ignored; rubbish counts as zero (no update).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parts = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// HTTPS on GitHub's own hosts only (release downloads redirect to *.githubusercontent.com).
pub fn is_github_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return false;
    }
    host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com")
}

pub fn is_official_asset(url: &str) -> bool {
    is_github_https(url) && url.starts_with(ASSET_PREFIX) && !url[ASSET_PREFIX.len()..].contains("..")
}

/// Keep a downloaded file inside its folder whatever the release calls it.
pub fn safe_file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    let s = s.trim_start_matches('.').to_string();
    if s.is_empty() { "BHServe-update".into() } else { s }
}

/// (tag prefix, installer suffix, releases API URL) for `os` (`std::env::consts::OS`).
pub fn channel(os: &str) -> (&'static str, &'static str, String) {
    match os {
        "macos" => ("v", ".pkg", format!("https://api.github.com/repos/{REPO}/releases/latest")),
        "windows" => ("win-v", ".exe", format!("https://api.github.com/repos/{REPO}/releases?per_page=30")),
        _ => ("linux-v", ".deb", format!("https://api.github.com/repos/{REPO}/releases?per_page=30")),
    }
}

/// Release file names spell one CPU several ways. A name with no CPU in it (or `_all`, `universal`)
/// fits every machine; a name for the other CPU never matches.
fn arch_fits(name: &str, arch: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let arm = ["arm64", "aarch64"];
    let intel = ["amd64", "x86_64", "x64"];
    let (mine, other): (&[&str], &[&str]) = if arch == "aarch64" { (&arm, &intel) } else { (&intel, &arm) };
    mine.iter().any(|a| n.contains(a)) || !other.iter().any(|a| n.contains(a))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub version: String,
    /// Set only when the release has an installer for this machine AND its `.sig`.
    pub asset_name: Option<String>,
    #[serde(skip)]
    pub asset_url: Option<String>,
    #[serde(skip)]
    pub asset_size: u64,
    #[serde(skip)]
    pub sig_url: Option<String>,
    pub page_url: String,
}

/// Pick the newest release of this OS's channel from the API body (one release or a list).
/// `Ok(None)` = up to date.
pub fn evaluate(body: &str, current: &str, os: &str, arch: &str) -> Result<Option<Available>, String> {
    let (prefix, suffix, _) = channel(os);
    let v: Value = serde_json::from_str(body).map_err(|e| format!("GitHub sent an unexpected answer ({e})"))?;
    let list: Vec<&Value> = match &v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![&v],
        _ => return Err("GitHub sent an unexpected answer".into()),
    };
    let mut best: Option<(String, &Value)> = None;
    for r in list {
        if r["draft"].as_bool() == Some(true) || r["prerelease"].as_bool() == Some(true) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or("");
        let Some(ver) = tag.strip_prefix(prefix) else { continue };
        // macOS "v" must not also swallow another channel's tag, and a version starts with a digit.
        if !ver.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if best.as_ref().is_none_or(|(b, _)| is_newer(ver, b)) {
            best = Some((ver.to_string(), r));
        }
    }
    let Some((ver, rel)) = best else { return Ok(None) };
    if !is_newer(&ver, current) {
        return Ok(None);
    }
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let url_of = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| a["browser_download_url"].as_str())
            .filter(|u| is_official_asset(u))
            .map(String::from)
    };
    let mut out = Available {
        version: ver,
        asset_name: None,
        asset_url: None,
        asset_size: 0,
        sig_url: None,
        page_url: rel["html_url"].as_str().filter(|u| is_github_https(u)).unwrap_or(RELEASES_PAGE).to_string(),
    };
    for a in &assets {
        let name = a["name"].as_str().unwrap_or("");
        if !name.to_ascii_lowercase().ends_with(suffix) || !arch_fits(name, arch) {
            continue;
        }
        if let (Some(u), Some(s)) = (url_of(name), url_of(&format!("{name}.sig"))) {
            out.asset_name = Some(name.to_string());
            out.asset_url = Some(u);
            out.sig_url = Some(s);
            out.asset_size = a["size"].as_u64().unwrap_or(0);
            break;
        }
    }
    Ok(Some(out))
}

fn client() -> Result<reqwest::Client, String> {
    #[allow(deprecated)] // ring has no post-quantum key exchange; fine for a GitHub download
    let _ = rustls::crypto::ring::default_provider().install_default();
    // Follow redirects only while they stay on GitHub over HTTPS.
    let policy = reqwest::redirect::Policy::custom(|a| {
        if a.previous().len() >= 10 || !is_github_https(a.url().as_str()) { a.stop() } else { a.follow() }
    });
    reqwest::Client::builder()
        .https_only(true)
        .redirect(policy)
        .user_agent(concat!("BHServe/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

pub async fn fetch(current: &str) -> Result<Option<Available>, String> {
    let (_, _, api) = channel(std::env::consts::OS);
    let r = client()?
        .get(&api)
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("couldn't reach GitHub ({e})"))?;
    let code = r.status();
    if code.as_u16() == 403 || code.as_u16() == 429 {
        // macOS: the "latest" page redirect is not rate-limited like the API, and the Mac installer's
        // name is fixed, so the update can still be found (and its signature still decides).
        if cfg!(target_os = "macos") {
            if let Ok(ver) = latest_by_redirect().await {
                return Ok(from_mac_version(&ver, current));
            }
        }
        return Err("GitHub rate-limited the check — try again in a few minutes".into());
    }
    if !code.is_success() {
        return Err(format!("couldn't reach GitHub (HTTP {})", code.as_u16()));
    }
    let body = r.text().await.map_err(|e| e.to_string())?;
    evaluate(&body, current, std::env::consts::OS, std::env::consts::ARCH)
}

pub const TAG_PREFIX: &str = "https://github.com/wpexpertinbd/BHServe/releases/tag/";

/// `https://github.com/wpexpertinbd/BHServe/releases/tag/v1.7.29` → `1.7.29` (Mac channel only;
/// anything else, including another channel's tag, gives None).
pub fn version_from_redirect(location: &str) -> Option<String> {
    let v = location.strip_prefix(TAG_PREFIX)?.strip_prefix('v')?;
    (!v.is_empty() && v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .then(|| v.to_string())
}

/// The Mac release's files have fixed names: `BHServe-<v>.pkg` + `.sig`.
pub fn from_mac_version(ver: &str, current: &str) -> Option<Available> {
    if !is_newer(ver, current) {
        return None;
    }
    let name = format!("BHServe-{ver}.pkg");
    let url = format!("{ASSET_PREFIX}v{ver}/{name}");
    Some(Available {
        version: ver.to_string(),
        asset_name: Some(name),
        sig_url: Some(format!("{url}.sig")),
        asset_url: Some(url),
        asset_size: 0,
        page_url: format!("{TAG_PREFIX}v{ver}"),
    })
}

async fn latest_by_redirect() -> Result<String, String> {
    let _ = client()?; // installs the TLS provider
    let c = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("BHServe/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let r = c.get(RELEASES_PAGE).timeout(std::time::Duration::from_secs(20)).send().await.map_err(|e| e.to_string())?;
    let loc = r.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    version_from_redirect(loc).ok_or_else(|| "no version in the latest-release redirect".into())
}

/// A new private folder for one download (0700 on Unix; never reuses an existing path).
fn private_dir() -> Result<std::path::PathBuf, String> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("bhserve-update-{}-{nanos}", std::process::id()));
    #[cfg(unix)]
    let made = std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&dir);
    #[cfg(not(unix))]
    let made = std::fs::create_dir(&dir);
    made.map_err(|e| format!("couldn't make a download folder ({e})"))?;
    Ok(dir)
}

/// An installer whose signature is good.
#[cfg_attr(windows, allow(dead_code))] // there the file only has to stay open
pub struct Installer {
    pub path: std::path::PathBuf,
    name: String,
    signature: String,
    /// Windows: while this is open nobody can write to the file or put another one in its place.
    file: std::fs::File,
}

/// Download the installer, then verify its signature. Returns it only when it verified.
pub async fn download(a: &Available) -> Result<Installer, String> {
    use sha2::Digest;
    use std::io::Write;
    let (Some(url), Some(name), Some(sig_url)) = (a.asset_url.as_deref(), a.asset_name.as_deref(), a.sig_url.as_deref()) else {
        return Err("this release has no signed installer for this computer — download it from the release page".into());
    };
    // Checked again here: this is the call that acts on the URLs.
    if !is_official_asset(url) || !is_official_asset(sig_url) {
        return Err("that download is not a BHServe release; refusing it".into());
    }
    let c = client()?;
    let sig = {
        let r = c.get(sig_url).timeout(std::time::Duration::from_secs(60)).send().await
            .map_err(|e| format!("couldn't get the update's signature ({e})"))?;
        if !r.status().is_success() {
            return Err(format!("couldn't get the update's signature (HTTP {})", r.status().as_u16()));
        }
        let b = r.bytes().await.map_err(|e| e.to_string())?;
        if b.len() > 1024 {
            return Err("the update's signature file is not valid".into());
        }
        String::from_utf8_lossy(&b).into_owned()
    };
    let dir = private_dir()?;
    let path = dir.join(safe_file_name(name));
    let fail = |msg: String| {
        let _ = std::fs::remove_dir_all(&dir);
        Err(msg)
    };
    let mut resp = match c.get(url).timeout(std::time::Duration::from_secs(900)).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => return fail(format!("download failed (HTTP {})", r.status().as_u16())),
        Err(e) => return fail(format!("download failed ({e})")),
    };
    let mut out = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(f) => f,
        Err(e) => return fail(format!("couldn't save the download ({e})")),
    };
    let mut n = 0u64;
    loop {
        let chunk = match resp.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => return fail(format!("download interrupted ({e})")),
        };
        n += chunk.len() as u64;
        if n > MAX_INSTALLER || (a.asset_size > 0 && n > a.asset_size) {
            return fail("the download is larger than expected; discarded".into());
        }
        if let Err(e) = out.write_all(&chunk) {
            return fail(format!("couldn't save the download ({e})"));
        }
    }
    if let Err(e) = out.sync_all() {
        return fail(format!("couldn't save the download ({e})"));
    }
    drop(out);
    if a.asset_size > 0 && n != a.asset_size {
        return fail("the download was incomplete; try again".into());
    }
    // What is checked is the file as it lies there now, and it stays open from here on.
    let checked = open_kept(&path).and_then(|mut f| {
        let mut hasher = sha2::Sha256::new();
        std::io::copy(&mut f, &mut hasher)?;
        Ok((f, <[u8; 32]>::from(hasher.finalize())))
    });
    match checked {
        Ok((file, digest)) if signature_ok(name, &digest, &sig) => Ok(Installer { path, name: name.into(), signature: sig.trim().into(), file }),
        Ok(_) => fail("this update is not signed by BiswasHost; it was deleted and will not be opened".into()),
        Err(e) => fail(format!("couldn't read the download ({e})")),
    }
}

fn open_kept(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1); // others may only read
    o.read(true).open(path)
}

#[cfg(windows)]
fn shell_open_exe(path: &std::path::Path, args: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("open".as_ref()), wide(path.as_os_str()), wide(args.as_ref()));
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
    };
    // > 32 = started; otherwise an error code (5 = the user declined UAC).
    if r as isize > 32 {
        Ok(())
    } else if r as isize == 5 {
        Err("The update was cancelled (administrator approval is needed to install it).".into())
    } else {
        Err(format!("couldn't start the installer (error {})", r as isize))
    }
}

#[cfg(not(windows))]
fn shell_open_exe(_path: &std::path::Path, _args: &str) -> Result<(), String> {
    Err("not Windows".into())
}

/// Hand the verified installer to the OS. `Ok(true)` = the app should quit now so the installer can
/// replace it (macOS .pkg, Windows .exe); `Ok(false)` = installed in place (Linux .deb).
pub fn install(it: &Installer, version: &str, engine: &std::path::Path) -> Result<bool, String> {
    let path = it.path.as_path();
    if cfg!(target_os = "macos") {
        // The .pkg's preinstall quits the running app by its exact path; postinstall reopens it.
        match std::process::Command::new("/usr/bin/open").arg(path).status() {
            Ok(s) if s.success() => Ok(true),
            Ok(_) => Err(format!("macOS couldn't open the installer — open it yourself: {}", path.display())),
            Err(e) => Err(format!("couldn't open the installer ({e})")),
        }
    } else if cfg!(windows) {
        // Through the shell (like the WinUI updater's UseShellExecute): the installer needs admin,
        // and a plain CreateProcess of it fails with ERROR_ELEVATION_REQUIRED instead of asking UAC.
        shell_open_exe(path, "/FORCECLOSEAPPLICATIONS")?;
        Ok(true)
    } else {
        let done = install_package(it, version, engine);
        let _ = std::fs::remove_dir_all(path.parent().unwrap_or(path));
        done.map(|()| false)
    }
}

/// Linux: the task `update` of the installed bhserve-admin gets the package itself, not its name: it checks the signature
/// once more, on a copy that nobody else can change.
#[cfg(unix)]
fn install_package(it: &Installer, version: &str, engine: &std::path::Path) -> Result<(), String> {
    use std::io::{Seek, SeekFrom};
    let words = ["update".to_string(), it.name.clone(), it.signature.clone()];
    let mut file = it.file.try_clone().map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let out = crate::admin::command(engine, &words)?.stdin(file).output().map_err(|e| format!("couldn't start the installer ({e})"))?;
    // It can end badly and still have done it: ask dpkg what is really installed now.
    let now = std::process::Command::new("dpkg-query").args(["-W", "-f=${Status}|${Version}", "bhserve"]).output();
    let now = now.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if now == format!("install ok installed|{version}") {
        return Ok(());
    }
    if out.stdout.is_empty() && matches!(out.status.code(), Some(126 | 127)) {
        return Err("Cancelled — administrator approval is required to install the update.".into());
    }
    let said = crate::engine::strip_ansi(&String::from_utf8_lossy(if out.stdout.is_empty() { &out.stderr } else { &out.stdout }));
    // Its last words are the reason.
    let why = said.lines().rev().find(|l| l.trim_start().starts_with('✗')).unwrap_or(&said).trim().trim_start_matches("✗ ");
    Err(if why.is_empty() { format!("the install failed (dpkg reports: {now})") } else { why.chars().take(400).collect() })
}
#[cfg(not(unix))]
fn install_package(_: &Installer, _: &str, _: &std::path::Path) -> Result<(), String> {
    Err("not Linux".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(name: &str, data: &[u8], seed: [u8; 32]) -> String {
        use base64::Engine;
        use ed25519_dalek::Signer;
        use sha2::Digest;
        let d: [u8; 32] = sha2::Sha256::digest(data).into();
        let k = ed25519_dalek::SigningKey::from_bytes(&seed);
        base64::engine::general_purpose::STANDARD.encode(k.sign(&signed_message(name, &d)).to_bytes())
    }

    #[test]
    fn a_signature_from_another_key_fails() {
        use sha2::Digest;
        let d: [u8; 32] = sha2::Sha256::digest(b"pkg").into();
        assert!(!signature_ok("BHServe-2.0.1.pkg", &d, &sign("BHServe-2.0.1.pkg", b"pkg", [7; 32])));
        assert!(!signature_ok("BHServe-2.0.1.pkg", &d, "not base64!"));
        assert!(!signature_ok("BHServe-2.0.1.pkg", &d, ""));
    }

    #[test]
    fn the_label_is_bhserve_not_another_app() {
        let m = signed_message("x.pkg", &[0; 32]);
        assert!(m.starts_with(b"BHServe release installer v1\0x.pkg\0"));
    }

    const LIST: &str = r#"[
      {"tag_name":"v1.7.29","draft":false,"html_url":"https://github.com/wpexpertinbd/BHServe/releases/tag/v1.7.29",
       "assets":[{"name":"BHServe-1.7.29.pkg","size":10,"browser_download_url":"https://github.com/wpexpertinbd/BHServe/releases/download/v1.7.29/BHServe-1.7.29.pkg"}]},
      {"tag_name":"linux-v2.0.1","draft":false,"html_url":"https://github.com/wpexpertinbd/BHServe/releases/tag/linux-v2.0.1",
       "assets":[
        {"name":"bhserve_2.0.1_amd64.deb","size":5,"browser_download_url":"https://github.com/wpexpertinbd/BHServe/releases/download/linux-v2.0.1/bhserve_2.0.1_amd64.deb"},
        {"name":"bhserve_2.0.1_amd64.deb.sig","size":88,"browser_download_url":"https://github.com/wpexpertinbd/BHServe/releases/download/linux-v2.0.1/bhserve_2.0.1_amd64.deb.sig"},
        {"name":"bhserve_2.0.1_arm64.deb","size":6,"browser_download_url":"https://github.com/wpexpertinbd/BHServe/releases/download/linux-v2.0.1/bhserve_2.0.1_arm64.deb"},
        {"name":"bhserve_2.0.1_arm64.deb.sig","size":88,"browser_download_url":"https://github.com/wpexpertinbd/BHServe/releases/download/linux-v2.0.1/bhserve_2.0.1_arm64.deb.sig"}]},
      {"tag_name":"linux-v9.0.0","draft":true,"assets":[]},
      {"tag_name":"win-v2.0.1","draft":false,"assets":[
        {"name":"BHServe-Setup-2.0.1.exe","size":7,"browser_download_url":"https://github.com/someone/else/releases/download/win-v2.0.1/BHServe-Setup-2.0.1.exe"},
        {"name":"BHServe-Setup-2.0.1.exe.sig","size":88,"browser_download_url":"https://github.com/someone/else/releases/download/win-v2.0.1/BHServe-Setup-2.0.1.exe.sig"}]}
    ]"#;

    #[test]
    fn each_os_reads_only_its_own_channel_and_cpu() {
        let l = evaluate(LIST, "2.0.0", "linux", "aarch64").unwrap().unwrap();
        assert_eq!(l.version, "2.0.1");
        assert_eq!(l.asset_name.as_deref(), Some("bhserve_2.0.1_arm64.deb"));
        let l = evaluate(LIST, "2.0.0", "linux", "x86_64").unwrap().unwrap();
        assert_eq!(l.asset_name.as_deref(), Some("bhserve_2.0.1_amd64.deb"));
        // the newer linux-v9 is a draft → ignored; mac only sees v*, which is older here
        assert_eq!(evaluate(LIST, "2.0.0", "macos", "aarch64").unwrap(), None);
    }

    #[test]
    fn unsigned_or_foreign_installers_are_not_installable() {
        // mac v1.7.29 has no .sig → found but not installable
        let m = evaluate(LIST, "1.7.0", "macos", "aarch64").unwrap().unwrap();
        assert_eq!(m.version, "1.7.29");
        assert_eq!(m.asset_name, None);
        // win assets live in another repository → refused
        let w = evaluate(LIST, "2.0.0", "windows", "x86_64").unwrap().unwrap();
        assert_eq!(w.asset_name, None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("2.0.0", "1.7.29"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("rubbish", "0.0.1"));
    }

    #[test]
    fn only_github_over_https() {
        assert!(is_github_https("https://release-assets.githubusercontent.com/x"));
        assert!(!is_github_https("http://github.com/x"));
        assert!(!is_github_https("https://github.com.evil.example/x"));
        assert!(!is_github_https("https://evil@github.com/x"));
        assert!(!is_official_asset("https://github.com/wpexpertinbd/BHServe/releases/download/../../x/y"));
        assert!(!is_official_asset("https://github.com/wpexpertinbd/BHServeX/releases/download/v1/x.pkg"));
    }

    #[test]
    fn the_latest_redirect_gives_a_safe_mac_version() {
        assert_eq!(version_from_redirect("https://github.com/wpexpertinbd/BHServe/releases/tag/v1.7.29").as_deref(), Some("1.7.29"));
        assert_eq!(version_from_redirect("https://github.com/wpexpertinbd/BHServe/releases/tag/win-v1.0.75"), None);
        assert_eq!(version_from_redirect("https://github.com/wpexpertinbd/BHServe/releases/tag/v1.0/../../x"), None);
        assert_eq!(version_from_redirect("https://github.com/evil/BHServe/releases/tag/v9.9.9"), None);
        let a = from_mac_version("2.0.1", "2.0.0").unwrap();
        assert!(is_official_asset(a.asset_url.as_deref().unwrap()));
        assert!(is_official_asset(a.sig_url.as_deref().unwrap()));
        assert_eq!(from_mac_version("2.0.0", "2.0.0"), None);
    }

    #[test]
    #[ignore]
    fn live_redirect_finds_the_mac_release() {
        let v = tauri::async_runtime::block_on(latest_by_redirect()).unwrap();
        assert!(is_newer(&v, "1.0.0"), "{v}");
    }

    /// Live: a release download redirects to GitHub's asset host, which our policy must follow.
    #[test]
    #[ignore]
    fn live_asset_redirect_is_followed() {
        let r = tauri::async_runtime::block_on(async {
            client().unwrap().get(format!("{ASSET_PREFIX}v1.7.29/BHServe-1.7.29.pkg")).send().await
        }).unwrap();
        assert!(r.status().is_success(), "{} {}", r.status(), r.url());
        assert!(is_github_https(r.url().as_str()));
    }

    /// Live: TLS + GitHub API + parsing (run with `--ignored`; uses one API call).
    #[test]
    #[ignore]
    fn live_check_reads_the_real_channel() {
        let rt = tauri::async_runtime::block_on(fetch("1.0.0")).unwrap().unwrap();
        assert!(is_newer(&rt.version, "1.0.0"), "{rt:?}");
        assert!(is_github_https(&rt.page_url));
    }

    #[test]
    fn file_names_stay_in_their_folder() {
        assert_eq!(safe_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_file_name(""), "BHServe-update");
    }
}
