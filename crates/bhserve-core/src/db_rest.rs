//! macOS: the fast dev database gives back its memory while nobody works with it.
//!
//! MariaDB keeps everything it has read until it ends: with the 2 GB of `db fast on`, a Mac has 3 GB less from the first big
//! test run on. So after ten quiet minutes its cache is made small, and big again as soon as there is work.
//!
//! This happens by itself, in the background of the app. Therefore it is careful: only the server at this computer's own
//! socket is asked, whatever ~/.my.cnf says, and only a size that `db fast on` or this file has set is ever changed.

use crate::db::{Computer, Local};
use crate::{files, unix, Ctx};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// In MB. Enough for the pages of a few sites; more work than that wakes it.
const SMALL: u64 = 256;
const QUIET: Duration = Duration::from_secs(10 * 60);
/// A test does not wait ten minutes. Only a build for development looks for it: a release never does.
fn quiet_time() -> Duration {
    let test = if cfg!(debug_assertions) { std::env::var("BHSERVE_TEST_QUIET").ok().and_then(|s| s.parse().ok()) } else { None };
    test.map_or(QUIET, Duration::from_secs)
}
/// Without the fast setting or a server it is looked for this often: two looks at files.
const NOT_THERE: Duration = Duration::from_secs(60);
/// A server that refuses our login writes it in its log every time; and one with a size of the user's own keeps it.
const NOT_OURS: Duration = Duration::from_secs(10 * 60);
/// Making the cache smaller is work too, and some versions do it after they have answered.
const SETTLES: Duration = Duration::from_secs(15);
const SOCKET: &str = "/tmp/mysql.sock";

/// When a program started, and how many milliseconds it has worked since. None: it does not run.
pub type Worked<'a> = &'a mut dyn FnMut(u32) -> Option<(u64, u64)>;

struct Server {
    pid: u32,
    started: u64,
    worked: u64,
    seen: Instant,
    /// What `db fast on` gave it, in MB.
    full: u64,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// With all its memory; for so long it had nothing to do.
    Full(Duration),
    Small { settles: Duration },
}

#[derive(Debug, PartialEq)]
enum Step {
    Stay(State),
    MakeSmall,
    MakeFull,
}

/// What follows when the server worked `worked` of the last `time`. More than 2 % of one processor core is work.
fn next(state: State, worked: Duration, time: Duration) -> Step {
    let busy = worked * 50 > time;
    match state {
        State::Full(_) if busy => Step::Stay(State::Full(Duration::ZERO)),
        State::Full(quiet) if quiet + time >= quiet_time() => Step::MakeSmall,
        State::Full(quiet) => Step::Stay(State::Full(quiet + time)),
        State::Small { settles } if settles > Duration::ZERO => Step::Stay(State::Small { settles: settles.saturating_sub(time) }),
        State::Small { .. } if busy => Step::MakeFull,
        small => Step::Stay(small),
    }
}

/// The size in the file of `db fast on`, in MB.
fn full_size(text: &str) -> Option<u64> {
    let line = text.lines().rev().find_map(|l| l.trim().strip_prefix("innodb_buffer_pool_size")?.trim_start().strip_prefix('='))?;
    line.trim().strip_suffix('M')?.parse().ok().filter(|mb| *mb > SMALL && *mb < 1024 * 1024)
}

/// Call [`DatabaseRest::look`] every few seconds.
pub struct DatabaseRest {
    ctx: Ctx,
    server: Option<Server>,
    not_before: Option<Instant>,
}

impl DatabaseRest {
    pub fn new(ctx: Ctx) -> DatabaseRest {
        DatabaseRest { ctx, server: None, not_before: None }
    }

    /// Is the cache small now?
    pub fn rests(&self) -> bool {
        self.server.as_ref().is_some_and(|s| matches!(s.state, State::Small { .. }))
    }

    pub fn look(&mut self, worked: Worked) {
        if let Some(s) = self.server.take() {
            self.server = self.watch(s, worked);
            return;
        }
        if self.not_before.is_some_and(|t| Instant::now() < t) {
            return;
        }
        match self.find(worked) {
            Ok(server) => self.server = Some(server),
            Err(wait) => self.not_before = Some(Instant::now() + wait),
        }
    }

