//! Programs on Windows: which run, which are ours, starting and ending them.
//!
//! A program is ours when its file lies in one of our program folders. An app of the user (started with his own command)
//! is ours when it began at the moment its run file was written.

use crate::win_rules::{find_program, is_under, started_with};
use crate::{files, Ctx};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, SetHandleInformation, FILETIME, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle we opened, closed once.
        unsafe { CloseHandle(self.0) };
    }
}
/// A process that still runs.
fn open(pid: u32, more: u32) -> Option<Handle> {
    // SAFETY: plain values; the result is checked.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | more, 0, pid) };
    let h = (!h.is_null()).then(|| Handle(h))?;
    let mut code = 0;
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: a valid handle and a place for the answer.
    (unsafe { GetExitCodeProcess(h.0, &mut code) } != 0 && code == STILL_ACTIVE).then_some(h)
}
fn program_of(pid: u32) -> Option<String> {
    let h = open(pid, 0)?;
    let mut buf = vec![0u16; 4096];
    let mut n = buf.len() as u32;
    // SAFETY: `n` is the size of `buf`.
    let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) } != 0;
    ok.then(|| String::from_utf16_lossy(buf.get(..n as usize).unwrap_or_default()))
}
/// In seconds since 1970.
fn start_of(pid: u32) -> Option<f64> {
    let h = open(pid, 0)?;
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut start, mut a, mut b, mut c) = (zero, zero, zero, zero);
    // SAFETY: a valid handle and four places for the answers.
    let ok = unsafe { GetProcessTimes(h.0, &mut start, &mut a, &mut b, &mut c) } != 0;
    let ticks = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    ok.then_some(ticks as f64 / 1e7 - 11_644_473_600.0)
}

pub struct Process {
    /// Small letters, with .exe.
    pub name: String,
    pub pid: u32,
    parent: u32,
}
pub fn process_list() -> Vec<Process> {
    let mut v = Vec::new();
    // SAFETY: plain values; the result is checked.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return v;
    }
    let snap = Handle(snap);
    // SAFETY: a structure of plain numbers, for which zero is valid.
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: a valid snapshot and an entry with its size set.
    let mut more = unsafe { Process32FirstW(snap.0, &mut e) } != 0;
    while more {
        let name: Vec<u16> = e.szExeFile.iter().copied().take_while(|c| *c != 0).collect();
        v.push(Process { name: String::from_utf16_lossy(&name).to_lowercase(), pid: e.th32ProcessID, parent: e.th32ParentProcessID });
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.0, &mut e) } != 0;
    }
    v
}

/// End these and everything they started, all at the same moment, and give them a second to go. `still` is asked while the
/// number can't go to another program any more.
pub fn end_group(pids: &[u32], still: &dyn Fn(u32) -> bool) {
    let all = process_list();
    let rights = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let mut tree: Vec<(u32, Handle)> = pids.iter().filter_map(|p| Some((*p, open(*p, rights)?))).filter(|(p, _)| still(*p)).collect();
    let mut next = 0;
    while let Some(parent) = tree.get(next).map(|(p, _)| *p) {
        next += 1;
        add_children(&all, parent, rights, &mut tree);
    }
    for (_, h) in &tree {
        // SAFETY: a valid handle with the right to end the process.
        unsafe { TerminateProcess(h.0, 1) };
    }
    let until = Instant::now() + Duration::from_secs(1);
    for (_, h) in &tree {
        let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
        // SAFETY: a valid handle with the right to wait for the process.
        unsafe { WaitForSingleObject(h.0, left) };
    }
}
/// One that began before its "parent" got the number of an earlier program.
fn add_children(all: &[Process], parent: u32, rights: u32, tree: &mut Vec<(u32, Handle)>) {
    let born = start_of(parent);
    for p in all.iter().filter(|p| p.parent == parent && p.pid != 0) {
        if tree.iter().all(|(t, _)| *t != p.pid) && start_of(p.pid) >= born {
            tree.extend(open(p.pid, rights).map(|h| (p.pid, h)));
        }
    }
}

/// End a program with everything it started, and wait until it is gone. `still` is asked once more while the number can't
/// go to another program any more.
fn end(pid: u32, still: impl Fn(u32) -> bool) -> bool {
    let rights = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let Some(first) = open(pid, rights) else { return open(pid, 0).is_none() };
    if !still(pid) {
        return true;
    }
    // Its children, theirs, and so on.
    let all = process_list();
    let mut tree = vec![(pid, first)];
    let mut next = 0;
    while let Some(parent) = tree.get(next).map(|(p, _)| *p) {
        next += 1;
        add_children(&all, parent, rights, &mut tree);
    }
    for (_, h) in &tree {
        // SAFETY: a valid handle with the right to end the process.
        unsafe { TerminateProcess(h.0, 1) };
    }
    let until = Instant::now() + Duration::from_secs(5);
    tree.iter().fold(true, |good, (_, h)| {
        let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
        // SAFETY: a valid handle with the right to wait for the process.
        good & (unsafe { WaitForSingleObject(h.0, left) } == WAIT_OBJECT_0)
    })
}

