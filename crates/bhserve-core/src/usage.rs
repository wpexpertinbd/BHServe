//! What `bhserve help` says, and the line for a command whose words are wrong.

pub const ALL: &str = r#"BHServe — usage:
  bhserve doctor                 check the programs, the ports and other servers
  bhserve status                 the settings, and what runs
  bhserve init                   make BHServe's folder (~/.bhserve)
  bhserve bootstrap              init + install the usual set of services
  bhserve install <svc|all>      install a service
  bhserve update <svc|all>       update a service
  bhserve uninstall <svc>        uninstall a service
  bhserve start|stop|restart <svc|all>
  bhserve enable|disable <svc>                 (what "start all" starts)
  bhserve site add <name> [--php 8.4] [--root path] [--server nginx|apache] [--type wordpress|php|laravel|others] [--https on|off]
  bhserve site list
  bhserve site plan <name> --json                              (what "rm --purge" would delete, and what it leaves alone)
  bhserve site rm <name> [--purge]                             (--purge: its files too, and the database BHServe made for it)
  bhserve site php <name> <ver>                                (switch a site's PHP version)
  bhserve site server <name> <nginx|apache>                    (switch a site's web server; Linux: ols too)
  bhserve site root <name> <path>
  bhserve site {enable|disable} <name>
  bhserve site subdomain {list|add|rm} <site> [label-or-host]
  bhserve secure|unsecure|resecure <domain>                    (trusted HTTPS via mkcert)
  bhserve db {list|create|drop|passwd} [name] [--engine mysql|pg|mongodb] [--password PW]
  bhserve db {root-status|root-passwd} [--password PW]         (root of MariaDB or MySQL)
  bhserve db fast {on|off|status}                              (macOS, MariaDB)
  bhserve node {list|remote|install|use|uninstall} [version]   (multi-version via fnm)
  bhserve nodesite add <name> --fe-dir <path> --fe-port <n> [--fe-cmd <cmd>] [--be-dir <path> --be-port <n> --be-cmd <cmd>]
  bhserve nodesite {list|start|stop|restart|status|rm|npm} <name>   (managed Node frontend + optional backend)
  bhserve pysite add <name> --dir <path> --port <n> [--cmd "<run command>"] [--venv yes|no] [--python 3.13]
  bhserve pysite {list|start|stop|restart|status|rm|pip} <name>   (managed Python web app: Flask/Django/FastAPI/…)
  bhserve php {ioncube [version|all]|mongodb [version|all]|status|ini {path|reload} <ver>}
  bhserve pma install|update|uninstall                         (phpMyAdmin at phpmyadmin.test, 2GB uploads)
  bhserve adminer install|update|uninstall                     (Adminer at adminer.test)
  bhserve mailpit setup                                        (Mailpit catcher at mailpit.test; routes PHP mail())
  bhserve tunnel {install|start <name>|stop <name>|url <name>|list}   (share a site through Cloudflare)
  bhserve dns                                                  (the names of the sites)
  bhserve reload                                               (nginx reads its files again)
  bhserve config {show|set <key> <value>}   (http_port/https_port/tld/sites_root/default_php/default_web)
  bhserve logs [file.log|--list] [lines]
  bhserve helper {install|uninstall|status}                    (start and stop without a password)
  bhserve loginitem {enable|disable|status}                    (start with the computer)
"#;

/// verb, the words that can follow
const EACH: &[(&str, &str)] = &[
    ("init", ""),
    ("bootstrap", ""),
    ("install", "<svc|all>  (e.g. nginx, httpd, dnsmasq, mkcert, redis, postgresql@17, mailpit, node)"),
    ("update", "<svc|all>"),
    ("uninstall", "<svc>"),
    ("start", "<svc|all>"),
    ("stop", "<svc|all>"),
    ("restart", "<svc|all>"),
    ("enable", "<svc>"),
    ("disable", "<svc>"),
    ("reload", ""),
    ("site", "{add|rm|plan|subdomain|list|php|server|root|enable|disable}"),
    ("secure", "<domain>   (e.g. myapp.test)"),
    ("unsecure", "<domain>"),
    ("resecure", "<domain>"),
    ("db", "{list|create|drop|passwd|root-status|root-passwd|fast} [name] [--engine mysql|pg] [--password PW]"),
    ("node", "{list|remote|install|use|uninstall} [version]"),
    ("nodesite", "{add|list|rm|start|stop|restart|status|npm} ..."),
    ("pysite", "{add|list|rm|start|stop|restart|status|pip} ..."),
    ("php", "{ioncube [version|all]|mongodb [version|all]|status|ini {path|reload} <ver>}"),
    ("pma", "{install|update|uninstall}"),
    ("adminer", "{install|update|uninstall}"),
    ("mailpit", "setup"),
    ("tunnel", "{install|start <name>|stop <name>|url <name>|list}"),
    ("dns", if cfg!(target_os = "macos") { "" } else { "[hosts|wildcard]" }),
    ("config", "{show|set <key> <value>}"),
    ("helper", "{install|uninstall|status}"),
    ("loginitem", "{enable|disable|status}"),
    // Linux only: on macOS the app updates itself.
    ("self-update", ""),
    ("self_update", ""),
    ("selfupdate", ""),
];

pub fn is_verb(verb: &str) -> bool {
    EACH.iter().any(|(v, _)| *v == verb) && !(cfg!(target_os = "macos") && verb.starts_with("self"))
}

pub fn of(verb: &str) -> String {
    let words = EACH.iter().find(|(v, _)| *v == verb).map(|(_, w)| *w).unwrap_or_default();
    format!("usage: bhserve {verb} {words}").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_in_the_help() {
        for (verb, _) in EACH.iter().filter(|(v, _)| !v.starts_with("self")) {
            assert!(ALL.contains(verb), "{verb}");
        }
        assert!(is_verb("site") && !is_verb("_next") && !is_verb(""));
        assert_eq!((of("reload"), of("config")), ("usage: bhserve reload".into(), "usage: bhserve config {show|set <key> <value>}".into()));
    }
}
