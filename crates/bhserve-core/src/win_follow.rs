//! What follows from a change of a site on Windows: PHP's start, the first page, names in the hosts file, certificates that
//! the computer trusts. The last two need the administrator: `bhserve-admin.exe` does them, after one question of Windows.

use crate::report::Report;
use crate::site::FIRST_PAGE;
use crate::win_commands::{info, ok, warn, Done, Work};
use crate::win_processes::{ask, quiet, remove, wait_for};
use crate::win_rules::php_port;
use crate::win_run::{make_folder, one, Run};
use crate::win_words::is_mapped;
use crate::windows::{read, settings, wide, windows_system};
use bhserve_admin::tasks::{certificate_in, windows_reason};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const DECLINED: &str = "you didn't allow it";
const NOT_KEPT: &str = "Windows did not keep the change";

/// The names a change adds and takes away.
pub fn names_of(report: &Report) -> (Vec<String>, Vec<String>) {
    let of = |what: &str| {
        let lines = report.lines().filter(|(kind, _)| *kind == "next").filter_map(|(_, words)| words.strip_prefix(what));
        lines.flat_map(str::split_whitespace).map(str::to_string).collect()
    };
    (of("hosts add "), of("hosts remove "))
}

impl Work<'_> {
    /// Say what a step has to say, then do what follows from it. Also when a later part of the step was refused: what it
    /// changed before stays.
    pub fn follow(&mut self, (mut report, done): (Report, Done)) -> Done {
        let next: Vec<String> = report.lines().filter(|(kind, _)| *kind == "next").map(|(_, words)| words.to_string()).collect();
        let (add, take) = names_of(&report);
        report.show();
        for words in &next {
            match words.split_once(' ') {
                Some(("php", version)) => {
                    let (mut said, started) = one(self.ctx, &["php", "start", version]);
                    said.show();
                    match started {
                        Ok(_) => ok(format!("php-cgi {version} on :{}", php_port(version))),
                        Err(why) => warn(format!("{why} (site will 502 until then)")),
                    }
                }
                Some(("page", folder)) => first_page(Path::new(folder)),
                _ => {}
            }
        }
        for name in add.iter().filter(|n| has_name(n)) {
            ok(format!("hosts: {name} (already mapped)"));
        }
        for name in self.names(&add, &take) {
            self.not_done.push(format!(
                "{name} is saved, but does not open yet: its name is not in Windows' hosts file. Try again and say Yes to Windows' question. \
                 If a security program blocks the change, allow it there, or add this line by hand: 127.0.0.1 {name}"
            ));
        }
        done
    }

    /// Bring the hosts file in line, with one question of Windows for all names. The answer: names that are still missing.
    /// An old one that stays is only untidy, so it is just mentioned.
    pub fn names(&self, add: &[String], take: &[String]) -> Vec<String> {
        let add: Vec<&String> = add.iter().filter(|n| !has_name(n)).collect();
        let take: Vec<&String> = take.iter().filter(|n| has_name(n)).collect();
        if add.is_empty() && take.is_empty() {
            return Vec::new();
        }
        // For tests, where nobody can answer the question. "refused": as if somebody said no.
        let test = std::env::var("BHSERVE_SKIP_HOSTS").unwrap_or_default();
        if test == "refused" {
            return add.into_iter().cloned().collect();
        }
        if !test.is_empty() {
            add.iter().for_each(|n| warn(format!("hosts skipped (BHSERVE_SKIP_HOSTS) — add manually: 127.0.0.1 {n}")));
            return Vec::new();
        }
        info("Windows asks for permission to change the hosts file…");
        let words: Vec<String> = add.iter().map(|n| format!("+{n}")).chain(take.iter().map(|n| format!("-{n}"))).collect();
        // A command line has a limit. Said no once: not asked again.
        let done = words.chunks(100).try_for_each(|part| as_administrator(&[&["names".to_string()], part].concat()));
        // Judged by what is in the file: Windows does not always give the right exit code of a program with more rights. A
        // security program can also undo the change a moment later.
        let all = || add.iter().all(|n| has_name(n)) && !take.iter().any(|n| has_name(n));
        if done.as_ref().err().is_none_or(|why| why != DECLINED) {
            wait_for(Duration::from_millis(1800), all);
        }
        let (there, missing): (Vec<&String>, Vec<&String>) = add.iter().partition(|n| has_name(n));
        if let (Err(why), false) = (done, missing.is_empty()) {
            warn(format!("hosts file: {why}"));
        }
        there.iter().for_each(|n| ok(format!("hosts: {n} → 127.0.0.1")));
        for name in take.iter().filter(|n| has_name(n)) {
            warn(format!("hosts: {name} is still there (harmless; remove the line by hand if you like)"));
        }
        missing.into_iter().cloned().collect()
    }

    /// HTTPS for a site, and first of all that this computer trusts our certificates.
    pub fn secure(&mut self, domain: &str) -> Done {
        let r = Run::new(self.ctx);
        let mkcert = r.m.find("mkcert", "mkcert.exe").ok_or("mkcert not installed — run: bhserve install mkcert")?;
        // Also one of its other names: the certificate is made for the site.
        let domain = r.site_of(domain)?.map_or_else(|| domain.to_string(), |s| s.v.domain);
        if !crate::site::valid_host(&domain) {
            return Err(format!("invalid domain '{domain}'"));
        }
        crate::win_commands::title(format!("Provisioning trusted cert for {domain}"));
        self.trust(&mkcert);
        self.follow(crate::win_sites::change(self.ctx, &["site", "secure", &domain]))
    }

    /// That there is a certificate authority (mkcert's), trusted by this user and by the whole computer: security programs
    /// that look into HTTPS (ESET, Kaspersky) only ask the computer. mkcert always runs as the user, the administrator only
    /// adds the finished certificate.
    fn trust(&mut self, mkcert: &Path) {
        let run = |words: &[&str]| {
            let mut c = quiet(mkcert);
            c.args(words);
            ask(c, "", Duration::from_secs(120))
        };
        let folder = run(&["-CAROOT"]).out.trim().to_string();
        if folder.is_empty() {
            return warn("mkcert does not say where its CA is");
        }
        let root = Path::new(&folder).join("rootCA.pem");
        if !root.is_file() {
            // It makes its CA together with the first certificate.
            let tmp = self.ctx.home.join("tmp");
            let _ = make_folder(Some(&tmp));
            let [cert, key] = ["first.pem", "first-key.pem"].map(|f| tmp.join(f));
            run(&["-cert-file", &cert.to_string_lossy(), "-key-file", &key.to_string_lossy(), "first.test"]);
            remove(&cert);
            remove(&key);
        }
        let ca = read(&root).and_then(|pem| Some((certificate_in(&pem)?, letters(&pem))));
        let done = match &ca {
            Some((ca, _)) if trusted(ca, false) && trusted(ca, true) => return,
            Some((_, text)) => {
                info("Windows asks for permission to trust BHServe's certificates (once)…");
                as_administrator(&["trust".into(), text.clone()])
            }
            None => Err(format!("{} is not a certificate", root.display())),
        };
        let ca = ca.map(|(ca, _)| ca).unwrap_or_default();
        if trusted(&ca, false) && trusted(&ca, true) {
            return ok("mkcert CA installed (browsers + AV scanners will trust BHServe certs)");
        }
        let why = done.err().unwrap_or_else(|| NOT_KEPT.into());
        // For this user it goes without the administrator; Windows shows its own question.
        run(&["-install"]);
        if trusted(&ca, false) {
            warn(format!(
                "BHServe's certificates are not trusted by the whole computer: {why}. Browsers may accept them for your account; \
                 a security program that checks HTTPS will not"
            ));
        } else {
            self.not_done.push(format!(
                "HTTPS is set up, but Windows does not trust BHServe's certificates, so browsers will warn: {why}. \
                 Try again and say Yes to Windows' question"
            ));
        }
    }

    pub fn has_mkcert(&self) -> bool {
        Run::new(self.ctx).is_installed("mkcert")
    }
    /// The domain a new site or tool gets.
    pub fn domain(&self, name: &str) -> String {
        format!("{name}.{}", settings(&self.ctx.home).tld)
    }
}

