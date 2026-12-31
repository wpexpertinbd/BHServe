//! What only macOS needs in the commands of `commands.rs`: ports 80 and 443, which macOS passes on to the nginx of the
//! user, and the names of the sites. Both are set up once by a task of `bhserve-admin` (`admin.rs`), with one question;
//! nginx and dnsmasq themselves always run as the user.

use crate::admin::{task, Not, Task};
use crate::change::Change;
use crate::half::nginx_complaint;
use crate::commands::{until, user_id, Work};
use crate::processes::{succeeds, system, Processes};
use crate::programs::{Done, Failed};
use crate::sites::write;
use crate::unix::{system_file, SUDOERS};
use crate::{files, settings};
use bhserve_admin::{ports, tasks};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");
const LABEL: &str = "com.biswashost.bhserve.dns";
/// Up to 1.7.22 dnsmasq ran as root: BHServe's own daemon, and the one of `sudo brew services`.
const OLD_DAEMONS: [&str; 2] = ["/Library/LaunchDaemons/com.biswashost.bhserve.dnsmasq.plist", "/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist"];

/// Is this a command of this file, here?
pub fn known(words: &[&str]) -> bool {
    MAC && matches!(words, ["dns"] | ["helper"] | ["helper", "status" | "install" | "uninstall"])
}

