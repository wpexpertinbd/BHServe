//! What macOS is told about ports and names. The engine compares it with what is there; `bhserve-admin` writes it.

use std::fmt::Write;

pub const RULES: &str = "/etc/pf.anchors/com.biswashost.bhserve";
pub const DAEMON: &str = "/Library/LaunchDaemons/com.biswashost.bhserve.ports.plist";
pub const ANCHOR: &str = "com.apple/250.BHServe";
/// nginx listens on this + the public port.
pub const PASSED: u16 = 20_000;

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
