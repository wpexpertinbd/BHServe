//! The file half of the commands that change something, on macOS and Linux: `config set`, `site …`, `cert …`, the login
//! files of the web tools. One change is made whole or not at all. It writes files and nothing else; what the servers have
//! to do after it is in its report (`Work::files` in commands.rs).

use crate::change::Change;
use crate::processes::{ask, everything, output_of, Listen};
use crate::programs::Computer;
use crate::report::Report;
use crate::site_change::Changing;
use crate::sites::{write, Sites};
use crate::unix::{default_php_key, place};
use crate::vhost::Place;
use crate::{certs::Certs, settings, setup, tools, Ctx};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub fn user_home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

fn sites_of<'a>(ctx: &'a Ctx, all: &Value, place: &'a Place) -> Sites<'a> {
    Sites { home: &ctx.home, place, folder: settings::get(all, "sites_root", &format!("{}/BHServe/www", user_home())) }
}

/// Was it done, and what is there to say? One that was refused left everything as it was.
pub fn run(ctx: &Ctx, computer: &Computer, mkcert: &str, words: &[&str]) -> (bool, Report) {
    let mut report = Report::default();
    // One at a time: two of them would each write files made from what the other is just changing.
    let _one = match lock(ctx) {
        Ok(f) => f,
        Err(e) => {
            report.no(format!("another change of BHServe can't be waited for: {e}"));
            return (false, report);
        }
    };
    let mut change = Change::default();
    let result = match removing(ctx) {
        Some(site) if !matches!(words, ["site", "plan", ..]) => Err(being_removed(&site)),
        _ => match words {
            ["config", "set", key, value] => config_set(ctx, computer, key, value, &mut change, &mut report),
            ["tool", words @ ..] => tool(ctx, words, &mut change, &mut report),
            ["site", words @ ..] => site(ctx, computer, words, &mut change, &mut report),
            ["cert", words @ ..] => cert(ctx, computer, mkcert, words, &mut change, &mut report),
            ["init"] => init(ctx, computer, &mut change, &mut report),
            _ => Err(unknown(words)),
        },
    };
    let Err(why) = result else {
        change.keep();
        return (true, report);
    };
    let left = change.undo();
    // What was said on the way is about files that are back to what they were now.
    report = Report::default();
    report.no(why);
    if !left.is_empty() {
        report.no(format!("these files could not be put back as they were: {}", left.join(", ")));
    }
    (false, report)
}
fn unknown(words: &[&str]) -> String {
    format!("BHServe does not know this step: {}", words.join(" "))
}

/// While a site's database and folder are deleted, no other command may make something that would go with
/// them: a site of the same name, or one that uses the same folder or database. This file says which site and who.
fn removing_file(home: &Path) -> PathBuf {
    home.join("run/removing")
}
/// The site another command, still running, is deleting.
pub fn removing(ctx: &Ctx) -> Option<String> {
    let marker = removing_file(&ctx.home);
    let text = crate::files::text(&marker)?;
    let (pid, site) = text.trim_end().split_once(' ')?;
    let number = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit());
    if pid == std::process::id().to_string() || !number {
        return None;
    }
    // Older than the marker, or its number belongs to another program by now.
    let runs = Duration::from_secs(seconds(&output_of("ps", &["-o", "etime=", "-p", pid]))?);
    let marked = std::fs::metadata(&marker).and_then(|m| m.modified()).ok()?.elapsed().unwrap_or_default();
    (runs + Duration::from_secs(2) >= marked).then(|| site.to_string())
}
/// `[[days-]hours:]minutes:seconds`
fn seconds(etime: &str) -> Option<u64> {
    let (days, time) = etime.trim().split_once('-').unwrap_or(("0", etime.trim()));
    let time = time.split(':').try_fold(0, |all, part| Some(all * 60 + part.parse::<u64>().ok()?))?;
    Some(days.parse::<u64>().ok()? * 86400 + time)
}

pub fn being_removed(site: &str) -> String {
    format!("BHServe is deleting the site {site} right now. Try again when that is done")
}

pub fn lock(ctx: &Ctx) -> std::io::Result<std::fs::File> {
    crate::files::lock(&ctx.home, "files.lock")
}