pub fn port_open(port: i64) -> bool {
    u16::try_from(port).ok().filter(|p| *p > 0).is_some_and(|p| {
        TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(400)).is_ok()
    })
}
/// The program that gets a connection to 127.0.0.1 on this port. None: Windows does not say.
pub fn port_owner(port: i64) -> Option<u32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
    const IPV4: u32 = 2;
    let port = u16::try_from(port).ok()?;
    let mut size: u32 = 0;
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..5 {
        // It can have grown since it was asked for its size.
        table = vec![0; (size as usize / 4) + 64];
        size = u32::try_from(table.len() * 4).ok()?;
        // SAFETY: the buffer is as long as `size` says, and aligned for the numbers the table is made of.
        match unsafe { GetExtendedTcpTable(table.as_mut_ptr().cast(), &mut size, 0, IPV4, TCP_TABLE_OWNER_PID_LISTENER, 0) } {
            0 => break,
            _ => table.clear(),
        }
    }
    let count = *table.first()? as usize;
    let rows = || table.get(1..).unwrap_or_default().as_chunks::<6>().0.iter().take(count);
    // State, address, port (both as on the network), the other side's two, the program.
    let at = |address: u32| rows().find_map(|[_, a, p, _, _, pid]| (*a == address && u16::from_be(*p as u16) == port).then_some(*pid));
    at(u32::from_ne_bytes([127, 0, 0, 1])).or_else(|| at(0))
}
pub fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ── this computer ───────────────────────────────────────────────────────────

/// BHServe's folder, and where its own programs are: the user's downloads, then the ones that came with the app.
pub struct Machine {
    pub home: PathBuf,
    pub bins: Vec<PathBuf>,
}

impl Machine {
    pub fn new(ctx: &Ctx) -> Machine {
        let mut bins = vec![ctx.home.join("bin")];
        bins.extend(std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("bin"))));
        Machine { home: ctx.home.clone(), bins }
    }
    pub fn find(&self, tool: &str, program: &str) -> Option<PathBuf> {
        self.bins.iter().find_map(|b| find_program(&b.join(tool), program))
    }
    /// Is this our copy of the tool? Somebody else's nginx is never ours. The folder can be a link to another place:
    /// Windows then tells where the program really is.
    pub fn ours(&self, pid: u32, tool: &str) -> bool {
        let Some(path) = program_of(pid) else { return false };
        self.bins.iter().map(|b| b.join(tool)).any(|dir| {
            is_under(&path, &dir.to_string_lossy()) || dir.canonicalize().is_ok_and(|d| is_under(&path, &d.to_string_lossy()))
        })
    }
    /// Is it one of BHServe's own programs (not one of the user's, in whatever folder)?
    pub fn any_of_ours(&self, pid: u32) -> bool {
        let Some(path) = program_of(pid) else { return false };
        self.bins.iter().any(|d| is_under(&path, &d.to_string_lossy()) || d.canonicalize().is_ok_and(|d| is_under(&path, &d.to_string_lossy())))
    }
    /// The app of the user, or the tunnel, a run file was written for.
    pub fn started_by(&self, file: &str) -> Option<u32> {
        let kind = ["nodesite-", "pysite-"].iter().any(|k| file.starts_with(k)) && file.ends_with(".json");
        if kind { self.app(file) } else if file.starts_with("tunnel-") && file.ends_with(".pid") { self.started(file, |t| t.trim().parse().ok()) } else { None }
    }
    pub fn ours_in(&self, all: &[Process], tool: &str, programs: &[&str]) -> Vec<u32> {
        all.iter().filter(|p| programs.contains(&p.name.as_str()) && self.ours(p.pid, tool)).map(|p| p.pid).collect()
    }
    /// Our running copies of a tool, asked now.
    pub fn running(&self, tool: &str, programs: &[&str]) -> Vec<u32> {
        self.ours_in(&process_list(), tool, programs)
    }
    /// Is it ours that answers on this port? One of ours can run while another program has the port. When Windows does not
    /// say who has it, it does not count as ours: what follows can change databases.
    pub fn has_port(&self, port: i64, tool: &str, programs: &[&str]) -> bool {
        port_open(port) && port_owner(port).is_some_and(|p| self.running(tool, programs).contains(&p))
    }
    /// End every running copy of ours. False: one of them is still there.
    pub fn end_all(&self, tool: &str, programs: &[&str]) -> bool {
        // Again: a server can start a new worker while its old ones are ended.
        for _ in 0..3 {
            let found = self.running(tool, programs);
            if found.is_empty() {
                return true;
            }
            for pid in found {
                end(pid, |p| self.ours(p, tool));
            }
        }
        wait_for(Duration::from_secs(2), || self.running(tool, programs).is_empty())
    }

    // ── run files ───────────────────────────────────────────────────────────

    pub fn run_file(&self, name: &str) -> PathBuf {
        self.home.join("run").join(name)
    }
    /// The process a run file was written for, if it still runs.
    pub fn started(&self, file: &str, number: fn(&str) -> Option<u32>) -> Option<u32> {
        let file = self.run_file(file);
        let written = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
        let written = written.duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
        let pid = files::text(&file).and_then(|t| number(t.trim_start_matches('\u{feff}')))?;
        start_of(pid).is_some_and(|s| started_with(s, written)).then_some(pid)
    }
    pub fn app(&self, file: &str) -> Option<u32> {
        self.started(file, |t| serde_json::from_str::<Value>(t).ok()?.get("pid")?.as_u64()?.try_into().ok())
    }
    /// End the app of a run file. False: it is still there, and so is its run file.
    pub fn end_app(&self, file: &str, number: fn(&str) -> Option<u32>) -> bool {
        if let Some(pid) = self.started(file, number) {
            if !end(pid, |_| self.started(file, number) == Some(pid)) {
                return false;
            }
        }
        remove(&self.run_file(file));
        true
    }
}

