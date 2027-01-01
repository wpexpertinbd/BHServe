//! Live system usage (CPU, memory, system disk, battery) for the Dashboard cards and the tray menu.
//! One background thread samples every 2 s while somebody looks, else every 15 s; the page reads the latest sample,
//! never samples itself.

use serde::Serialize;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, System};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub percent: u8,
    /// "charging" | "discharging" | "full" | "plugged" (on AC, not charging) | "unknown"
    pub state: String,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub cpu: f32,
    pub cores: usize,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    pub battery: Option<Battery>,
    /// Bytes per second over the last sample, all interfaces except loopback.
    pub net_down: u64,
    pub net_up: u64,
    pub uptime: u64,
    /// false until the first full sample (CPU % needs two readings).
    pub ready: bool,
}

static LATEST: Mutex<Option<Metrics>> = Mutex::new(None);

pub fn latest() -> Metrics {
    LATEST.lock().ok().and_then(|m| m.clone()).unwrap_or_default()
}

const LOOKED_AT: Duration = Duration::from_secs(2);
const NOBODY_LOOKS: Duration = Duration::from_secs(15);
/// When the numbers were last shown to somebody: the open Dashboard, or the mouse at the tray icon.
static SEEN: Mutex<Option<Instant>> = Mutex::new(None);
static LOOKS: Condvar = Condvar::new();

/// Somebody looks at the numbers now. The sampler, when it was resting, takes a new one at once.
pub fn seen() {
    let Ok(mut s) = SEEN.lock() else { return };
    if watched(s.replace(Instant::now())) {
        return;
    }
    LOOKS.notify_all();
}
/// The Dashboard asks every 2 s: after three times without, it is closed.
fn watched(seen: Option<Instant>) -> bool {
    seen.is_some_and(|t| t.elapsed() < LOOKED_AT * 3)
}
/// Disk and battery change slowly, and to ask for them is most of the work: on a Mac all disks are asked, and `pmset` is a
/// program of its own. The tray menu on Linux does not tell when somebody looks, so they are never left out for long.
fn slow_due(taken: Option<Duration>, looked_at: bool) -> bool {
    taken.is_none_or(|t| t >= Duration::from_secs(if looked_at { 30 } else { 5 * 60 }))
}
/// Until the next sample is due.
fn rest() {
    let Ok(seen) = SEEN.lock() else { return std::thread::sleep(LOOKED_AT) };
    if watched(*seen) {
        drop(seen);
        return std::thread::sleep(LOOKED_AT);
    }
    drop(LOOKS.wait_timeout_while(seen, NOBODY_LOOKS, |s| !watched(*s)));
}

/// Starts the sampler. `on_sample` runs after every sample (the tray menu refresh).
pub fn start(on_sample: impl Fn(&Metrics) + Send + 'static) {
    std::thread::spawn(move || {
        // System::new() fails only on an unsupported OS: then the cards stay at "…".
        let Ok(mut sys) = System::new() else { return };
        sys.refresh_cpu_usage();
        let mut disks: Option<Disks> = None;
        let mut disk = (0u64, 0u64);
        let mut battery: Option<Battery> = None;
        let mut slow_at: Option<Instant> = None;
        let mut nets = Networks::new_with_refreshed_list().ok();
        let mut net_at = Instant::now();
        // The first one soon: until then there are no numbers at all.
        std::thread::sleep(LOOKED_AT);
        loop {
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let (mut down, mut up) = (0u64, 0u64);
            if let Some(n) = nets.as_mut() {
                n.refresh(true);
                let secs = net_at.elapsed().as_secs_f64().max(0.5);
                net_at = Instant::now();
                let (rx, tx) = n.iter().filter(|(name, _)| !name.to_string_lossy().starts_with("lo"))
                    .fold((0u64, 0u64), |(r, t), (_, d)| (r.saturating_add(d.received()), t.saturating_add(d.transmitted())));
                down = (rx as f64 / secs) as u64;
                up = (tx as f64 / secs) as u64;
            }
            if slow_due(slow_at.map(|t| t.elapsed()), SEEN.lock().is_ok_and(|s| watched(*s))) {
                slow_at = Some(Instant::now());
                match disks.as_mut() {
                    Some(d) => d.refresh(true),
                    None => disks = Disks::new_with_refreshed_list().ok(),
                }
                if let Some(d) = disks.as_ref() {
                    disk = system_disk(d);
                }
                battery = read_battery();
            }
            let total = sys.total_memory();
            let m = Metrics {
                cpu: sys.global_cpu_usage().clamp(0.0, 100.0),
                cores: sys.cpus().len(),
                mem_used: total.saturating_sub(sys.available_memory()),
                mem_total: total,
                disk_used: disk.0,
                disk_total: disk.1,
                battery: battery.clone(),
                net_down: down,
                net_up: up,
                uptime: System::uptime().unwrap_or(0),
                ready: true,
            };
            if let Ok(mut l) = LATEST.lock() {
                *l = Some(m.clone());
            }
            on_sample(&m);
            rest();
        }
    });
}

