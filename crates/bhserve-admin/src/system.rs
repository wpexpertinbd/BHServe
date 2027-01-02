//! What the tasks on Linux and macOS use: whom they work for, the system's own programs, files of root.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LINUX: bool = cfg!(target_os = "linux");
const PATH: &str = if LINUX { "/usr/sbin:/usr/bin:/sbin:/bin" } else { "/usr/bin:/bin:/usr/sbin:/sbin" };

/// Why a task failed. What there is to say is already said.
#[derive(Debug, PartialEq)]
pub enum Failed {
    Said,
    /// This system does not let a normal user have ports below 1024.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    PortsRefused,
}
pub type Done = Result<(), Failed>;

/// Say why, and give up.
pub fn no<T>(why: impl AsRef<str>) -> Result<T, Failed> {
    error(why.as_ref());
    Err(Failed::Said)
}

pub fn ok(text: impl AsRef<str>) {
    println!("  \x1b[32m✓\x1b[0m {}", text.as_ref());
}
#[cfg(target_os = "linux")]
pub fn warn(text: impl AsRef<str>) {
    println!("  \x1b[33m!\x1b[0m {}", text.as_ref());
}
#[cfg(target_os = "linux")]
pub fn info(text: impl AsRef<str>) {
    println!("  \x1b[2m{}\x1b[0m", text.as_ref());
}
pub fn title(text: impl AsRef<str>) {
    println!("\n\x1b[1m{}\x1b[0m", text.as_ref());
}
pub fn error(text: &str) {
    println!("  \x1b[31m✗\x1b[0m {text}");
}

/// The person the work is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub uid: u32,
    pub gid: u32,
    pub name: String,
    pub group: String,
    pub home: PathBuf,
}

impl Who {
    /// `sudo` and `pkexec` say who called them, each in its own way, and don't let the caller say it. pkexec clears the
    /// environment, so where sudo's word is there, sudo was the last. With neither, root works for itself.
    pub fn find() -> Result<Who, String> {
        let said = |name: &str| std::env::var(name).ok();
        match said("SUDO_UID").or_else(|| said("PKEXEC_UID").filter(|_| LINUX)) {
            Some(uid) => Who::of(uid.parse().map_err(|_| "it is not clear for whom this is".to_string())?),
            None if LINUX => Who::of(0),
            // macOS' own password window says nothing: it is the person at the screen.
            None => {
                let at_the_screen = fs::metadata("/dev/console").map_or(0, |m| m.uid());
                Who::of(at_the_screen).and_then(|w| if w.uid < 500 { Err("nobody is logged in at this Mac".into()) } else { Ok(w) })
            }
        }
    }

    pub fn of(uid: u32) -> Result<Who, String> {
        // SAFETY: the answers are copied before anything else can ask, and there is one thread.
        let found = unsafe {
            let p = libc::getpwuid(uid);
            if p.is_null() {
                None
            } else {
                let text = |c: *const libc::c_char| std::ffi::CStr::from_ptr(c).to_str().map(str::to_string).ok();
                let (name, home, gid) = (text((*p).pw_name), text((*p).pw_dir), (*p).pw_gid);
                let g = libc::getgrgid(gid);
                let group = if g.is_null() { None } else { text((*g).gr_name) };
                name.zip(home).map(|(name, home)| Who { uid, gid, group: group.unwrap_or_else(|| name.clone()), name, home: home.into() })
            }
        };
        let who = found.ok_or_else(|| format!("this computer has no user number {uid}"))?;
        // Both go into files of the system. (ALL is everybody in sudo's.)
        let plain = |s: &str| !s.is_empty() && s != "ALL" && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        if !plain(&who.name) || !plain(&who.group) {
            return Err(format!("the user name {:?} can't be used for this", who.name));
        }
        let home = who.home.to_str().unwrap_or_default();
        if !home.starts_with('/') || home.chars().any(|c| c.is_control() || c.is_whitespace() || "\"'\\%$".contains(c)) {
            return Err(format!("the home folder {home:?} can't be used for this"));
        }
        Ok(who)
    }

    #[cfg(target_os = "linux")]
    pub fn is_root(&self) -> bool {
        self.uid == 0
    }
    /// BHServe's folder.
    pub fn bhserve(&self) -> PathBuf {
        self.home.join(".bhserve")
    }
    /// The groups the user is in.
    #[cfg(target_os = "linux")]
    fn groups(&self) -> Vec<libc::gid_t> {
        let Ok(name) = CString::new(self.name.as_str()) else { return vec![self.gid] };
        let mut groups = vec![self.gid; 256];
        let mut count = 256;
        // SAFETY: there is room for `count` numbers.
        let got = unsafe { libc::getgrouplist(name.as_ptr(), self.gid, groups.as_mut_ptr(), &mut count) };
        if got < 0 {
            return vec![self.gid];
        }
        groups.truncate(usize::try_from(count).unwrap_or(0));
        groups
    }
}