/// The app reads these files every few seconds; one it has open can't be deleted for a moment.
pub fn remove(file: &Path) {
    for _ in 0..10 {
        match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(40)),
            _ => return,
        }
    }
}

// ── starting ────────────────────────────────────────────────────────────────

/// Once, before the first program is started. Whatever we start takes these over:
/// - No message boxes: a server without a window that can't start belongs in the log, not on the user's screen.
/// - Not our own output: Windows hands every open pipe on, and the app waits for ours until the last program closes it.
pub fn prepare() {
    // SAFETY: plain values; a handle that is not there is refused.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0);
        }
    }
}

/// A program without a window, in its own folder, connected to nothing.
pub fn quiet(program: &Path) -> Command {
    let mut c = Command::new(program);
    if let Some(dir) = program.parent().filter(|d| !d.as_os_str().is_empty()) {
        c.current_dir(dir);
    }
    c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

pub struct Said {
    pub good: bool,
    pub out: String,
    pub err: String,
}
impl Said {
    /// Both: where a program puts its reasons differs.
    pub fn text(&self) -> String {
        format!("{}{}", self.out, self.err).trim().into()
    }
}

/// Run a program to its end, with this as its input, and collect what it says. One that is not done in time is ended.
pub fn ask(mut c: Command, input: &str, limit: Duration) -> Said {
    if !input.is_empty() {
        c.stdin(Stdio::piped());
    }
    let mut child = match c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => return Said { good: false, out: String::new(), err: e.to_string() },
    };
    if let Some(mut pipe) = child.stdin.take() {
        let input = input.to_string();
        // A refused login ends the client before it reads: its own message says why, not our broken pipe.
        std::thread::spawn(move || pipe.write_all(input.as_bytes()));
    }
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let listen = |pipe: Option<Box<dyn Read + Send>>| {
        let heard = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut pipe) = pipe {
            let (heard, done) = (heard.clone(), done.clone());
            std::thread::spawn(move || {
                let mut part = [0; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut part) {
                    heard.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(part.get(..n).unwrap_or_default());
                }
                drop(done);
            });
        }
        heard
    };
    let out = listen(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = listen(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    drop(done);
    let good = wait(&mut child, limit);
    // Not for ever: a server the program left running can still hold its pipes (pg_ctl does).
    let _ = ended.recv_timeout(Duration::from_secs(3));
    let text = |heard: Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&heard.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    let (out, mut err) = (text(out), text(err));
    if good.is_none() {
        err.push_str(&format!("\nit did not finish within {} seconds and was stopped", limit.as_secs()));
    }
    Said { good: good == Some(true), out, err }
}
/// None: it had to be ended.
fn wait(child: &mut Child, limit: Duration) -> Option<bool> {
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(15)),
            _ => break,
        }
    }
    let pid = child.id();
    end(pid, |_| true); // our own child: its number is taken while we hold it
    let _ = child.wait();
    None
}

/// Seconds since the program's file was changed, for "is this log about the start just now?"
pub fn age(file: &Path) -> Option<Duration> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok().map(|t| SystemTime::now().duration_since(t).unwrap_or_default())
}