/// Is there a line of ours for this name in Windows' hosts file?
fn has_name(name: &str) -> bool {
    windows_system().and_then(|s| read(s.join("drivers").join("etc").join("hosts"))).is_some_and(|text| is_mapped(&text, name))
}

/// The page of a new site, where it has none of its own.
fn first_page(folder: &Path) {
    if ["index.php", "index.html"].iter().any(|f| folder.join(f).exists()) {
        return;
    }
    if let Err(e) = std::fs::write(folder.join("index.php"), FIRST_PAGE) {
        warn(format!("the first page could not be written: {e}"));
    }
}

/// Our program for the administrator's tasks, after a question of Windows. What it prints can't be read here, only its code.
pub fn as_administrator(words: &[String]) -> Done {
    let program = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("bhserve-admin.exe");
    if !program.is_file() {
        return Err(format!("BHServe's program for administrator tasks is missing: {} — reinstall BHServe", program.display()));
    }
    // Names and certificates have none of these, so nothing has to be quoted.
    if words.iter().any(|w| w.is_empty() || w.contains(|c: char| c.is_whitespace() || c == '"')) {
        return Err("it was not done".into());
    }
    let (verb, file, words) = (wide("runas"), wide(&program), wide(words.join(" ")));
    // SAFETY: the texts end with a zero and live until the call is over; the handle is closed once.
    unsafe {
        // The question can be shown by a part of Windows that needs this.
        CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let mut how: SHELLEXECUTEINFOW = std::mem::zeroed();
        how.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        how.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_NO_CONSOLE;
        how.lpVerb = verb.as_ptr();
        how.lpFile = file.as_ptr();
        how.lpParameters = words.as_ptr();
        how.nShow = SW_HIDE;
        if ShellExecuteExW(&mut how) == 0 {
            let code = GetLastError();
            return Err(if code == ERROR_CANCELLED { DECLINED.into() } else { std::io::Error::from_raw_os_error(code as i32).to_string() });
        }
        if how.hProcess.is_null() {
            return Err("it could not be started".into());
        }
        let mut code = u32::MAX;
        WaitForSingleObject(how.hProcess, INFINITE);
        GetExitCodeProcess(how.hProcess, &mut code);
        CloseHandle(how.hProcess);
        if code == 0 { Ok(()) } else { Err(windows_reason(code as i32).into()) }
    }
}

