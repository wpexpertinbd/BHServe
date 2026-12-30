//! What the system is told about ports and names. The engine compares it with what is there; `bhserve-admin` writes it.

use std::fmt::Write;
use std::path::Path;

pub const RULES: &str = "/etc/pf.anchors/com.biswashost.bhserve";
pub const DAEMON: &str = "/Library/LaunchDaemons/com.biswashost.bhserve.ports.plist";
pub const ANCHOR: &str = "com.apple/250.BHServe";
/// nginx listens on this + the public port.
pub const PASSED: u16 = 20_000;

/// Linux: a line in our note about the ports, where the system does not open them.
pub const REFUSED: &str = "# refused";
/// Linux: our part of /etc/hosts.
pub const HOSTS_BEGIN: &str = "# BHSERVE-START (managed — do not edit; rewritten on site changes)";
pub const HOSTS_END: &str = "# BHSERVE-END";

/// The block rules: while nginx is stopped, another account of this Mac could listen on our port instead and get what is
/// sent to 80 and 443. pf asks who owns the listener and refuses everybody but `uid`.
pub fn rules(http: u16, https: u16, uid: u32) -> String {
    let low: Vec<u16> = [http, https].into_iter().filter(|p| (1..1024).contains(p)).collect();
    let mut t = String::from("# BHServe: these ports of this computer go to nginx, which runs as you instead of root.\n# Remove with: sudo bhserve helper uninstall\n");
    for p in &low {
        let _ = writeln!(t, "rdr on lo0 inet proto tcp from any to 127.0.0.1 port {p} -> 127.0.0.1 port {}", PASSED + p);
    }
    for p in &low {
        let _ = writeln!(t, "block return in quick on lo0 inet proto tcp from any to 127.0.0.1 port {} user != {uid}", PASSED + p);
    }
    t
}

/// `/etc/resolver/test`: port 53 is root's, 5353 is Bonjour's.
pub fn dns_file() -> &'static str {
    "nameserver 127.0.0.1\nport 5300\n"
}

/// Linux, up to 2.6: is this the command line of a server of ours? `home` is BHServe's folder.
pub fn is_ours(line: &str, home: &Path) -> bool {
    let Some(home) = home.to_str() else { return false };
    (line.starts_with("nginx: master process") && line.contains(&format!(" {home}/nginx/nginx.conf")))
        || (line.starts_with("php-fpm: master process") && line.contains(&format!("({home}/")))
        || (line.starts_with("/usr/sbin/apache2 ") && line.contains(&format!(" -f {home}/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_ours() {
        let home = Path::new("/home/u/.bhserve");
        for ours in ["nginx: master process /usr/sbin/nginx -c /home/u/.bhserve/nginx/nginx.conf -p /home/u/.bhserve/nginx", "php-fpm: master process (/home/u/.bhserve/php/php-8.4.conf)", "/usr/sbin/apache2 -f /home/u/.bhserve/apache/httpd.conf "] {
            assert!(is_ours(ours, home), "{ours}");
        }
        for other in ["nginx: master process /usr/sbin/nginx -g daemon on;", "nginx: worker process", "php-fpm: master process (/etc/php/8.4/fpm/php-fpm.conf)", "vim /home/u/.bhserve/nginx/nginx.conf", "nginx: master process /usr/sbin/nginx -c /home/u2/.bhserve/nginx/nginx.conf", "/usr/sbin/apache2 -k start"] {
            assert!(!is_ours(other, home), "{other}");
        }
    }

    #[test]
    fn rules_only_for_low_ports() {
        let r = rules(80, 8443, 501);
        assert!(r.contains("port 80 -> 127.0.0.1 port 20080\n") && r.contains("port 20080 user != 501\n"));
        assert!(!r.contains("8443"));
        assert_eq!(rules(8080, 8443, 501).lines().count(), 2);
    }
}
