//! The file half of the commands that change something, on macOS and Linux. The old engine calls it, never a person:
//!   bhserve-engine _files --prefix P --nginx FILE --user U --group G -- config set tld devbox
//! It writes files and nothing else; databases are in [`crate::db`], the servers are the old engine's half (see [`crate::report`]).

use crate::change::Change;
use crate::processes::{ask, everything, output_of, Listen};
use crate::report::Report;
use crate::site_change::Changing;
use crate::sites::{write, Sites};
use crate::unix::{default_php_key, ports_passed_on};
use crate::vhost::Place;
use crate::{certs::Certs, settings, setup, tools, Ctx, Output};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// What the old engine knows about this computer.
struct Computer {
    prefix: String,
    nginx: String,
    user: String,
    group: String,
}

fn user_home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

impl Computer {
    fn place(&self, ctx: &Ctx, all: &Value) -> Result<Place, String> {
        Ok(Place {
            home: ctx.home.to_str().ok_or("BHServe's folder has a name that can't be written into nginx's files")?.into(),
            prefix: self.prefix.clone(),
            http: settings::port(all, "http_port", 80),
            https: settings::port(all, "https_port", 443),
            ports_passed_on: ports_passed_on(&ctx.home, all),
            user: self.user.clone(),
            group: self.group.clone(),
        })
    }
    fn sites<'a>(&self, ctx: &'a Ctx, all: &Value, place: &'a Place) -> Sites<'a> {
        Sites { home: &ctx.home, place, folder: settings::get(all, "sites_root", &format!("{}/BHServe/www", user_home())) }
    }
}

/// None: not a command that has moved, the old engine does all of it.
pub fn run(ctx: &Ctx, args: &[String]) -> Option<Output> {
    let split = args.iter().position(|a| a == "--")?;
    let (options, rest) = args.split_at(split);
    let option = |name: &str| options.windows(2).find_map(|w| matches!(w, [n, _] if n == name).then(|| w.last().cloned())?);
    let computer = Computer { prefix: option("--prefix")?, nginx: option("--nginx")?, user: option("--user")?, group: option("--group")? };
    let words: Vec<&str> = rest.iter().skip(1).map(String::as_str).collect();
    let mut report = Report::default();
    // One at a time: two of them would each write files made from what the other is just changing.
    let _one = match lock(ctx) {
        Ok(f) => f,
        Err(e) => {
            report.no(format!("another change of BHServe can't be waited for: {e}"));
            return Some(Output { code: 1, stdout: report.into_text().into_bytes(), stderr: Vec::new() });
        }
    };
    let by = option("--by").unwrap_or_default();
    let mut change = Change::default();
    let result = match removing(ctx, &by) {
        Some(site) if !matches!(words.as_slice(), ["site", "plan", ..]) => Err(being_removed(&site)),
        _ => match words.as_slice() {
            ["config", "set", key, value] => config_set(ctx, &computer, key, value, &mut change, &mut report),
            ["tool", words @ ..] => tool(ctx, words, &mut change, &mut report)?,
            ["site", words @ ..] => site(ctx, &computer, words, &by, &mut change, &mut report)?,
            ["cert", words @ ..] => cert(ctx, &computer, &option("--mkcert").unwrap_or_default(), words, &mut change, &mut report)?,
            ["init"] => setup::init(ctx, &computer.prefix, &user_home(), &mut change, &mut report)
                .and_then(|()| nginx_files(ctx, &computer, false, &mut change, &mut report)),
            // Without readable settings the old engine takes the usual ones, so that nginx still starts.
            ["nginx", _] if settings::read(&ctx.home).is_err() => return None,
            ["nginx", what @ ("main" | "all")] => nginx_files(ctx, &computer, *what == "all", &mut change, &mut report),
            _ => return None,
        },
    };
    let code = match result {
        Ok(()) => {
            change.keep();
            0
        }
        Err(why) => {
            let left = change.undo();
            // What was said on the way is about files that are back to what they were now.
            report = Report::default();
            report.no(why);
            if left.is_empty() {
                1
            } else {
                report.no(format!("these files could not be put back as they were: {}", left.join(", ")));
                2
            }
        }
    };
    Some(Output { code, stdout: report.into_text().into_bytes(), stderr: Vec::new() })
}

