//! Ports 80 and 443 for programs of the user, and the rule that lets the user start and stop the databases without a
//! password. nginx, Apache and PHP then need no administrator at all.

use crate::system::{become_user, find, is_program, ok, quiet, read, remove, said, write, Private, Who};
use super::{boot, no, Done, Failed};
use bhserve_admin::tasks::unit;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The name says when it is read: after the system's own files.
const PORTS: &str = "/etc/sysctl.d/60-bhserve.conf";
const FLOOR: &str = "/proc/sys/net/ipv4/ip_unprivileged_port_start";
const RULE: &str = "/etc/sudoers.d/bhserve";
/// The right to use ports below 1024.
const NET_BIND_SERVICE: u32 = 10;

fn floor() -> u32 {
    read(FLOOR).and_then(|t| t.trim().parse().ok()).unwrap_or(1024)
}
fn set_floor(port: u32) {
    let _ = std::fs::write(FLOOR, port.to_string());
}
fn noted(field: &str) -> Option<u32> {
    read(PORTS)?.lines().find_map(|l| l.strip_prefix("# ")?.strip_prefix(field)?.strip_prefix('=')?.parse().ok())
}
const OWNER: &str = "bhserve-user-uid";

/// It is set up for this user.
pub fn are_on(who: &Who) -> bool {
    noted(OWNER) == Some(who.uid) && floor() <= 80 && Path::new(RULE).exists()
}

fn rule(user: &str, systemctl: &str) -> String {
    let units = ["mariadb", "mysql", "postgresql@16", "mongodb", "redis", "memcached", "mailpit"].map(|k| unit(k).unwrap_or_default());
    let commands: Vec<String> = units.iter().flat_map(|u| ["start", "stop", "restart"].map(|a| format!("{systemctl} {a} {u}"))).collect();
    format!("# BHServe — let {user} start/stop only these services without a password.\n# Remove with: bhserve helper uninstall\n{user} ALL=(root) NOPASSWD: {}\n", commands.join(", "))
}

pub fn on(who: &Who) -> Done {
    if who.is_root() {
        return no("root may use every port already");
    }
    if let Some(other) = noted(OWNER).filter(|u| *u != who.uid).and_then(|u| Who::of(u).ok()) {
        return no(format!("password-less control is already set up for {} — it works for one user per computer", other.name));
    }
    let Some(systemctl) = find("systemctl") else { return no("systemd is needed for password-less control") };
    write_rule(&rule(&who.name, &systemctl.to_string_lossy()))?;

    let was = noted("previous").unwrap_or_else(floor);
    if floor() > 80 || noted(OWNER).is_none() {
        let text = format!(
            "# BHServe — lets nginx run as your own user on ports 80/443 (no root, no password).\n# Remove with: bhserve helper uninstall\n# {OWNER}={}\n# previous={was}\nnet.ipv4.ip_unprivileged_port_start = 80\n",
            who.uid
        );
        write(PORTS, text.as_bytes(), 0o644)?;
        set_floor(80);
        if floor() > 80 {
            remove(PORTS)?;
            stop_what_ran_as_root(who);
            println!("  this system does not open the ports below 1024 to normal users");
            return Err(Failed::PortsRefused);
        }
    }
    stop_what_ran_as_root(who);
    boot::renew(who)?;
    ok("password-less control enabled — start/stop no longer asks for a password");
    Ok(())
}

/// A wrong line in this folder would lock everybody out of sudo: it is asked first.
fn write_rule(text: &str) -> Done {
    if read(RULE).as_deref() == Some(text) {
        return Ok(());
    }
    let d = Private::new()?;
    let new = d.path("rule");
    write(&new, text.as_bytes(), 0o440)?;
    if !quiet("visudo", &["-cf", &new]) {
        return no("sudo does not accept the rule — nothing was changed");
    }
    write(RULE, text.as_bytes(), 0o440)
}

pub fn off(who: &Who) -> Done {
    if let Some(owner) = noted(OWNER).filter(|u| !who.is_root() && *u != who.uid).and_then(|u| Who::of(u).ok()) {
        return no(format!("password-less control belongs to another user of this computer: {}", owner.name));
    }
    let was = noted("previous");
    remove(RULE)?;
    remove(PORTS)?;
    // Without our note we never changed it.
    if let Some(was) = was {
        set_floor(was);
    }
    boot::renew(who)?;
    ok("password-less control removed — the next start asks for your password once and sets it up again");
    Ok(())
}

