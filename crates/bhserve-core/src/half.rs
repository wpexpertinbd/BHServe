//! The file half of the commands that change something, on macOS and Linux. The old engine calls it, never a person:
//!   bhserve-engine _files --prefix P --nginx FILE --user U --group G -- config set tld devbox
//! It writes files and nothing else; the servers are the old engine's half (see [`crate::report`]).

use crate::change::Change;
use crate::processes::{ask, everything, Listen};
use crate::report::Report;
use crate::sites::{write, Sites};
use crate::unix::{default_php_key, ports_passed_on};
use crate::vhost::Place;
use crate::{settings, Ctx, Output};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// What the old engine knows about this computer.
struct Computer {
    prefix: String,
    nginx: String,
    user: String,
    group: String,
}

/// None: not a command that has moved, the old engine does all of it.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<Output> {
    let split = args.iter().position(|a| a == "--")?;
    let (options, rest) = args.split_at(split);
    let option = |name: &str| options.windows(2).find_map(|w| matches!(w, [n, _] if n == name).then(|| w.last().cloned())?);
    let computer = Computer { prefix: option("--prefix")?, nginx: option("--nginx")?, user: option("--user")?, group: option("--group")? };
    let words: Vec<&str> = rest.iter().skip(1).map(String::as_str).collect();
    let mut report = Report::default();
    let result = match words.as_slice() {
        ["config", "set", key, value] => config_set(ctx, &computer, key, value, &mut report),
        _ => return None,
    };
    // What was said on the way is about files that are back to what they were now.
    let (code, report) = match result {
        Ok(()) => (0, report),
        Err(why) => {
            let mut r = Report::default();
            r.no(why);
            (1, r)
        }
    };
    Some(Output { code, stdout: report.into_text().into_bytes(), stderr: Vec::new() })
}

fn config_set(ctx: &Ctx, computer: &Computer, key: &str, value: &str, report: &mut Report) -> Result<(), String> {
    let mut all = settings::read(&ctx.home)?;
    let old = settings::get(&all, "tld", "test");
    let new = settings::check(key, value, &default_php_key(&all))?;
    let shown = new.as_str().map_or_else(|| new.to_string(), str::to_string);
    match all.as_object_mut() {
        Some(o) => o.insert(key.into(), new),
        None => return Err(format!("{} is damaged", settings::file(&ctx.home).display())),
    };
    // Dropped without `keep` (an error below), every file is as it was before.
    let mut change = Change::default();
    let user_home = std::env::var("HOME").unwrap_or_default();
    write(&mut change, &settings::file(&ctx.home), &settings::text(&all, &computer.prefix, &user_home))?;

    if matches!(key, "http_port" | "https_port" | "tld") {
        let refused = |why: String| format!("{key} was not changed: {why}");
        let tld = settings::get(&all, "tld", "test");
        let place = Place {
            home: ctx.home.to_str().ok_or("BHServe's folder has a name that can't be written into nginx's files")?.into(),
            prefix: computer.prefix.clone(),
            http: settings::port(&all, "http_port", 80),
            https: settings::port(&all, "https_port", 443),
            ports_passed_on: ports_passed_on(&ctx.home, &all),
            user: computer.user.clone(),
            group: computer.group.clone(),
        };
        Sites { home: &ctx.home, place: &place }.rewrite_all(&old, &tld, &mut change, report).map_err(refused)?;
        let main = ctx.home.join("nginx/nginx.conf");
        write(&mut change, &main, &place.nginx_main()).map_err(refused)?;
        report.ok(format!("nginx main config: {}", main.display()));
        // Swapping the two ports passes through a moment where both are the same; nginx is asked after the second.
        if place.http == place.https {
            report.warn("HTTP and HTTPS have the same port now — change one of them");
        } else if let Some(why) = nginx_complaint(&ctx.home, &computer.nginx) {
            return Err(refused(why));
        }
        report.next("reload apache");
        report.warn("restart nginx to apply (bhserve restart nginx)");
        if key == "tld" {
            report.next(format!("tld {tld}"));
            report.warn(format!("TLD changed — HTTPS certs are per-domain; re-run 'bhserve secure <name>.{tld}' per site"));
        }
    }
    change.keep();
    report.ok(format!("set {key} = {shown}"));
    Ok(())
}

/// nginx's own complaint about its files; None when they are fine or nginx isn't there.
fn nginx_complaint(home: &Path, nginx: &str) -> Option<String> {
    if !Path::new(nginx).is_file() {
        return None;
    }
    let mut c = Command::new(nginx);
    c.arg("-t").arg("-c").arg(home.join("nginx/nginx.conf")).arg("-p").arg(home.join("nginx"));
    let (said, good) = ask(c, Duration::from_secs(60), Listen::ToEndWithErrors, everything);
    complaint(&said, good)
}

fn complaint(said: &str, good: bool) -> Option<String> {
    // Its log files can belong to root (the check then ends with an error): only the settings count.
    if good || said.contains("syntax is ok") {
        return None;
    }
    let line = said.lines().find(|l| l.contains("[emerg]")).or_else(|| said.lines().last()).unwrap_or_default();
    Some(if line.trim().is_empty() { "nginx could not check its settings".into() } else { line.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nginx_says() {
        assert_eq!(complaint("nginx: configuration file x test is successful", true), None);
        assert_eq!(complaint("nginx: the configuration file x syntax is ok\nnginx: [emerg] open() \"log\" failed", false), None);
        assert_eq!(complaint("nginx: [warn] a\nnginx: [emerg] bad thing in x:3\nnginx: configuration file x test failed", false).as_deref(), Some("nginx: [emerg] bad thing in x:3"));
        assert_eq!(complaint("", false).as_deref(), Some("nginx could not check its settings"));
    }
}