/// While the old engine deletes a site's database and folder, no other command may make something that would go with
/// them: a site of the same name, or one that uses the same folder or database. This file says which site and who.
fn removing_file(home: &Path) -> PathBuf {
    home.join("run/removing")
}
/// The site another command, still running, is deleting.
pub fn removing(ctx: &Ctx, by: &str) -> Option<String> {
    let marker = removing_file(&ctx.home);
    let text = crate::files::text(&marker)?;
    let (pid, site) = text.trim_end().split_once(' ')?;
    let number = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit());
    if pid == by || !number {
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

fn site(ctx: &Ctx, computer: &Computer, words: &[&str], by: &str, change: &mut Change, report: &mut Report) -> Option<Result<(), String>> {
    let read = settings::read(&ctx.home).and_then(|all| computer.place(ctx, &all).map(|place| (all, place)));
    let (all, place) = match read {
        Ok(r) => r,
        Err(e) => return Some(Err(e)),
    };
    let sites = computer.sites(ctx, &all, &place);
    // "plan-purge": the plan that is carried out next. From here to "forget" nobody else changes a site.
    let (words, purge) = match words {
        ["plan-purge", name] => (["plan", *name].to_vec(), Some(*name)),
        words => (words.to_vec(), None),
    };
    let done = Changing { sites: &sites, tld: settings::get(&all, "tld", "test"), default_php: default_php_key(&all), user_home: user_home(), change, report }.run(&words)?;
    let marker = removing_file(&ctx.home);
    Some(done.and_then(|()| match (purge, words.first()) {
        (Some(name), _) => write(change, &marker, &format!("{by} {name}\n")),
        (None, Some(&"forget")) => change.remove(&marker).map_err(|e| format!("could not delete {}: {e}", marker.display())),
        _ => Ok(()),
    }))
}

fn cert(ctx: &Ctx, computer: &Computer, mkcert: &str, words: &[&str], change: &mut Change, report: &mut Report) -> Option<Result<(), String>> {
    let read = settings::read(&ctx.home).and_then(|all| computer.place(ctx, &all).map(|place| (all, place)));
    let (all, place) = match read {
        Ok(r) => r,
        Err(e) => return Some(Err(e)),
    };
    Certs { sites: &computer.sites(ctx, &all, &place), tld: &settings::get(&all, "tld", "test"), mkcert, change, report }.run(words)
}

/// nginx's main file; `sites`: also the addresses in the sites' files, as before every start.
fn nginx_files(ctx: &Ctx, computer: &Computer, sites: bool, change: &mut Change, report: &mut Report) -> Result<(), String> {
    let place = computer.place(ctx, &settings::read(&ctx.home)?)?;
    setup::nginx_main(ctx, &place, change, report)?;
    if sites { setup::addresses(ctx, &place, change, report) } else { Ok(()) }
}

/// The login files of a web tool.
fn tool(ctx: &Ctx, words: &[&str], change: &mut Change, report: &mut Report) -> Option<Result<(), String>> {
    Some(match words {
        ["phpmyadmin", socket, template] => tools::phpmyadmin(&ctx.home, socket, template, change).map(|there| {
            if there {
                report.ok(format!("phpMyAdmin: automatic sign-on as root, real Log out (socket: {socket})"));
            }
        }),
        ["adminer", socket, template, postgres, mongo] => tools::adminer(&ctx.home, socket, template, postgres, *mongo == "mongo", change),
        _ => return None,
    })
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
        let place = computer.place(ctx, &all)?;
        computer.sites(ctx, &all, &place).rewrite_all(&old, &tld, change, report).map_err(refused)?;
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