/// (used, total) bytes of the system volume: "/" on macOS/Linux, the Windows drive on Windows.
fn system_disk(disks: &Disks) -> (u64, u64) {
    #[cfg(windows)]
    let want = std::path::PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())));
    #[cfg(not(windows))]
    let want = std::path::PathBuf::from("/");
    disks
        .iter()
        .find(|d| d.mount_point() == want)
        .map(|d| (d.total_space().saturating_sub(d.available_space()), d.total_space()))
        .unwrap_or((0, 0))
}

#[cfg(target_os = "macos")]
fn read_battery() -> Option<Battery> {
    let out = std::process::Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().ok()?;
    parse_pmset(&String::from_utf8_lossy(&out.stdout))
}

/// `pmset -g batt`: "... -InternalBattery-0 (id=…)\t85%; charging; 1:02 remaining present: true"
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_pmset(text: &str) -> Option<Battery> {
    let line = text.lines().find(|l| l.contains("InternalBattery"))?;
    let tab = line.split('\t').nth(1)?;
    let mut parts = tab.split(';').map(str::trim);
    let percent: u8 = parts.next()?.trim_end_matches('%').parse().ok()?;
    let state = match parts.next().unwrap_or("") {
        "charging" => "charging",
        "discharging" => "discharging",
        "charged" => "full",
        "AC attached" | "finishing charge" => "plugged",
        _ => "unknown",
    };
    Some(Battery { percent: percent.min(100), state: state.into() })
}

#[cfg(target_os = "linux")]
fn read_battery() -> Option<Battery> {
    for e in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let Ok(cap) = std::fs::read_to_string(p.join("capacity")) else { continue };
        let Ok(percent) = cap.trim().parse::<u8>() else { continue };
        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        let state = match status.trim() {
            "Charging" => "charging",
            "Discharging" => "discharging",
            "Full" => "full",
            "Not charging" => "plugged",
            _ => "unknown",
        };
        return Some(Battery { percent: percent.min(100), state: state.into() });
    }
    None
}

#[cfg(windows)]
fn read_battery() -> Option<Battery> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return None;
    }
    // BatteryFlag 128 = no system battery, 255 = unknown; percent 255 = unknown.
    if st.BatteryFlag == 128 || st.BatteryFlag == 255 || st.BatteryLifePercent > 100 {
        return None;
    }
    let state = if st.BatteryFlag & 8 != 0 {
        "charging"
    } else if st.ACLineStatus == 1 {
        if st.BatteryLifePercent >= 100 { "full" } else { "plugged" }
    } else {
        "discharging"
    };
    Some(Battery { percent: st.BatteryLifePercent, state: state.into() })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn read_battery() -> Option<Battery> {
    None
}

/// "9.1 GB" with one decimal under 100 GB, none above (memory uses GiB like the OS does).
pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1_073_741_824.0;
    if g >= 100.0 { format!("{g:.0} GB") } else { format!("{g:.1} GB") }
}

pub fn pct(used: u64, total: u64) -> u64 {
    if total == 0 { 0 } else { (used as f64 / total as f64 * 100.0).round() as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmset_lines() {
        let t = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=123)\t85%; charging; 1:02 remaining present: true\n";
        let b = parse_pmset(t).unwrap();
        assert_eq!((b.percent, b.state.as_str()), (85, "charging"));
        let t = " -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true";
        assert_eq!(parse_pmset(t).unwrap().state, "full");
        let t = " -InternalBattery-0 (id=1)\t80%; AC attached; not charging present: true";
        assert_eq!(parse_pmset(t).unwrap().state, "plugged");
        assert!(parse_pmset("Now drawing from 'AC Power'\n").is_none());
    }

    #[test]
    fn disk_and_battery_are_rarely_asked_for() {
        let s = |s| Some(Duration::from_secs(s));
        assert!(slow_due(None, false) && slow_due(None, true));
        assert!(!slow_due(s(29), true) && slow_due(s(30), true));
        assert!(!slow_due(s(299), false) && slow_due(s(300), false));
    }

    #[test]
    fn sizes() {
        assert_eq!(gb(9_771_000_000), "9.1 GB");
        assert_eq!(gb(500 * 1_073_741_824), "500 GB");
        assert_eq!(pct(1, 4), 25);
        assert_eq!(pct(1, 0), 0);
    }
}
