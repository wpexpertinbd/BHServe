//! The tasks on Windows. What an elevated program prints can't be read by whoever asked for it, so the exit code says why
//! something failed (`tasks::windows_reason`).

use bhserve_admin::tasks::{Task, CANT_WRITE, DOWNLOAD_FAILED, NOT_MICROSOFT, SETUP_FAILED, TOO_FEW_RIGHTS};
use std::ffi::{c_void, OsString};
use std::fs;
use bhserve_admin::overwrite::overwrite;
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::Security::WinTrust::*;
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, FILE_FLAG_DELETE_ON_CLOSE, REPLACEFILE_IGNORE_MERGE_ERRORS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_System, SHGetKnownFolderPath};

const RUNTIME: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

pub fn run(tasks: &[Task]) -> i32 {
    // SAFETY: a number only. Nothing is loaded from any other folder than Windows' own.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if !elevated() {
        return TOO_FEW_RIGHTS;
    }
    // The first reason counts.
    tasks.iter().map(one).fold(0, |all, code| if all == 0 { code } else { all })
}

fn one(task: &Task) -> i32 {
    match task {
        Task::NamesChange { add, remove } => names(add, remove),
        Task::Trust(Some(certificate)) => trust(certificate),
        Task::Runtime => runtime(),
        _ => bhserve_admin::tasks::UNKNOWN,
    }
}

fn elevated() -> bool {
    // SAFETY: the token is closed; the answer has the size that is said.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let (mut e, mut size) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
        let good = GetTokenInformation(token, TokenElevation, (&raw mut e).cast(), size_of::<TOKEN_ELEVATION>() as u32, &mut size);
        CloseHandle(token);
        good != 0 && e.TokenIsElevated != 0
    }
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
/// Asked from Windows, not from the environment: that is the user's.
fn folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    let mut p = null_mut();
    // SAFETY: Windows gives a text that ends with a zero, and wants it back.
    unsafe {
        let good = SHGetKnownFolderPath(id, 0, null_mut(), &mut p) == 0 && !p.is_null();
        let found = good.then(|| {
            let size = (0..).take_while(|i| *p.add(*i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, size)))
        });
        CoTaskMemFree(p as *const c_void);
        found
    }
}

// ── names ───────────────────────────────────────────────────────────────────
const TAG: &[u8] = b"# BHServe";

/// Windows' hosts file knows no patterns: one line for each name, with our mark.
fn names(add: &[String], remove: &[String]) -> i32 {
    let Some(file) = folder(&FOLDERID_System).map(|s| s.join("drivers").join("etc").join("hosts")) else { return CANT_WRITE };
    // Two sites at once: the second one waits, or it would write back what the first one read before its change.
    let Some(_one) = alone(&file.with_extension("bhserve-lock")) else { return CANT_WRITE };
    // Scanners look at this file, and hold it for a moment.
    for wait in [0, 200, 500, 1000, 2000] {
        std::thread::sleep(Duration::from_millis(wait));
        let old = match fs::read(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => continue,
        };
        let new = with_names(&old, add, remove);
        if new == old || (put(&file, &new, &old) && fs::read(&file).is_ok_and(|t| t == new)) {
            return 0;
        }
    }
    CANT_WRITE
}