fn site(ctx: &Ctx, computer: &Computer, words: &[&str], change: &mut Change, report: &mut Report) -> Result<(), String> {
    let all = settings::read(&ctx.home)?;
    let place = place(&ctx.home, &all, computer)?;
    let sites = sites_of(ctx, &all, &place);
    // "plan-purge": the plan that is carried out next. From here to "forget" nobody else changes a site.
    let (words, purge) = match words {
        ["plan-purge", name] => (["plan", *name].to_vec(), Some(*name)),
        words => (words.to_vec(), None),
    };
    let mut changing = Changing { sites: &sites, tld: settings::get(&all, "tld", "test"), default_php: default_php_key(&all), user_home: user_home(), change, report };
    changing.run(&words).unwrap_or_else(|| Err(unknown(&words)))?;
    let marker = removing_file(&ctx.home);
    match (purge, words.first()) {
        (Some(name), _) => write(change, &marker, &format!("{} {name}\n", std::process::id())),
        (None, Some(&"forget")) => change.remove(&marker).map_err(|e| format!("could not delete {}: {e}", marker.display())),
        _ => Ok(()),
    }
}

fn cert(ctx: &Ctx, computer: &Computer, mkcert: &str, words: &[&str], change: &mut Change, report: &mut Report) -> Result<(), String> {
    let all = settings::read(&ctx.home)?;
    let place = place(&ctx.home, &all, computer)?;
    let mut certs = Certs { sites: &sites_of(ctx, &all, &place), tld: &settings::get(&all, "tld", "test"), mkcert, change, report };
    certs.run(words).unwrap_or_else(|| Err(unknown(words)))
}

/// The folders, the settings, and nginx's main file.
fn init(ctx: &Ctx, computer: &Computer, change: &mut Change, report: &mut Report) -> Result<(), String> {
    setup::init(ctx, &computer.prefix, &user_home(), change, report)?;
    setup::nginx_main(ctx, &place(&ctx.home, &settings::read(&ctx.home)?, computer)?, change, report)
}

/// The login files of a web tool.
fn tool(ctx: &Ctx, words: &[&str], change: &mut Change, report: &mut Report) -> Result<(), String> {
    match words {
        ["phpmyadmin", socket, template] => tools::phpmyadmin(&ctx.home, socket, template, true, change).map(|there| {
            if there {
                report.ok(format!("phpMyAdmin: automatic sign-on as root, real Log out (socket: {socket})"));
            }
        }),
        ["adminer", socket, template, postgres, mongo] => tools::adminer(&ctx.home, socket, template, postgres, *mongo == "mongo", change),
        _ => Err(unknown(words)),
    }
}

fn config_set(ctx: &Ctx, computer: &Computer, key: &str, value: &str, change: &mut Change, report: &mut Report) -> Result<(), String> {
    let mut all = settings::read(&ctx.home)?;
    let old = settings::get(&all, "tld", "test");
    let new = settings::check(key, value, &default_php_key(&all))?;
    let shown = new.as_str().map_or_else(|| new.to_string(), str::to_string);
    match all.as_object_mut() {
        Some(o) => o.insert(key.into(), new),
        None => return Err(format!("{} is damaged", settings::file(&ctx.home).display())),
    };
    write(change, &settings::file(&ctx.home), &settings::text(&all, &computer.prefix, &user_home()))?;

    if matches!(key, "http_port" | "https_port" | "tld") {
        let refused = |why: String| format!("{key} was not changed: {why}");
        let tld = settings::get(&all, "tld", "test");
        let place = place(&ctx.home, &all, computer)?;
        sites_of(ctx, &all, &place).rewrite_all(&old, &tld, change, report).map_err(refused)?;
        let main = ctx.home.join("nginx/nginx.conf");
        write(change, &main, &place.nginx_main()).map_err(refused)?;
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
    report.ok(format!("set {key} = {shown}"));
    Ok(())
}

/// nginx's own complaint about its files; None when they are fine or nginx isn't there.
pub fn nginx_complaint(home: &Path, nginx: &str) -> Option<String> {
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
    fn how_long_a_program_runs() {
        for (text, want) in [(" 00:07\n", Some(7)), ("01:02:03", Some(3723)), ("2-01:00:00", Some(176_400)), ("", None), ("x", None)] {
            assert_eq!(seconds(text), want, "{text:?}");
        }
    }

    #[test]
    fn what_nginx_says() {
        assert_eq!(complaint("nginx: configuration file x test is successful", true), None);
        assert_eq!(complaint("nginx: the configuration file x syntax is ok\nnginx: [emerg] open() \"log\" failed", false), None);
        assert_eq!(complaint("nginx: [warn] a\nnginx: [emerg] bad thing in x:3\nnginx: configuration file x test failed", false).as_deref(), Some("nginx: [emerg] bad thing in x:3"));
        assert_eq!(complaint("", false).as_deref(), Some("nginx could not check its settings"));
    }
}
