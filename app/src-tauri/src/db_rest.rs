//! macOS: looks every few seconds whether the fast dev database has work; see bhserve-core's `db_rest.rs`.

use bhserve_core::{Ctx, DatabaseRest};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

static RESTS: AtomicBool = AtomicBool::new(false);

pub fn start() {
    std::thread::spawn(|| {
        let (Some(ctx), Ok(mut sys)) = (Ctx::detect(), System::new()) else { return };
        let mut rest = DatabaseRest::new(ctx);
        loop {
            rest.look(&mut |pid| worked(&mut sys, pid));
            RESTS.store(rest.rests(), SeqCst);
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

/// Nobody is left to wake it. Quitting does not wait long for a database that does not answer.
pub fn on_exit() {
    if !RESTS.load(SeqCst) {
        return;
    }
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(ctx) = Ctx::detect() {
            bhserve_core::wake_database(&ctx);
        }
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(Duration::from_secs(2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_work() {
        let mut sys = System::new().unwrap();
        let me = std::process::id();
        let (started, before) = worked(&mut sys, me).unwrap();
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_millis(400) {
            std::hint::black_box(0);
        }
        let (still, after) = worked(&mut sys, me).unwrap();
        assert!(started == still && (300..5000).contains(&(after - before)), "{before} {after}");
        assert!(worked(&mut sys, 0x7fff_fff0).is_none());
    }

    /// With a MariaDB of its own: macos/tests/db-rest.sh. Every line says the size in MB it has now.
    #[test]
    #[ignore = "needs the server of macos/tests/db-rest.sh"]
    fn with_a_server() {
        assert!(std::env::var_os("BHSERVE_TEST_PREFIX").is_some(), "never with the user's own server");
        let mut sys = System::new().unwrap();
        let mut rest = DatabaseRest::new(Ctx::detect().unwrap());
        for _ in 0..std::env::var("BHSERVE_TEST_LOOKS").unwrap().parse().unwrap() {
            rest.look(&mut |pid| worked(&mut sys, pid));
            println!("rests={}", rest.rests());
            std::thread::sleep(Duration::from_secs(1));
        }
        if std::env::var_os("BHSERVE_TEST_WAKE").is_some() {
            bhserve_core::wake_database(&Ctx::detect().unwrap());
        }
    }
}