/// Only an administrator can make files in that folder. Nobody else can open it as long as we have it, and it goes with us.
fn alone(lock: &Path) -> Option<fs::File> {
    let begin = Instant::now();
    loop {
        match fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE).open(lock) {
            Ok(f) => return Some(f),
            Err(_) if begin.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
}

fn put(file: &Path, text: &[u8], old: &[u8]) -> bool {
    let new = file.with_extension("bhserve-new");
    let written = fs::File::create(&new).and_then(|mut f| f.write_all(text).and_then(|()| f.sync_all()));
    if written.is_err() {
        let _ = fs::remove_file(&new);
        return false;
    }
    // Keeps the rights of the old file. SAFETY: both texts end with a zero.
    let done = unsafe { ReplaceFileW(wide(file).as_ptr(), wide(&new).as_ptr(), null(), REPLACEFILE_IGNORE_MERGE_ERRORS, null(), null()) } != 0;
    // Not there yet, or a scanner does not let go of it: then into the file itself.
    let done = done || overwrite(file, text, old).is_ok();
    let _ = fs::remove_file(&new);
    done
}

/// The file can have any letters of old times in it: only bytes are compared.
fn with_names(old: &[u8], add: &[String], remove: &[String]) -> Vec<u8> {
    let ours = |line: &[u8], name: &str| {
        let Some(at) = line.windows(TAG.len()).position(|w| w == TAG) else { return false };
        let before = line.get(..at).unwrap_or_default().split(|b| *b == b'#').next().unwrap_or_default();
        before.split(|b| b.is_ascii_whitespace()).any(|w| w == name.as_bytes())
    };
    let mut new: Vec<u8> = old.split_inclusive(|b| *b == b'\n').filter(|l| !remove.iter().any(|n| ours(l, n))).flatten().copied().collect();
    for n in add {
        if new.split(|b| *b == b'\n').any(|l| ours(l, n)) {
            continue;
        }
        if new.last().is_some_and(|b| *b != b'\n') {
            new.extend(b"\r\n");
        }
        new.extend(format!("127.0.0.1 {n} ").as_bytes());
        new.extend(TAG);
        new.extend(b"\r\n");
    }
    new
}

// ── certificates ────────────────────────────────────────────────────────────
/// For the whole computer: programs that look into HTTPS (ESET, Kaspersky) only ask there.
fn trust(certificate: &[u8]) -> i32 {
    let root = wide("Root");
    let size = u32::try_from(certificate.len()).unwrap_or(0);
    // SAFETY: the texts end with a zero, the certificate has the size that is said, the store is closed.
    unsafe {
        let store = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE, root.as_ptr().cast());
        if store.is_null() {
            return CANT_WRITE;
        }
        let good = CertAddEncodedCertificateToStore(store, X509_ASN_ENCODING, certificate.as_ptr(), size, CERT_STORE_ADD_USE_EXISTING, null_mut());
        CertCloseStore(store, 0);
        if good != 0 { 0 } else { CANT_WRITE }
    }
}

// ── Microsoft's runtime ─────────────────────────────────────────────────────
/// A folder below `Program Files`, where only an administrator can write. It is gone at the end.
struct Private(PathBuf);
impl Private {
    fn new() -> Option<Private> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = folder(&FOLDERID_ProgramFiles)?.join(format!("BHServe-setup-{}-{now}", std::process::id()));
        // A new one: nobody has put anything into it.
        fs::create_dir(&path).ok()?;
        let new = Private(path);
        fs::create_dir(new.temp()).ok().map(|()| new)
    }
    /// Of its own, one level down: Microsoft's setup also makes a folder beside it, whose name is one letter shorter.
    fn temp(&self) -> PathBuf {
        self.0.join("temp")
    }
}
impl Drop for Private {
    fn drop(&mut self) {
        // The setup is still closing its files when it has said that it is done.
        for wait in [0, 500, 1000, 2000, 4000, 8000] {
            std::thread::sleep(Duration::from_millis(wait));
            if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
        }
    }
}

