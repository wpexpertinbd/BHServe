//! macOS: the fast dev database gives back its memory while nobody works with it.
//!
//! MariaDB keeps everything it has read until it ends: with the 2 GB of `db fast on`, a Mac has 3 GB less from the first big
//! test run on. So after ten quiet minutes its cache is made small, and big again as soon as there is work.
//!
//! This happens by itself, in the background of the app. Therefore it is careful: only Homebrew's own server at this
//! computer's own socket is asked, whatever ~/.my.cnf says, and only a size that `db fast on` or this file has set is ever
//! changed.

use crate::processes::{ask, everything, output_of, Listen};
use crate::{db, files, unix, Ctx};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

/// root's passwords as BHServe has saved them, or the user's own login without one, as Homebrew's MariaDB makes it.
struct Login {
    user: String,
    password: String,
}

struct Server {
    pid: u32,
    started: u64,
    worked: u64,
    seen: Instant,
    /// What `db fast on` gave it, in MB.
    full: u64,
    login: Login,
    state: State,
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
        if self.not_before.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let (server, wait) = match self.server.take() {
            Some(s) => self.watch(s, worked),
            None => match self.find(worked) {
                Ok(s) => (Some(s), None),
                Err(wait) => (None, Some(wait)),
            },
        };
        self.server = server;
        self.not_before = wait.map(|w| Instant::now() + w);
    }

    /// The app ends, and nobody will be there to wake the database: all its memory back. What does not work in time is
    /// done when the app runs again, or when the server starts the next time.
    pub fn wake(&mut self, worked: Worked, limit: Duration) {
        if let Some(s) = self.server.take().filter(|s| matches!(s.state, State::Small { .. })) {
            // A server that started since then has its size from its own settings.
            if worked(s.pid).is_some_and(|(started, _)| started == s.started) && change(&s, SMALL, s.full, limit) {
                self.forget();
            }
        }
    }

    fn watch(&self, mut s: Server, worked: Worked) -> (Option<Server>, Option<Duration>) {
        // Another start time: the number belongs to another program now.
        let Some((_, now)) = worked(s.pid).filter(|(started, _)| *started == s.started) else {
            return (None, None);
        };
        // `db fast off`, or another size there.
        if full_here() != Some(s.full) {
            if matches!(s.state, State::Small { .. }) && !change(&s, SMALL, s.full, LIMIT) {
                // root can have another password by now.
                if let Some((login, _)) = self.login() {
                    s.login = login;
                }
                return (Some(s), Some(NOT_THERE));
            }
            self.forget();
            return (None, Some(NOT_THERE));
        }
        let time = s.seen.elapsed();
        let step = next(s.state, Duration::from_millis(now.saturating_sub(s.worked)), time);
        (s.seen, s.worked) = (Instant::now(), now);
        match step {
            Step::Stay(state) => s.state = state,
            Step::MakeSmall => {
                s.state = State::Full(Duration::ZERO);
                // The note first: whatever happens then, the small size is known as ours.
                if !self.note(&s) || !change(&s, s.full, SMALL, LIMIT) {
                    // It may still do it, later than we wait: looked at from the beginning, for what it has then.
                    return (None, Some(NOT_THERE));
                }
                s.state = State::Small { settles: SETTLES };
            }
            Step::MakeFull => {
                if !change(&s, SMALL, s.full, LIMIT) {
                    // Somebody else gave it another size, or it has no time for us: once more in a minute, from the beginning.
                    return (None, Some(NOT_THERE));
                }
                self.forget();
                s.state = State::Full(Duration::ZERO);
            }
        }
        (Some(s), None)
    }

    /// Or how long to wait before it is looked for again.
    fn find(&self, worked: Worked) -> Result<Server, Duration> {
        let full = full_here().ok_or(NOT_THERE)?;
        socket().ok_or(NOT_THERE)?;
        self.ours(full, worked).ok_or(NOT_OURS)
    }

    /// The first login that may change the size, and what the server says to it.
    fn login(&self) -> Option<(Login, String)> {
        let root = |password| Login { user: "root".into(), password };
        let saved = [db::password_file(&self.ctx.home), db::other_password_file(&self.ctx.home)].map(|f| files::text(f).filter(|p| !p.is_empty()).map(root));
        let own = Login { user: output_of("id", &["-un"]).trim().into(), password: String::new() };
        let mut logins = std::iter::once(own).chain(saved.into_iter().flatten()).chain([root(String::new())]);
        // A server can let anybody in who then may do nothing (an anonymous user), or only look.
        let sql = "SELECT @@GLOBAL.innodb_buffer_pool_size, @@GLOBAL.pid_file, @@GLOBAL.datadir FROM mysql.user \
                   WHERE CONCAT(User,'@',Host)=CURRENT_USER() AND Super_priv='Y'";
        logins.find_map(|l| ask_server(&l, sql, LIMIT).filter(|said| !said.is_empty()).map(|said| (l, said)))
    }

    fn ours(&self, full: u64, worked: Worked) -> Option<Server> {
        let (login, said) = self.login()?;
        let mut said = said.trim_end_matches('\n').splitn(3, '\t');
        let (size, pid_file, folder) = (said.next()?.parse::<u64>().ok()?, said.next()?, said.next()?);
        if Path::new(folder) != data_folder() {
            return None;
        }
        let pid = files::text(data_folder().join(pid_file))?.trim().parse().ok().filter(|p| *p > 1)?;
        let (started, now) = worked(pid)?;
        let mut s = Server { pid, started, worked: now, seen: Instant::now(), full, login, state: State::Full(Duration::ZERO) };
        if size == full * MB {
            self.forget();
        } else if size == SMALL * MB && files::text(self.note_file()).is_some_and(|t| t == note(&s)) {
            // From the last time the app ran.
            s.state = State::Small { settles: Duration::ZERO };
        } else {
            return None;
        }
        Some(s)
    }

    /// Says that the small size is ours, and of which start of the server.
    fn note_file(&self) -> PathBuf {
        self.ctx.home.join("run/db-rest")
    }
    fn note(&self, s: &Server) -> bool {
        std::fs::write(self.note_file(), note(s)).is_ok()
    }
    fn forget(&self) {
        let _ = std::fs::remove_file(self.note_file());
    }
}

