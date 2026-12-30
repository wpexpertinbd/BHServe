//! The first setup (`init`), nginx's main file, and repairing site files of older versions, on macOS and Linux.

use crate::change::Change;
use crate::report::Report;
use crate::sites::{exact, write};
use crate::vhost::Place;
use crate::{settings, Ctx};
use serde_json::json;

const FOLDERS: &[&str] = &[
    "config", "nginx/sites", "apache/sites", "php", "logs", "run", "sites", "certs",
    "tmp/client_body", "tmp/proxy", "tmp/fastcgi", "tmp/uwsgi", "tmp/scgi",
];

/// The folders and the settings. nginx's main file comes after it: it is made from the settings.
pub fn init(ctx: &Ctx, prefix: &str, user_home: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
    for folder in FOLDERS {
        let folder = ctx.home.join(folder);
        std::fs::create_dir_all(&folder).map_err(|e| format!("could not make {}: {e}", folder.display()))?;
    }
    let file = settings::file(&ctx.home);
    if file.is_file() {
        report.ok(format!("config already exists: {}", file.display()));
        return Ok(());
    }
    write(change, &file, &settings::text(&json!({}), prefix, user_home))?;
    report.ok(format!("wrote default config: {}", file.display()));
    Ok(())
}

pub fn nginx_main(ctx: &Ctx, place: &Place, change: &mut Change, report: &mut Report) -> Result<(), String> {
    let main = ctx.home.join("nginx/nginx.conf");
    write(change, &main, &place.nginx_main())?;
    report.ok(format!("nginx main config: {}", main.display()));
    Ok(())
}

/// Every site listens on this computer only, and on the port nginx may use now. Everything else in the files stays, so
/// also those written by hand are done. One that can't be changed is told; the others still are.
pub fn addresses(ctx: &Ctx, place: &Place, change: &mut Change, report: &mut Report) -> Result<(), String> {
    let folder = ctx.home.join("nginx/sites");
    let mut files: Vec<_> = match std::fs::read_dir(&folder) {
        Ok(list) => list.flatten().map(|f| f.path()).collect(),
        Err(_) => return Ok(()),
    };
    files.sort();
    for file in files {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') || !(name.ends_with(".conf") || name.ends_with(".conf.disabled")) {
            continue;
        }
        let done = exact(&file).and_then(|text| write(change, &file, &repaired(&text, place)));
        if let Err(why) = done {
            report.warn(format!("{name} was left as it is: {why}"));
        }
    }
    Ok(())
}

fn repaired(text: &str, place: &Place) -> String {
    let needs_port = place.ports_passed_on && !text.contains("SERVER_PORT");
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.split_inclusive('\n') {
        let (body, end) = line.strip_suffix('\n').map_or((line, ""), |b| (b, "\n"));
        out.push_str(&listen(body, place).unwrap_or_else(|| body.to_string()));
        // PHP must see the port the browser used, not ours.
        if let Some((space, _)) = body.split_once("include ").filter(|(s, rest)| needs_port && s.trim().is_empty() && rest.split_once("fastcgi_params;").is_some_and(|(p, _)| !p.contains(';'))) {
            out.push_str(&format!("\n{space}fastcgi_param SERVER_PORT $bh_port;"));
        }
        out.push_str(end);
    }
    out
}

/// `listen 80;` and `listen 127.0.0.1:80 ssl;` on this computer only and on the right port. None: another line.
fn listen(line: &str, place: &Place) -> Option<String> {
    let (space, rest) = line.split_once("listen ").filter(|(s, _)| s.trim().is_empty())?;
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let (address, after) = match rest.strip_prefix("127.0.0.1:") {
        Some(r) => r.split_at_checked(digits(r)).filter(|(_, a)| a.starts_with([' ', ';']))?,
        None => rest.split_at_checked(digits(rest)).filter(|(_, a)| a.starts_with(';') || a.starts_with(" ssl;"))?,
    };
    let port: u16 = address.parse().ok()?;
    let public = [place.http, place.https].into_iter().find(|p| cfg!(target_os = "macos") && *p < 1024 && (*p == port || 20000 + *p == port));
    Some(format!("{space}listen 127.0.0.1:{}{after}", public.map_or(port, |p| place.listen_port(p))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(ports_passed_on: bool) -> Place {
        Place { home: "/h".into(), prefix: "/p".into(), http: 80, https: 443, ports_passed_on, user: "u".into(), group: "g".into() }
    }

    #[test]
    fn old_addresses() {
        let on = |l: &str, passed: bool| listen(l, &place(passed));
        assert_eq!(on("  listen 80;", false).as_deref(), Some("  listen 127.0.0.1:80;"));
        assert_eq!(on("listen 443 ssl; # x", false).as_deref(), Some("listen 127.0.0.1:443 ssl; # x"));
        assert_eq!(on("listen 127.0.0.1:8080 default_server;", true).as_deref(), Some("listen 127.0.0.1:8080 default_server;"));
        for other in ["listen [::1]:80;", "listen 80 default_server;", "listen 0.0.0.0:80;", "# listen 80;", "listen 127.0.0.1:800x;", "listening 80;"] {
            assert_eq!(on(other, true), None, "{other}");
        }
        if cfg!(target_os = "macos") {
            assert_eq!(on("listen 80;", true).as_deref(), Some("listen 127.0.0.1:20080;"));
            assert_eq!(on("listen 127.0.0.1:20443 ssl;", false).as_deref(), Some("listen 127.0.0.1:443 ssl;"));
        }
    }

    #[test]
    fn php_sees_the_port_of_the_browser() {
        let text = "a\n  include /p/fastcgi_params;\nb";
        assert_eq!(repaired(text, &place(true)), "a\n  include /p/fastcgi_params;\n  fastcgi_param SERVER_PORT $bh_port;\nb");
        assert_eq!(repaired(text, &place(false)), text);
        assert_eq!(repaired("SERVER_PORT\ninclude fastcgi_params;\n", &place(true)), "SERVER_PORT\ninclude fastcgi_params;\n");
    }
}