/// The certificate in a pem file as it is in there, on one line.
fn letters(pem: &str) -> String {
    pem.lines().filter(|l| !l.starts_with("-----")).flat_map(str::split_whitespace).collect()
}
/// Is it among the authorities this user trusts, or the whole computer?
fn trusted(ca: &[u8], computer: bool) -> bool {
    let root = wide("Root");
    let whose = if computer { CERT_SYSTEM_STORE_LOCAL_MACHINE } else { CERT_SYSTEM_STORE_CURRENT_USER };
    let Ok(size) = u32::try_from(ca.len()) else { return false };
    // SAFETY: the text ends with a zero, the certificate has the size that is said, everything that was opened is closed.
    unsafe {
        let mine = CertCreateCertificateContext(X509_ASN_ENCODING, ca.as_ptr(), size);
        if mine.is_null() {
            return false;
        }
        let store = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, whose | CERT_STORE_READONLY_FLAG | CERT_STORE_OPEN_EXISTING_FLAG, root.as_ptr().cast());
        let mut there = false;
        if !store.is_null() {
            let found = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, mine.cast(), null_mut());
            there = !found.is_null();
            if there {
                CertFreeCertificateContext(found);
            }
            CertCloseStore(store, 0);
        }
        CertFreeCertificateContext(mine);
        there
    }
}