const MB: u64 = 1024 * 1024;
const LIMIT: Duration = Duration::from_secs(20);

fn note(s: &Server) -> String {
    format!("{} {}\n", s.pid, s.started)
}

fn full_here() -> Option<u64> {
    let folder = unix::package_folder().join("etc/my.cnf.d");
    // The second one is what a version before 1.7 called it.
    full_size(&["bhserve-fast.cnf", "dev-speed.cnf"].iter().find_map(|f| files::text(folder.join(f)))?)
}

/// Homebrew's MariaDB has its data here; any other server is not ours.
fn data_folder() -> PathBuf {
    unix::package_folder().join("var/mysql")
}

/// /tmp is open to everybody: a socket somebody else made there would get our login.
fn socket() -> Option<PathBuf> {
    let socket = unix::system_file(SOCKET);
    let of = std::fs::symlink_metadata(&socket).ok()?;
    // SAFETY: it only returns a number.
    (of.file_type().is_socket() && of.uid() == unsafe { libc::geteuid() }).then_some(socket)
}

/// What the server answers. No settings file and nothing of the environment: they can name another computer, and make the
/// client do more than it is asked.
fn ask_server(login: &Login, sql: &str, limit: Duration) -> Option<String> {
    let mut c = Command::new(unix::package_folder().join("bin/mysql"));
    // `--no-defaults` counts only as the first word.
    c.args(["--no-defaults", "--batch", "--raw", "--skip-column-names", "--connect-timeout=2", "--delimiter=//", "--host=localhost", "--protocol=socket"]);
    c.arg(format!("--socket={}", socket()?.display())).arg(format!("--user={}", login.user)).env_clear();
    if login.password.is_empty() { c.arg("--skip-password") } else { c.env("MYSQL_PWD", &login.password) };
    c.arg(format!("--execute={sql}")).stderr(Stdio::null());
    let (said, good) = ask(c, limit, Listen::ToEnd, everything);
    good.then_some(said)
}

/// From one size to another, in MB. Only when it has the first one still, and is the server with Homebrew's data: both in
/// the same breath as the change.
fn change(s: &Server, from: u64, to: u64, limit: Duration) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let folder: String = data_folder().as_os_str().as_bytes().iter().map(|b| format!("{b:02X}")).collect();
    let (from, to) = (from * MB, to * MB);
    let sql = format!(
        "IF @@GLOBAL.innodb_buffer_pool_size={from} AND CAST(TRIM(TRAILING '/' FROM @@GLOBAL.datadir) AS BINARY)=X'{folder}' THEN SET GLOBAL innodb_buffer_pool_size={to}; SELECT 'changed'; END IF//"
    );
    ask_server(&s.login, &sql, limit).is_some_and(|said| said.trim() == "changed")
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