    fn watch(&self, mut s: Server, worked: Worked) -> Option<Server> {
        // Another start time: the number belongs to another program now.
        let (_, now) = worked(s.pid).filter(|(started, _)| *started == s.started)?;
        let time = s.seen.elapsed();
        let step = next(s.state, Duration::from_millis(now.saturating_sub(s.worked)), time);
        s.seen = Instant::now();
        s.worked = now;
        s.state = match step {
            Step::Stay(state) => state,
            // A server that was changed by somebody else meanwhile is looked at from the beginning.
            Step::MakeSmall => {
                change(&self.ctx, s.full, SMALL)?;
                State::Small { settles: SETTLES }
            }
            Step::MakeFull => {
                change(&self.ctx, SMALL, s.full)?;
                State::Full(Duration::ZERO)
            }
        };
        Some(s)
    }

    /// Or how long to wait before it is looked for again.
    fn find(&self, worked: Worked) -> Result<Server, Duration> {
        let full = full_here().ok_or(NOT_THERE)?;
        let socket = socket().ok_or(NOT_THERE)?;
        self.ours(full, &socket, worked).ok_or(NOT_OURS)
    }

    fn ours(&self, full: u64, socket: &Path, worked: Worked) -> Option<Server> {
        let local = open(&self.ctx, socket)?;
        let size = local.cache_size()?;
        let state = match size {
            s if s == full * MB => State::Full(Duration::ZERO),
            // From the last time the app ran.
            s if s == SMALL * MB => State::Small { settles: Duration::ZERO },
            _ => return None,
        };
        let pid = local.pid()?;
        let (started, now) = worked(pid)?;
        Some(Server { pid, started, worked: now, seen: Instant::now(), full, state })
    }
}

const MB: u64 = 1024 * 1024;

fn full_here() -> Option<u64> {
    full_size(&files::text(unix::package_folder().join("etc/my.cnf.d/bhserve-fast.cnf"))?)
}

/// /tmp is open to everybody: a socket somebody else made there would get our login.
fn socket() -> Option<PathBuf> {
    let socket = unix::system_file(SOCKET);
    let of = std::fs::symlink_metadata(&socket).ok()?;
    // SAFETY: it only returns a number.
    (of.file_type().is_socket() && of.uid() == unsafe { libc::geteuid() }).then_some(socket)
}

fn open(ctx: &Ctx, socket: &Path) -> Option<Local> {
    let computer = Computer {
        mysql: unix::package_folder().join("bin/mysql").to_string_lossy().into_owned(),
        socket: socket.to_string_lossy().into_owned(),
        ..Computer::default()
    };
    Local::open(ctx, computer)
}

/// From one size to another, in MB. None: it had neither, or refused.
fn change(ctx: &Ctx, from: u64, to: u64) -> Option<()> {
    let local = open(ctx, &socket()?)?;
    match local.cache_size()? {
        s if s == to * MB => Some(()),
        s if s == from * MB => local.set_cache_size(to * MB).then_some(()),
        _ => None,
    }
}

/// The app ends, and nobody will be there to wake the database: give it all its memory back.
pub fn wake(ctx: &Ctx) {
    if let Some(full) = full_here() {
        let _ = change(ctx, SMALL, full);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(5);
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn rests_after_ten_quiet_minutes_only() {
        // A little work now and then (a page, a cron job) does not count; real work starts the ten minutes again.
        for i in 0..119 {
            let little = ms(if i % 7 == 0 { 99 } else { 0 });
            assert_eq!(next(State::Full(S * i), little, S), Step::Stay(State::Full(S * (i + 1))));
        }
        assert_eq!(next(State::Full(S * 119), ms(101), S), Step::Stay(State::Full(Duration::ZERO)));
        assert_eq!(next(State::Full(S * 119), ms(99), S), Step::MakeSmall);
    }

    #[test]
    fn work_wakes_it_but_not_its_own() {
        for left in 1..=3 {
            assert_eq!(next(State::Small { settles: S * left }, ms(4000), S), Step::Stay(State::Small { settles: S * (left - 1) }));
        }
        let state = State::Small { settles: Duration::ZERO };
        assert_eq!(next(state, ms(99), S), Step::Stay(state));
        assert_eq!(next(state, ms(101), S), Step::MakeFull);
        // The computer slept, or the app got no time: the same share counts.
        assert_eq!(next(state, ms(900), S * 10), Step::Stay(state));
        assert_eq!(next(state, ms(1100), S * 10), Step::MakeFull);
    }

    #[test]
    fn sizes() {
        assert_eq!(full_size("[mysqld]\ninnodb_buffer_pool_size        = 2048M\nmax_connections = 300\n"), Some(2048));
        for bad in ["", "innodb_buffer_pool_size = 256M", "innodb_buffer_pool_size = 2G", "#innodb_buffer_pool_size = 512M", "innodb_buffer_pool_size = -1M"] {
            assert_eq!(full_size(bad), None, "{bad}");
        }
    }
}