impl Work<'_> {
    pub fn mac(&mut self, words: &[&str]) -> Done {
        match words {
            ["dns"] => self.dns_start(),
            ["helper", "install"] => self.ports_set_up(),
            ["helper", "uninstall"] => self.ports_taken_away(),
            _ => {
                let there = self.state.ports_ready() || system_file(SUDOERS).is_file();
                if there { self.run.report.ok("privileged helper: installed") } else { self.run.report.info("privileged helper: not installed") }
                Ok(())
            }
        }
    }

    // ── one question ────────────────────────────────────────────────────────

    /// What "start all" needs the administrator for, before it starts. Each of the two is asked for once per command.
    pub fn mac_allow(&mut self, nginx: bool, dns: bool) {
        let nginx = nginx && self.permit.ports.is_none() && self.state.needs_root_ports() && self.may_change_nginx();
        let dns = dns && self.permit.dns.is_none() && self.dns_missing();
        let mut all: Vec<Task> = Vec::new();
        if nginx {
            all.push(self.ports_task());
        }
        if dns {
            all.push(task(&["dns", "on", &self.tld()]));
        }
        let mut good = self.ask_each(&all, true).into_iter();
        if nginx {
            self.permit.ports = Some(if good.next() == Some(true) { Ok(()) } else { Err(Not::Failed) });
        }
        if dns {
            self.permit.dns = good.next();
        }
    }
    fn ports_task(&self) -> Task {
        let port = |key, usual| settings::port(&self.state.config, key, usual).to_string();
        task(&["ports", "on", &port("http_port", 80), &port("https_port", 443)])
    }

    // ── nginx ───────────────────────────────────────────────────────────────

    /// Up to 2.0.2 nginx was root's, and still is after an update of such a version.
    fn nginx_of_root(&self) -> bool {
        succeeds("pgrep", &["-U", "0", "-f", &format!("nginx: master.*{}/nginx/nginx.conf", self.run.home_text)])
    }
    /// Settings that got broken don't disturb an nginx that runs, but a new one would not start with them.
    fn may_change_nginx(&mut self) -> bool {
        let Some(why) = nginx_complaint(&self.ctx.home, &self.run.computer.nginx).filter(|_| self.nginx_of_root()) else { return true };
        self.run.report.no(why);
        self.run.report.warn("a site's nginx config has an error — fix it first; until then nginx runs on as it is");
        self.permit.ports = Some(Err(Not::Failed));
        false
    }

    /// Ports 80 and 443 lead to nginx, or it was said why not.
    pub fn mac_ports(&mut self) -> Done {
        if !self.state.needs_root_ports() {
            return Ok(());
        }
        self.mac_allow(true, false);
        match self.permit.ports {
            Some(Ok(())) if !self.state.needs_root_ports() => Ok(()),
            Some(Ok(())) => self.run.refuse("macOS does not pass the ports on to nginx — try again: bhserve helper install"),
            _ => Err(Failed),
        }
    }

    /// One of root is ended by the same task that passes the ports on (`mac_stop_root`).
    pub fn mac_may_start_again(&mut self) -> bool {
        self.nginx_of_root() || self.mac_ports().is_ok()
    }

    /// The sites moved to ports the user may open anyway. Another program that opens 80 now would get no visitors, as long
    /// as macOS passes that port on to us. (Only at a restart, which comes after every change of the ports.)
    pub fn mac_ports_unused(&mut self) {
        let low = |key, usual| settings::port(&self.state.config, key, usual) < 1024;
        if low("http_port", 80) || low("https_port", 443) || !system_file(ports::RULES).exists() {
            return;
        }
        if self.ask_each(&[task(&["ports", "off"])], false) == [true] {
            self.run.report.ok("macOS no longer passes the old ports on to nginx");
        } else {
            self.run.report.warn("macOS still passes the old ports on to nginx, so no other program can use them — to free them: bhserve helper uninstall");
        }
    }

    /// None: it is the user's own, or none runs. The ports may be others by now, which the user may open: it is still root's.
    pub fn mac_stop_root(&mut self) -> Option<Done> {
        if !self.nginx_of_root() {
            return None;
        }
        // Both end it. Before a new start only one of them leaves nothing to ask for.
        let done = if self.permit.again && self.state.needs_root_ports() { self.mac_ports().is_ok() } else { self.ask_each(&[task(&["ports", "off"])], false) == [true] };
        Some(if done {
            self.run.report.ok("nginx stopped");
            Ok(())
        } else {
            self.run.refuse("nginx still runs as the administrator, and only the administrator can stop it")
        })
    }

    fn ports_set_up(&mut self) -> Done {
        let runs = self.state.is_running_now("nginx");
        if self.state.needs_root_ports() {
            if self.mac_ports().is_err() {
                return self.run.refuse("nothing was changed — see the reason above");
            }
        } else if system_file(SUDOERS).is_file() {
            // Ports the user may open anyway, but the rule of an old version is still there.
            let one = self.ports_task();
            if self.ask_each(&[one], true) != [true] {
                return Err(Failed);
            }
        }
        if runs {
            if self.state.is_running_now("nginx") {
                self.step(|w| w.run.nginx_stop())?;
            }
            self.nginx_start()?;
        }
        self.run.report.ok("nginx start/stop/reload no longer needs a password");
        self.run.report.info("with this + 'Launch at login' + autostart, BHServe comes up after reboot with no prompt");
        Ok(())
    }

    fn ports_taken_away(&mut self) -> Done {
        if self.ask_each(&[task(&["ports", "off"])], false) != [true] {
            return self.run.refuse("nothing was changed");
        }
        self.step(|w| w.run.nginx_stop())?;
        self.run.report.ok("password-less control removed — nginx is stopped; its next Start asks for your password once and sets it up again");
        Ok(())
    }

    // ── names ───────────────────────────────────────────────────────────────

    fn tld(&self) -> String {
        self.state.setting("tld", "test")
    }
    /// macOS does not ask our dnsmasq for the sites' ending yet, or one of root is still there.
    pub fn dns_missing(&self) -> bool {
        let there = files::text(system_file("/etc/resolver").join(self.tld())).is_some_and(|t| t == ports::dns_file());
        !there || self.dns_of_root()
    }
    fn dns_of_root(&self) -> bool {
        OLD_DAEMONS.iter().any(|f| system_file(f).exists())
    }
    fn dns_program(&self) -> PathBuf {
        let folder = Path::new(&self.run.computer.prefix);
        Some(folder.join("sbin/dnsmasq")).filter(|p| p.is_file()).unwrap_or_else(|| folder.join("bin/dnsmasq"))
    }
    fn dns_settings(&self) -> PathBuf {
        self.ctx.home.join("dns/bhserve-dns.conf")
    }
    /// Ours, and no other dnsmasq of this user.
    fn dns_processes(&self) -> Vec<u32> {
        let now = Processes::now();
        let folder = Path::new(&self.run.computer.prefix);
        ["sbin/dnsmasq", "bin/dnsmasq"].iter().flat_map(|p| now.all_with(&folder.join(p).to_string_lossy(), &self.dns_settings().to_string_lossy())).collect()
    }
    pub fn dns_running(&self) -> bool {
        !self.dns_processes().is_empty()
    }

    pub fn dns_start(&mut self) -> Done {
        let tld = self.tld();
        if !tasks::is_tld(&tld) {
            return self.run.refuse(format!("'{tld}' can't be the ending of your sites (lowercase letters, digits and hyphens, and no ending of the internet)"));
        }
        if !self.state.is_installed("dnsmasq") {
            return self.run.refuse("dnsmasq not installed — run: bhserve install dnsmasq");
        }
        self.mac_allow(false, true);
        if self.dns_missing() {
            return self.run.refuse(format!("*.{tld} does not lead to this computer yet: this needs your password once — run: bhserve dns"));
        }
        self.step(|w| w.dns_as_user(&tld))
    }

    fn dns_as_user(&mut self, tld: &str) -> Done {
        self.run.report.title(&format!("Starting *.{tld} DNS (dnsmasq)"));
        let home = &self.run.home_text;
        let (program, conf) = (self.dns_program(), self.dns_settings());
        // It knows this ending only, answers this computer only, and asks nobody else.
        let settings = format!(
            "# BHServe — resolve *.{tld} → 127.0.0.1 (generated; do not edit)\nport=5300\nlisten-address=127.0.0.1\nbind-interfaces\nno-resolv\nno-hosts\naddress=/.{tld}/127.0.0.1\npid-file={home}/run/dnsmasq.pid\n"
        );
        let service = service(&program.to_string_lossy(), &conf.to_string_lossy(), &format!("{home}/logs/dnsmasq.log"));
        let Some(plist) = service_file() else { return self.run.refuse("your home folder is not known") };
        let same = files::text(&conf).as_deref() == Some(settings.as_str()) && files::text(&plist).as_deref() == Some(service.as_str());
        // A start of everything must not take the names away for a moment each time.
        if same && self.dns_running() {
            self.run.report.ok("dnsmasq already running on 127.0.0.1:5300");
            return Ok(());
        }
        let mut change = Change::default();
        for (file, text) in [(&conf, &settings), (&plist, &service)] {
            let made = file.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| format!("could not write {}: {e}", file.display()));
            if let Err(why) = made.and_then(|()| write(&mut change, file, text)) {
                return self.run.refuse(why);
            }
        }
        change.keep();
        self.dns_end();
        let (place, file) = (format!("gui/{}", user_id()), plist.to_string_lossy().into_owned());
        if !launchctl(&["bootstrap", &place, &file]) {
            launchctl(&["load", "-w", &file]);
        }
        if !until(Duration::from_secs(5), || self.dns_running()) {
            return self.run.refuse(format!("dnsmasq failed to start (see {home}/logs/dnsmasq.log; is something on :5300? lsof -i :5300)"));
        }
        self.run.report.ok(format!("dnsmasq running as {} on 127.0.0.1:5300 — *.{tld} → 127.0.0.1", self.run.computer.user));
        Ok(())
    }

    /// macOS starts it again when it only ends.
    fn dns_end(&self) {
        if let Some(plist) = service_file() {
            launchctl(&["bootout", &format!("gui/{}", user_id()), &plist.to_string_lossy()]);
        }
        for pid in self.dns_processes() {
            // SAFETY: two numbers; the list was made a moment ago, and only programs of this user can be ended.
            unsafe { libc::kill(i32::try_from(pid).unwrap_or(i32::MAX), libc::SIGTERM) };
        }
        until(Duration::from_secs(3), || !self.dns_running());
    }

    pub fn dns_stop(&mut self) -> Done {
        if self.dns_of_root() {
            let one = task(&["dns", "on", &self.tld()]);
            if self.ask_each(&[one], true) != [true] {
                return self.run.refuse("the DNS service of an older version runs as the administrator, and only the administrator can stop it");
            }
        }
        self.step(|w| {
            w.dns_end();
            if w.dns_running() {
                return w.run.refuse("dnsmasq did not stop");
            }
            w.run.report.ok("dnsmasq stopped");
            Ok(())
        })
    }
}

fn launchctl(args: &[&str]) -> bool {
    let mut c = system("launchctl");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.status().is_ok_and(|s| s.success())
}

fn service_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(format!("Library/LaunchAgents/{LABEL}.plist")))
}
fn service(program: &str, settings: &str, log: &str) -> String {
    let x = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>--keep-in-foreground</string>\n    <string>-C</string>\n    <string>{}</string>\n  </array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n  <key>StandardErrorPath</key><string>{}</string>\n</dict>\n</plist>\n",
        x(program), x(settings), x(log)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After an update from 2.6 the file must be the same: another one would restart the names once more than needed.
    #[test]
    fn the_service_is_the_one_of_before() {
        let text = service("/opt/homebrew/sbin/dnsmasq", "/Users/a&b/.bhserve/dns/bhserve-dns.conf", "/x.log");
        assert!(text.contains("  <array>\n    <string>/opt/homebrew/sbin/dnsmasq</string>\n    <string>--keep-in-foreground</string>\n    <string>-C</string>\n    <string>/Users/a&amp;b/"));
        assert!(text.ends_with("  <key>StandardErrorPath</key><string>/x.log</string>\n</dict>\n</plist>\n"));
    }
}