/// Up to 2.6 the web server and PHP could belong to root. Only by a signal: root runs nothing on settings of the user and
/// trusts no file of the user that names a process.
fn stop_what_ran_as_root(who: &Who) {
    let homes: Vec<PathBuf> = [Some(who.bhserve()), boot::home()].into_iter().flatten().collect();
    let running = || processes().into_iter().filter(|(_, line)| homes.iter().any(|h| is_ours(line, h))).map(|(pid, _)| pid).collect::<Vec<_>>();
    let end = |signal: i32| {
        for pid in running() {
            // SAFETY: it takes two numbers. The list was made a moment ago, and only has processes of root.
            unsafe { libc::kill(pid, signal) };
        }
    };
    end(libc::SIGTERM);
    let begin = Instant::now();
    while !running().is_empty() {
        if begin.elapsed() > Duration::from_secs(10) {
            return end(libc::SIGKILL);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
/// What runs as root: its number and its command line.
fn processes() -> Vec<(i32, String)> {
    let Ok(all) = std::fs::read_dir("/proc") else { return Vec::new() };
    all.flatten()
        .filter_map(|p| Some((p.file_name().to_str()?.parse::<i32>().ok()?, p.path())))
        .filter(|(_, p)| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0))
        .filter_map(|(pid, p)| Some((pid, String::from_utf8_lossy(&std::fs::read(p.join("cmdline")).ok()?).replace('\0', " "))))
        .collect()
}
fn is_ours(line: &str, home: &Path) -> bool {
    let Some(home) = home.to_str() else { return false };
    (line.starts_with("nginx: master process") && line.contains(&format!(" {home}/nginx/nginx.conf")))
        || (line.starts_with("php-fpm: master process") && line.contains(&format!("({home}/")))
        || (line.starts_with("/usr/sbin/apache2 ") && line.contains(&format!(" -f {home}/")))
}

/// Where the ports can't be opened: nginx as the user, with this one right more than the user has.
pub fn web_start(who: &Who) -> Done {
    if who.is_root() {
        return no("root's own BHServe starts it by itself");
    }
    let nginx = Path::new("/usr/sbin/nginx");
    if !is_program(nginx) {
        return no("nginx is not installed");
    }
    let folder = who.bhserve().join("nginx");
    let mut c = Command::new(nginx);
    c.arg("-c").arg(folder.join("nginx.conf")).arg("-p").arg(&folder);
    c.env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin").env("HOME", &who.home).env("USER", &who.name).current_dir("/").stdin(Stdio::null());
    become_user(&mut c, who, &[NET_BIND_SERVICE]);
    match said(&mut c) {
        (_, true) => {
            ok("nginx started");
            Ok(())
        }
        (why, false) => no(format!("nginx failed to start: {}", why.trim())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_ours() {
        let home = Path::new("/home/u/.bhserve");
        for ours in ["nginx: master process /usr/sbin/nginx -c /home/u/.bhserve/nginx/nginx.conf -p /home/u/.bhserve/nginx", "php-fpm: master process (/home/u/.bhserve/php/8.4/php-fpm.conf)", "/usr/sbin/apache2 -f /home/u/.bhserve/apache/httpd.conf "] {
            assert!(is_ours(ours, home), "{ours}");
        }
        for other in ["nginx: master process /usr/sbin/nginx -g daemon on;", "nginx: worker process", "php-fpm: master process (/etc/php/8.4/fpm/php-fpm.conf)", "vim /home/u/.bhserve/nginx/nginx.conf", "nginx: master process /usr/sbin/nginx -c /home/u2/.bhserve/nginx/nginx.conf", "/usr/sbin/apache2 -k start"] {
            assert!(!is_ours(other, home), "{other}");
        }
    }

    #[test]
    fn the_rule_names_services_only() {
        let r = rule("u.x", "/usr/bin/systemctl");
        let last = r.lines().last().unwrap();
        assert!(last.starts_with("u.x ALL=(root) NOPASSWD: /usr/bin/systemctl start mariadb, /usr/bin/systemctl stop mariadb, ") && last.ends_with("/usr/bin/systemctl restart mailpit"), "{r}");
        assert_eq!(last.matches("/usr/bin/systemctl ").count(), 21);
        assert!(!last.contains('*') && !last.contains("  "));
    }
}
