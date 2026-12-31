//! nginx, Apache and tunnels, as far as they run as the user. Where nginx needs the administrator for its ports the old
//! engine does it. The commands are in [`crate::programs`].

use crate::half::nginx_complaint;
use crate::processes::{birth_text, Processes};
use crate::programs::{is_name, pid_in, remove_pid_file, signal, wait_for, Done, Failed, Run};
use crate::site::{public_address, SiteFile};
use crate::sites::write;
use crate::vhost::{apache_main, APACHE_PORT};
use crate::{change::Change, files, settings};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const MAC: bool = cfg!(target_os = "macos");

impl Run<'_> {
    // ── Apache ──────────────────────────────────────────────────────────────

    fn apache_conf(&self) -> PathBuf {
        self.home.join("apache/httpd.conf")
    }
    fn apache_pid(&self) -> Option<u32> {
        self.server_pid("httpd")
    }

    pub(crate) fn apache_write(&mut self) -> Done {
        let conf = self.apache_conf();
        let done = ["apache/sites", "apache/default", "run", "logs"].iter().try_for_each(|d| {
            let dir = self.home.join(d);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))
        });
        let c = &self.computer;
        // Debian keeps the list of file kinds in one of two places.
        let mime = ["/etc/mime.types", "/etc/apache2/mime.types"].into_iter().find(|f| Path::new(f).is_file()).unwrap_or("/etc/apache2/mime.types");
        let text = apache_main(MAC, self.home_text, &c.prefix, &c.user, &c.group, mime);
        let mut change = Change::default();
        if let Err(why) = done.and_then(|()| write(&mut change, &conf, &text)) {
            return self.refuse(why);
        }
        change.keep();
        self.report.ok(format!("apache main config: {}", conf.display()));
        Ok(())
    }

    pub(crate) fn apache_start(&mut self) -> Done {
        if !Path::new(&self.computer.apache).is_file() {
            self.report.warn("httpd not installed — bhserve install httpd");
            return Err(Failed);
        }
        self.apache_write()?;
        if self.apache_pid().is_some() {
            self.report.ok(format!("apache already running (:{APACHE_PORT})"));
            return Ok(());
        }
        let mut c = Command::new(&self.computer.apache);
        c.arg("-f").arg(self.apache_conf()).args(["-k", "start"]);
        let (said, good) = self.start_server(c, "httpd");
        self.started(good, &said, &format!("apache started (:{APACHE_PORT})"), "apache failed to start")
    }

    pub(crate) fn apache_stop(&mut self) -> Done {
        let Some(pid) = self.apache_pid() else {
            self.report.info("apache not running");
            return Ok(());
        };
        self.stop_servers(&[pid], "apache", Duration::from_secs(10))
    }

    /// Requests that run are finished. Settings Apache refuses are told; it goes on with the ones it has.
    pub(crate) fn apache_reload(&mut self) -> Done {
        if self.apache_pid().is_none() {
            return Ok(());
        }
        let mut c = Command::new(&self.computer.apache);
        c.arg("-f").arg(self.apache_conf()).args(["-k", "graceful"]);
        let (said, good) = self.start_server(c, "httpd");
        if !good {
            return self.refuse(format!("apache keeps its old settings: {}", last_line(&said)));
        }
        self.report.ok("apache reloaded");
        Ok(())
    }

    // ── nginx ───────────────────────────────────────────────────────────────

    fn nginx_command(&self) -> Command {
        let mut c = Command::new(&self.computer.nginx);
        c.arg("-c").arg(self.home.join("nginx/nginx.conf")).arg("-p").arg(self.home.join("nginx"));
        c
    }

    /// Its settings were written just before.
    pub(crate) fn nginx_start(&mut self) -> Done {
        if !Path::new(&self.computer.nginx).is_file() {
            return self.refuse("nginx not installed — bhserve install nginx");
        }
        if let Some(pid) = self.server_pid("nginx") {
            self.report.ok(format!("nginx already running (pid {pid})"));
            return Ok(());
        }
        if let Some(why) = nginx_complaint(self.home, &self.computer.nginx) {
            self.report.no(why);
            return self.refuse("nginx config test failed");
        }
        let (said, good) = self.start_server(self.nginx_command(), "nginx");
        self.started(good, &said, "nginx started", "nginx failed to start")
    }

    pub(crate) fn nginx_stop(&mut self) -> Done {
        // By its command line: one whose pid file was lost would keep the ports for ever.
        let masters = Processes::now().all_with("nginx: master", &format!("{}/nginx/nginx.conf", self.home_text));
        if masters.is_empty() {
            let _ = std::fs::remove_file(self.pid_file("nginx"));
            self.report.info("nginx not running");
            return Ok(());
        }
        self.stop_servers(&masters, "nginx", Duration::from_secs(5))?;
        let _ = std::fs::remove_file(self.pid_file("nginx"));
        Ok(())
    }

    /// The new settings, without a moment in which no site works. It never stops a server that could not start again.
    pub(crate) fn nginx_reload(&mut self) -> Done {
        if self.server_pid("nginx").is_none() {
            return Ok(());
        }
        let mut c = self.nginx_command();
        c.args(["-s", "reload"]);
        if self.start_server(c, "nginx").1 {
            self.report.ok("nginx reloaded");
            return Ok(());
        }
        if let Some(why) = nginx_complaint(self.home, &self.computer.nginx) {
            self.report.no(why);
            self.report.warn("nginx config invalid — kept the running config so your sites stay up; fix the error above");
            return Err(Failed);
        }
        self.nginx_stop()?;
        self.nginx_start()
    }

    // ── both ────────────────────────────────────────────────────────────────

    fn started(&mut self, good: bool, said: &str, yes: &str, no: &str) -> Done {
        if good {
            self.report.ok(yes);
            return Ok(());
        }
        for line in said.lines().filter(|l| !l.trim().is_empty()) {
            self.report.no(line);
        }
        self.refuse(no)
    }

    /// Ask them to end, wait, and force what is left: a start right after this needs the ports.
    fn stop_servers(&mut self, pids: &[u32], name: &str, limit: Duration) -> Done {
        let all: Vec<(u32, String)> = pids.iter().map(|p| (*p, birth_text(*p))).collect();
        let left = || all.iter().filter(|(p, born)| !born.trim().is_empty() && birth_text(*p) == *born).map(|(p, _)| *p).collect::<Vec<_>>();
        for (pid, _) in &all {
            signal(*pid, libc::SIGTERM);
        }
        if !wait_for(limit, || left().is_empty()) {
            for pid in left() {
                signal(pid, libc::SIGKILL);
            }
            if !wait_for(Duration::from_secs(2), || left().is_empty()) {
                return self.refuse(format!("could not stop {name}"));
            }
        }
        self.report.ok(format!("{name} stopped"));
        Ok(())
    }

    // ── tunnels ─────────────────────────────────────────────────────────────

    fn tunnel_pid(&self, name: &str) -> Option<u32> {
        let file = self.pid_file(&format!("tunnel-{name}"));
        let all = Processes::now();
        (all.server(&file, "cloudflared") && all.app(&file)).then(|| pid_in(&file)).flatten()
    }
    fn tunnel_address(&self, name: &str) -> PathBuf {
        self.home.join(format!("run/tunnel-{name}.url"))
    }

    /// Show one site to the internet, under an address Cloudflare gives.
    pub(crate) fn tunnel_start(&mut self, name: &str) -> Done {
        let file = is_name(name).then(|| files::text(self.home.join(format!("nginx/sites/{name}.conf")))).flatten();
        let Some(text) = file else { return self.refuse(format!("no site '{name}'")) };
        if self.server_pid("nginx").is_none() {
            return self.refuse("nginx not running — start it first");
        }
        let address = self.tunnel_address(name);
        if self.tunnel_pid(name).is_some() {
            self.report.ok("tunnel already running");
            if let Some(url) = files::text(&address).filter(|u| !u.trim().is_empty()) {
                self.report.info(format!("public URL: {}", url.trim()));
            }
            return Ok(());
        }
        let domain = SiteFile::parse(&text).domain;
        if domain.is_empty() {
            return self.refuse(format!("the file of the site '{name}' does not say its address"));
        }
        // A file written by hand can say it in other ways: then BHServe's own HTTP port, as before.
        let http = || settings::get(&settings::read(self.home).unwrap_or_default(), "http_port", "80").parse().unwrap_or(80);
        let (port, secure) = port_of(&text).unwrap_or_else(|| (http(), false));
        let origin = format!("{}://127.0.0.1:{port}", if secure { "https" } else { "http" });
        let log = self.home.join(format!("run/tunnel-{name}.log"));
        // The address of the last time is not the one of this time.
        for old in [&log, &address] {
            let _ = std::fs::remove_file(old);
        }
        let mut c = Command::new(&self.computer.cloudflared);
        c.args(["tunnel", "--no-autoupdate", "--url", &origin, "--http-host-header", &domain]);
        if secure {
            c.arg("--no-tls-verify"); // our own certificate, on this computer
        }
        let pid_file = self.pid_file(&format!("tunnel-{name}"));
        let mut child = match self.launch(c, &pid_file, &log) {
            Ok(child) => child,
            Err(e) => return self.refuse(format!("the tunnel could not be started: {e}")),
        };
        // It runs and is written down. Others need not wait for Cloudflare's answer.
        self.lock = None;
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if !matches!(child.try_wait(), Ok(None)) {
                // Stopped and started again meanwhile: those are the files of the new one.
                if pid_in(&pid_file) == Some(child.id()) {
                    remove_pid_file(&pid_file);
                }
                self.report.no(last_line(&files::text(&log).unwrap_or_default()));
                return self.refuse(format!("tunnel exited early — see {}", log.display()));
            }
            if let Some(url) = files::text(&log).as_deref().and_then(public_address) {
                if pid_in(&pid_file) != Some(child.id()) {
                    return self.refuse("the tunnel was stopped");
                }
                if let Err(e) = std::fs::write(&address, &url) {
                    self.report.warn(format!("{}: {e}", address.display()));
                }
                self.report.ok(format!("public URL: {url}"));
                self.report.info(format!("origin: {origin} (Host: {domain})"));
                return Ok(());
            }
            if Instant::now() >= until {
                self.report.warn(format!("tunnel up but no URL yet — check {}", log.display()));
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub(crate) fn tunnel_stop(&mut self, name: &str) -> Done {
        if !is_name(name) {
            return self.refuse(format!("invalid site name '{name}'"));
        }
        if let Some(pid) = self.tunnel_pid(name) {
            // "Stopped" must be true: until then the site is open to the internet.
            self.stop_servers(&[pid], "tunnel", Duration::from_secs(5))?;
        } else {
            self.report.warn(format!("no tunnel running for {name}"));
        }
        remove_pid_file(&self.pid_file(&format!("tunnel-{name}")));
        let _ = std::fs::remove_file(self.tunnel_address(name));
        Ok(())
    }

    /// Its site is gone: then it is not open to the internet any more either.
    pub(crate) fn tunnel_gone(&mut self, name: &str) -> Done {
        if self.tunnel_pid(name).is_some() { self.tunnel_stop(name) } else { Ok(()) }
    }

    fn server_pid(&self, name: &str) -> Option<u32> {
        // By its own settings file: another program of ours can have the number of an ended one.
        let (file, conf) = (self.pid_file(name), if name == "httpd" { "apache/httpd.conf" } else { "nginx/nginx.conf" });
        Processes::now().server(&file, &format!("{}/{conf}", self.home_text)).then(|| pid_in(&file)).flatten()
    }
}

fn last_line(said: &str) -> &str {
    said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it gave no reason")
}

/// The port a site's file listens on, the one with HTTPS first.
fn port_of(text: &str) -> Option<(u16, bool)> {
    let listen = |l: &str| {
        let rest = l.trim().strip_prefix("listen 127.0.0.1:")?;
        let (port, more) = rest.split_once(';')?.0.split_once(' ').unwrap_or((rest.split(';').next()?, ""));
        Some((port.parse::<u16>().ok()?, more.split_whitespace().any(|w| w == "ssl")))
    };
    let all: Vec<(u16, bool)> = text.lines().filter_map(listen).collect();
    all.iter().find(|(_, secure)| *secure).or(all.first()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloudflares_answer() {
        assert_eq!(public_address("INF |  https://a-b-1.trycloudflare.com  |").as_deref(), Some("https://a-b-1.trycloudflare.com"));
        assert_eq!(public_address("Post \"https://api.trycloudflare.com/tunnel\": timeout"), None);
        assert_eq!(public_address("https://developers.cloudflare.com and https://x-y.trycloudflare.com").as_deref(), Some("https://x-y.trycloudflare.com"));
    }

    #[test]
    fn a_sites_port() {
        assert_eq!(port_of("    listen 127.0.0.1:20080;\n    listen 127.0.0.1:20443 ssl;\n"), Some((20443, true)));
        assert_eq!(port_of("listen 127.0.0.1:80;"), Some((80, false)));
        assert_eq!(port_of("listen 80;"), None);
    }
}