/// The system's own program: only from the folders of the system, whatever PATH says.
pub fn find(name: &str) -> Option<PathBuf> {
    PATH.split(':').map(|d| Path::new(d).join(name)).find(|p| is_program(p))
}
pub fn is_program(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}

/// Nothing of the caller's environment reaches it.
pub fn program(name: &str) -> Command {
    let mut c = Command::new(find(name).unwrap_or_else(|| Path::new("/usr/bin").join(name)));
    clean(&mut c);
    c
}
fn clean(c: &mut Command) {
    let (home, letters) = if LINUX { ("/root", "C.UTF-8") } else { ("/var/root", "en_US.UTF-8") };
    c.env_clear().env("PATH", PATH).env("HOME", home).env("LC_ALL", letters).current_dir("/").stdin(Stdio::null());
    if LINUX {
        c.env("DEBIAN_FRONTEND", "noninteractive");
    }
}

/// `name args`, shown as it goes.
#[cfg(target_os = "linux")]
pub fn shown(name: &str, args: &[&str]) -> bool {
    let _ = io::stdout().flush();
    program(name).args(args).status().is_ok_and(|s| s.success())
}
/// `name args`: what it said (both outputs) and whether it went well.
pub fn asked(name: &str, args: &[&str]) -> (String, bool) {
    said(program(name).args(args))
}
pub fn said(c: &mut Command) -> (String, bool) {
    match c.output() {
        Ok(o) => (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.success()),
        Err(e) => (e.to_string(), false),
    }
}
pub fn quiet(name: &str, args: &[&str]) -> bool {
    asked(name, args).1
}

/// A program that runs as the user from its first moment on, with nothing of root left.
#[cfg(target_os = "linux")]
pub fn as_user(who: &Who, program: impl AsRef<Path>) -> Command {
    let mut c = Command::new(program.as_ref());
    clean(&mut c);
    c.env("HOME", &who.home).env("USER", &who.name).env("LOGNAME", &who.name).env_remove("DEBIAN_FRONTEND");
    if !who.is_root() {
        become_user(&mut c, who, &[]);
    }
    c
}

/// Everything after this in the new program is the user's. `keep`: rights of root it keeps all the same (Linux).
pub fn become_user(c: &mut Command, who: &Who, keep: &'static [u32]) {
    let who = who.clone();
    #[cfg(target_os = "linux")]
    let groups = who.groups();
    // SAFETY: between fork and exec, in a program that has one thread then.
    unsafe {
        c.pre_exec(move || {
            #[cfg(target_os = "linux")]
            return become_now(&who, &groups, keep);
            #[cfg(target_os = "macos")]
            {
                let _ = keep;
                become_now(&who)
            }
        });
    }
}
fn good(r: libc::c_int) -> io::Result<()> {
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(target_os = "linux")]
fn become_now(who: &Who, groups: &[libc::gid_t], keep: &[u32]) -> io::Result<()> {
    // SAFETY: only system calls; the memory they read was made before.
    unsafe {
        if !keep.is_empty() {
            good(libc::prctl(libc::PR_SET_KEEPCAPS, 1, 0, 0, 0))?;
        }
        good(libc::setgroups(groups.len(), groups.as_ptr()))?;
        good(libc::setresgid(who.gid, who.gid, who.gid))?;
        good(libc::setresuid(who.uid, who.uid, who.uid))?;
        // Nothing leads back.
        if who.uid != 0 && (libc::setuid(0) == 0 || libc::geteuid() != who.uid) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    if keep.is_empty() { Ok(()) } else { capabilities(keep) }
}

/// macOS looks up the groups itself, by the user it is told here.
#[cfg(target_os = "macos")]
pub fn become_now(who: &Who) -> io::Result<()> {
    let name = CString::new(who.name.as_str())?;
    let group = libc::c_int::try_from(who.gid).map_err(io::Error::other)?;
    // SAFETY: only system calls; the name ends with a zero.
    unsafe {
        good(libc::initgroups(name.as_ptr(), group))?;
        good(libc::setgid(who.gid))?;
        good(libc::setuid(who.uid))?;
        if who.uid != 0 && (libc::setuid(0) == 0 || libc::geteuid() != who.uid) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[repr(C)]
struct CapHeader {
    version: u32,
    pid: i32,
}
#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}
/// Keep only these rights, also in the program that comes next.
#[cfg(target_os = "linux")]
fn capabilities(keep: &[u32]) -> io::Result<()> {
    let bits = keep.iter().fold(0u32, |all, c| all | 1 << c);
    let header = CapHeader { version: 0x2008_0522, pid: 0 };
    let data = [CapData { effective: bits, permitted: bits, inheritable: bits }, CapData { effective: 0, permitted: 0, inheritable: 0 }];
    // SAFETY: the two have the form the kernel's version 3 wants.
    good(unsafe { libc::syscall(libc::SYS_capset, &header, data.as_ptr()) } as libc::c_int)?;
    for c in keep {
        // SAFETY: numbers only.
        good(unsafe { libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_RAISE, libc::c_ulong::from(*c), 0, 0) })?;
    }
    Ok(())
}

/// One call at a time.
pub fn lock() -> Result<File, String> {
    use std::os::fd::AsRawFd;
    let path = if LINUX { "/run/bhserve-admin.lock" } else { "/var/run/bhserve-admin.lock" };
    let f = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(path).map_err(|e| format!("{path}: {e}"))?;
    // SAFETY: the file is open.
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(format!("{path}: {e}"));
        }
    }
    Ok(f)
}

