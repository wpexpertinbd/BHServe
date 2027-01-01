//! macOS: looks every few seconds whether the fast dev database has work; see bhserve-core's `db_rest.rs`.

use bhserve_core::{Ctx, DatabaseRest};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

static REST: Mutex<Option<DatabaseRest>> = Mutex::new(None);
static QUITS: AtomicBool = AtomicBool::new(false);

pub fn start() {
    // Without a thread to spare the database simply keeps its memory.
    let _ = std::thread::Builder::new().spawn(|| {
        let (Some(ctx), Ok(mut sys)) = (Ctx::detect(), System::new()) else { return };
        if let Ok(mut r) = REST.lock() {
            *r = Some(DatabaseRest::new(ctx));
        }
        while !QUITS.load(SeqCst) {
            if let Some(rest) = REST.lock().ok().as_mut().and_then(|r| r.as_mut()) {
                rest.look(&mut |pid| worked(&mut sys, pid));
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// When it started, and how many milliseconds it has worked since.
fn worked(sys: &mut System, pid: u32) -> Option<(u64, u64)> {
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_cpu());
    sys.process(pid).map(|p| (p.start_time(), p.accumulated_cpu_time()))
}

/// Nobody is left to wake it. Quitting does not wait long for a database that does not answer: what is left then is done
/// when the app runs again.
pub fn on_exit() {
    QUITS.store(true, SeqCst);
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        if let Ok(mut r) = REST.try_lock() {
            if let (Some(rest), Ok(mut sys)) = (r.as_mut(), System::new()) {
                rest.wake(&mut |pid| worked(&mut sys, pid), Duration::from_secs(1));
            }
            return;
        }
        // It is being changed at this very moment.
        if Instant::now() > until {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_work() {
        let mut sys = System::new().unwrap();
        let me = std::process::id();
        let (started, before) = worked(&mut sys, me).unwrap();
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(400) {
            std::hint::black_box(0);
        }
        let (still, after) = worked(&mut sys, me).unwrap();
        assert!(started == still && (300..5000).contains(&(after - before)), "{before} {after}");
        assert!(worked(&mut sys, 0x7fff_fff0).is_none());
    }

    /// With a MariaDB of its own: macos/tests/db-rest.sh. Every line says whether it rests now.
    #[test]
    #[ignore = "needs the server of macos/tests/db-rest.sh"]
    fn with_a_server() {
        // A build for release does not know the test's folder, and would take the user's own server.
        assert!(cfg!(debug_assertions) && std::env::var_os("BHSERVE_TEST_PREFIX").is_some(), "never with the user's own server");
        let mut sys = System::new().unwrap();
        let mut rest = DatabaseRest::new(Ctx::detect().unwrap());
        for _ in 0..std::env::var("BHSERVE_TEST_LOOKS").unwrap().parse().unwrap() {
            rest.look(&mut |pid| worked(&mut sys, pid));
            println!("rests={}", rest.rests());
            std::thread::sleep(Duration::from_secs(1));
        }
        if std::env::var_os("BHSERVE_TEST_WAKE").is_some() {
            rest.wake(&mut |pid| worked(&mut sys, pid), Duration::from_secs(5));
        }
    }
}