/// PHP for Windows needs it. Downloaded here, not taken from the user: between the check and the start nobody can
/// exchange it.
fn runtime() -> i32 {
    let (Some(d), Some(system)) = (Private::new(), folder(&FOLDERID_System)) else { return CANT_WRITE };
    let setup = d.0.join("vc_redist.x64.exe");
    let start = |program: &Path, args: &[&str]| {
        let windows = system.parent().unwrap_or(&system).to_path_buf();
        let mut c = Command::new(program);
        c.args(args).env_clear().current_dir(&d.0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000);
        c.env("SystemRoot", &windows).env("windir", &windows).env("PATH", &system).env("TEMP", d.temp()).env("TMP", d.temp());
        if let Some(drive) = windows.components().next() {
            c.env("SystemDrive", drive.as_os_str());
        }
        c.status().ok().and_then(|s| s.code())
    };
    let to = setup.to_string_lossy().into_owned();
    let safe = ["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "30", "--retry", "3", "--speed-limit", "2048", "--speed-time", "30", "-o", &to, RUNTIME];
    if start(&system.join("curl.exe"), &safe) != Some(0) {
        return DOWNLOAD_FAILED;
    }
    if !by_microsoft(&setup) {
        return NOT_MICROSOFT;
    }
    // 3010: it wants a restart of the computer. 1638: a newer one is there.
    match start(&setup, &["/install", "/quiet", "/norestart"]) {
        Some(0 | 3010 | 1638) => 0,
        _ => SETUP_FAILED,
    }
}

/// Does Windows accept the signature on exactly this file, and is it Microsoft's own, up to Microsoft's own root?
fn by_microsoft(file: &Path) -> bool {
    let path = wide(file);
    let mut f = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: path.as_ptr(), ..Default::default() };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut f },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut what = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: all structures live until the state is closed, and say their own size.
    unsafe {
        let good = WinVerifyTrust(null_mut(), &mut what, (&raw mut data).cast()) == 0;
        let good = good && microsoft_signed(data.hWVTStateData);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(null_mut(), &mut what, (&raw mut data).cast());
        good
    }
}
/// # Safety
/// `state` is the one of a check that has gone well and is still open.
unsafe fn microsoft_signed(state: HANDLE) -> bool {
    // SAFETY: Windows owns what it points to until the state is closed.
    unsafe {
        let known = WTHelperProvDataFromStateData(state);
        if known.is_null() {
            return false;
        }
        let signer = WTHelperGetProvSignerFromChain(known, 0, 0, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() || (*signer).pChainContext.is_null() {
            return false;
        }
        let mut name = [0u16; 128];
        let of = (*(*signer).pasCertChain).pCert;
        let size = CertGetNameStringW(of, CERT_NAME_ATTR_TYPE, 0, szOID_ORGANIZATION_NAME.cast(), name.as_mut_ptr(), name.len() as u32);
        let name = String::from_utf16_lossy(name.get(..(size as usize).saturating_sub(1)).unwrap_or_default());
        // Microsoft has one root for Windows itself and one for its other programs. Windows answers for one of them.
        let root = |flags| {
            let ask = CERT_CHAIN_POLICY_PARA { cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32, dwFlags: flags, ..Default::default() };
            let mut answer = CERT_CHAIN_POLICY_STATUS { cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32, ..Default::default() };
            let asked = CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_MICROSOFT_ROOT, (*signer).pChainContext, &ask, &mut answer);
            asked != 0 && answer.dwError == 0
        };
        name == "Microsoft Corporation" && (root(0) || root(MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BHSERVE_TEST_SIGNED: a program of Microsoft. BHSERVE_TEST_OTHER: one signed by somebody else.
    #[test]
    #[ignore = "needs two signed programs"]
    fn only_microsofts_own_programs() {
        let file = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let good = file("BHSERVE_TEST_SIGNED");
        assert!(by_microsoft(&good));
        assert!(!by_microsoft(&file("BHSERVE_TEST_OTHER")));
        assert!(!by_microsoft(&std::env::current_exe().unwrap()), "not signed at all");
        let mut bytes = fs::read(&good).unwrap();
        let middle = bytes.len() / 2;
        *bytes.get_mut(middle).unwrap() ^= 1;
        let changed = std::env::temp_dir().join("bhserve-changed.exe");
        fs::write(&changed, bytes).unwrap();
        let answer = by_microsoft(&changed);
        fs::remove_file(&changed).unwrap();
        assert!(!answer, "one bit is different");
        assert!(!by_microsoft(Path::new("C:/not/there.exe")));
    }

    #[test]
    fn only_our_lines_change() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        let old = b"# caf\xe9\r\n127.0.0.1 a.test # BHServe\r\n1.2.3.4 a.test # mine\r\n127.0.0.1 my-a.test # BHServe";
        assert_eq!(with_names(old, &names(&["a.test"]), &[]), old, "it is there already");
        let new = with_names(old, &names(&["b.test", "b.test"]), &names(&["a.test"]));
        assert_eq!(new, b"# caf\xe9\r\n1.2.3.4 a.test # mine\r\n127.0.0.1 my-a.test # BHServe\r\n127.0.0.1 b.test # BHServe\r\n");
        assert_eq!(text(with_names(b"", &names(&["a.test"]), &[])), "127.0.0.1 a.test # BHServe\r\n");
    }

    #[test]
    fn who_signed_it() {
        let system = folder(&FOLDERID_System).unwrap();
        // Signed in a list beside it, not in itself: no answer is a yes.
        assert!(!by_microsoft(&std::env::current_exe().unwrap()));
        assert!(!by_microsoft(&system.join("drivers").join("etc").join("hosts")));
        assert!(!by_microsoft(&system.join("is-not-there.exe")));
    }
}