/// All of it or nothing: what is written back later must not have lost its end. (A list against advertising in /etc/hosts
/// can have many megabytes.)
pub fn read(path: impl AsRef<Path>) -> Option<String> {
    const MOST: u64 = 256 << 20;
    let mut text = String::new();
    let size = File::open(path).ok()?.take(MOST + 1).read_to_string(&mut text).ok()?;
    (size as u64 <= MOST).then_some(text)
}

/// A file of the system: complete, or as it was. Its folder must be root's.
pub fn write(path: impl AsRef<Path>, text: &[u8], mode: u32) -> Result<(), Failed> {
    let path = path.as_ref();
    replace(path, text, mode).or_else(|e| no(format!("{} can't be written: {e}", path.display())))
}
pub fn replace(path: &Path, text: &[u8], mode: u32) -> io::Result<()> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err(io::ErrorKind::InvalidInput.into()) };
    fs::create_dir_all(folder)?;
    // Hidden, and with an ending no program looks for (sudo and systemd read whole folders).
    let new = folder.join(format!(".{}.bhserve-new", name.to_string_lossy()));
    let _ = fs::remove_file(&new);
    let done = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).mode(mode).open(&new)?;
        f.set_permissions(Permissions::from_mode(mode))?;
        f.write_all(text)?;
        f.sync_all()?;
        fs::rename(&new, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}
pub fn remove(path: impl AsRef<Path>) -> Result<(), Failed> {
    match fs::remove_file(path.as_ref()) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => no(format!("{} can't be deleted: {e}", path.as_ref().display())),
        _ => Ok(()),
    }
}

/// A folder only root can look into, gone at the end.
#[cfg(target_os = "linux")]
pub struct Private(pub PathBuf);
#[cfg(target_os = "linux")]
impl Private {
    pub fn new() -> Result<Private, Failed> {
        let mut name = *b"/var/tmp/bhserve-XXXXXX\0";
        // SAFETY: the text ends with a zero; mkdtemp makes a new folder for us alone.
        let made = unsafe { libc::mkdtemp(name.as_mut_ptr().cast()) };
        let text = name.split_last().and_then(|(_, n)| std::str::from_utf8(n).ok());
        match text {
            Some(t) if !made.is_null() => Ok(Private(t.into())),
            _ => no(format!("no folder for the download: {}", io::Error::last_os_error())),
        }
    }
    pub fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}
#[cfg(target_os = "linux")]
impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
pub fn installed(package: &str) -> bool {
    asked("dpkg-query", &["-W", "-f=${Status}\n", package]).0.lines().any(|l| l.ends_with(" ok installed"))
}

/// `ID=`, `VERSION_CODENAME=` …
#[cfg(target_os = "linux")]
pub fn os(field: &str) -> String {
    let all = read("/etc/os-release").unwrap_or_default();
    let value = all.lines().find_map(|l| l.strip_prefix(field)?.strip_prefix('=')).unwrap_or_default();
    value.trim_matches(['"', '\'']).chars().filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_as_a_whole() {
        let d = std::env::temp_dir().join(format!("bhserve-admin-files-{}", std::process::id()));
        let f = d.join("a/x.conf");
        replace(&f, b"one", 0o440).unwrap();
        replace(&f, b"two", 0o644).unwrap();
        assert_eq!((read(&f).as_deref(), fs::metadata(&f).unwrap().mode() & 0o777), (Some("two"), 0o644));
        // A link somebody put there is replaced, not followed.
        let other = d.join("other");
        fs::write(&other, "mine").unwrap();
        fs::remove_file(&f).unwrap();
        std::os::unix::fs::symlink(&other, &f).unwrap();
        replace(&f, b"three", 0o644).unwrap();
        assert_eq!((read(&f).as_deref(), read(&other).as_deref()), (Some("three"), Some("mine")));
        assert_eq!(fs::read_dir(d.join("a")).unwrap().count(), 1, "nothing is left over");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn programs_get_nothing_from_the_caller() {
        std::env::set_var("BHSERVE_TEST_EVIL", "1");
        let (all, good) = asked("env", &[]);
        assert!(good && !all.contains("EVIL") && all.contains(&format!("PATH={PATH}\n")), "{all}");
        assert_eq!(find("../../tmp/x"), None);
    }

    #[test]
    fn root_is_somebody_too() {
        let w = Who::of(0).unwrap();
        assert!(w.uid == 0 && w.name == "root" && w.bhserve().ends_with(".bhserve"));
        assert!(Who::of(4_000_000_000).is_err());
    }
}
