//! Where the Windows programs come from: always their makers' own builds (Windows has no Homebrew or apt). Each maker's
//! list says what is newest; where it can't be read, a version that is known to work is named here.

use crate::fetch::{is_version, json, text, As};
use serde_json::Value;
use std::cmp::Reverse;

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub url: String,
    /// The makers' checksum, where they publish one.
    pub sha: Option<String>,
}
impl Source {
    fn new(url: impl Into<String>) -> Source {
        Source { url: url.into(), sha: None }
    }
    fn with(mut self, sha: Option<&str>) -> Source {
        self.sha = sha.map(|s| s.strip_prefix("sha256:").unwrap_or(s)).filter(|s| s.len() == 64).map(str::to_string);
        self
    }
    /// MySQL's server refuses every name it doesn't know.
    pub fn who(&self) -> As {
        if self.url.starts_with("https://dev.mysql.com/") { As::Curl } else { As::BHServe }
    }
}

/// How to look at a program: the file that must be in the download, and what makes it print its version.
pub fn program(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "nginx" => ("nginx.exe", "-v"),
        "apache" => ("httpd.exe", "-v"),
        "php" => ("php.exe", "-v"),
        "mysql" | "mariadb" => ("mysqld.exe", "--version"),
        "postgresql" => ("postgres.exe", "--version"),
        "mongodb" => ("mongod.exe", "--version"),
        "redis" => ("redis-server.exe", "--version"),
        "memcached" => ("memcached.exe", "-V"),
        "mailpit" => ("mailpit.exe", "--help"),
        "fnm" => ("fnm.exe", "--version"),
        "python" => ("python.exe", "--version"),
        "mkcert" => ("mkcert.exe", "-version"),
        "cloudflared" => ("cloudflared.exe", "--version"),
        _ => return None,
    })
}

/// Which to try, one after the other. `version`: of PHP, and the series of the PostgreSQL databases that are there. An update never goes
/// back to the version named here.
pub fn sources(key: &str, version: &str, installed: bool) -> Result<Vec<Source>, String> {
    // The installed one can be newer than the version named here, and its databases too.
    let unknown = || format!("the newest version of {key} can't be found out (no connection?), nothing was changed");
    let newest = |found: Option<String>, known: &str, address: &dyn Fn(&str) -> Source| {
        let mut v: Vec<Source> = found.iter().map(|n| address(n)).collect();
        if found.as_deref() != Some(known) && !installed {
            v.push(address(known));
        }
        if v.is_empty() { Err(unknown()) } else { Ok(v) }
    };
    let github = |repo: &str, fits: &dyn Fn(&str) -> bool, else_: Source| -> Vec<Source> {
        match github(repo, fits) {
            // Older releases have no checksum in GitHub's list; for the known one it is written here.
            Some(s) if s.sha.is_none() && s.url == else_.url => vec![else_],
            Some(s) => vec![s],
            None => vec![else_],
        }
    };
    Ok(match key {
        "nginx" => {
            let page = text("https://nginx.org/en/download.html").unwrap_or_default();
            newest(highest(after(&page, "nginx-")), "1.27.4", &|v| Source::new(format!("https://nginx.org/download/nginx-{v}.zip")))?
        }
        "apache" => {
            let page = text("https://www.apachelounge.com/download/").unwrap_or_default();
            let known = "VS18/binaries/httpd-2.4.68-260617-Win64-VS18.zip".to_string();
            let link = apache(&page).or_else(|| (!installed).then_some(known)).ok_or_else(unknown)?;
            vec![Source::new(format!("https://www.apachelounge.com/download/{link}"))]
        }
        "php" => vec![php(&json("https://windows.php.net/downloads/releases/releases.json")?, version)?],
        "mariadb" => {
            let known = Source::new(mariadb_address("12.3.2")).with(Some("67347c129eb9c5923d002ea34fbfa27c60eb95d36dd73b85af2651cdeceecac5"));
            let found = mariadb();
            match found {
                Some(f) if installed || f.url == known.url => vec![f],
                Some(f) => vec![f, known],
                None if installed => return Err(unknown()),
                None => vec![known],
            }
        }
        "mysql" => {
            let address = |v: &str| {
                let series: Vec<&str> = v.split('.').take(2).collect();
                Source::new(format!("https://dev.mysql.com/get/Downloads/MySQL-{}/mysql-{v}-winx64.zip", series.join(".")))
            };
            if version.is_empty() {
                newest(end_of_life("mysql", ""), "9.7.1", &address)?
            } else {
                // MySQL can't always open the databases of an earlier first number, and never goes back.
                vec![address(&end_of_life("mysql", version).ok_or_else(|| format!("the newest MySQL {version} is unknown (no connection?)"))?)]
            }
        }
        // The number behind the version is the maker's build; 1 is the usual one.
        "postgresql" => {
            let address = |v: &str| Source::new(format!("https://get.enterprisedb.com/postgresql/postgresql-{v}-1-windows-x64-binaries.zip"));
            if version.is_empty() {
                newest(end_of_life("postgresql", ""), "16.4", &address)?
            } else {
                // PostgreSQL 19 can't open the databases of 18: an update stays in its series.
                vec![address(&end_of_life("postgresql", version).ok_or_else(|| format!("the newest PostgreSQL {version} is unknown (no connection?)"))?)]
            }
        }
        "mongodb" => {
            let known = || {
                Source::new("https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-9.0.9.zip")
                    .with(Some("ca8fc7941378a7a18aeffcdf02761b13da0d5affc87972354e42fcdb4463efb8"))
            };
            let found = json("https://downloads.mongodb.org/current.json").ok().and_then(|all| mongodb(&all));
            vec![found.or_else(|| (!installed).then(known)).ok_or_else(unknown)?]
        }
        "redis" => github("tporadowski/redis", &|n| n.starts_with("redis-x64") && n.ends_with(".zip"), Source::new(
            "https://github.com/tporadowski/redis/releases/download/v5.0.14.1/Redis-x64-5.0.14.1.zip",
        ).with(Some("018ea18a35876383cbb5f4cd0258adfc87747cf9d619bce1cf73a2e36f720ccf"))),
        "memcached" => github("jefyt/memcached-windows", &|n| n.starts_with("memcached") && n.contains("win64") && n.ends_with(".zip"), Source::new(
            "https://github.com/jefyt/memcached-windows/releases/download/1.6.8_mingw_libressl/memcached-1.6.8-win64-mingw.zip",
        ).with(Some("48ec62cef718f0d73698414b783c0e4a69821013553ca00afe0eed324eb5994b"))),
        "mkcert" => github("FiloSottile/mkcert", &|n| n.contains("windows-amd64"), Source::new(
            "https://github.com/FiloSottile/mkcert/releases/download/v1.4.4/mkcert-v1.4.4-windows-amd64.exe",
        ).with(Some("d2660b50a9ed59eada480750561c96abc2ed4c9a38c6a24d93e30e0977631398"))),
        // GitHub answers only 60 questions an hour for one network. These have the same name in every release.
        "mailpit" => github("axllent/mailpit", &|n| n == "mailpit-windows-amd64.zip", latest("axllent/mailpit", "mailpit-windows-amd64.zip")),
        "fnm" => github("Schniz/fnm", &|n| n == "fnm-windows.zip", latest("Schniz/fnm", "fnm-windows.zip")),
        "cloudflared" => github("cloudflare/cloudflared", &|n| n == "cloudflared-windows-amd64.exe", latest("cloudflare/cloudflared", "cloudflared-windows-amd64.exe")),
        // Needs no question at all. If it ever goes away: the newest of the same series.
        "python" => {
            let known = Source::new("https://github.com/astral-sh/python-build-standalone/releases/download/20250604/cpython-3.13.4%2B20250604-x86_64-pc-windows-msvc-install_only.tar.gz")
                .with(Some("2d8ccd305a35e9f56e42a3fb68fe1f9cae52da4816e0807f2763b4839f6c5c25"));
            vec![known]
        }
        _ => return Err(format!("unknown program: {key}")),
    })
}
/// Python's second try. Asked for only when it is needed: the list is long.
pub fn python_newest() -> Option<Source> {
    github("astral-sh/python-build-standalone", &|n| n.starts_with("cpython-3.13.") && n.ends_with("x86_64-pc-windows-msvc-install_only.tar.gz"))
}

// ── reading the lists ───────────────────────────────────────────────────────

fn numbers(v: &str) -> Vec<u64> {
    v.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}
fn highest<S: AsRef<str>>(all: impl IntoIterator<Item = S>) -> Option<String> {
    all.into_iter().max_by_key(|v| numbers(v.as_ref())).map(|v| v.as_ref().to_string())
}
/// Every "1.31.11" that stands right behind these words.
fn after<'a>(page: &'a str, words: &'a str) -> impl Iterator<Item = &'a str> {
    page.split(words).skip(1).filter_map(|rest| {
        let v = rest.split(|c: char| !c.is_ascii_digit() && c != '.').next()?.trim_end_matches('.');
        (is_version(v) && v.split('.').count() == 3).then_some(v)
    })
}

/// `VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip`: the newest patch, then the newest build, then the newest compiler.
fn apache(page: &str) -> Option<String> {
    let number = |s: &str| s.parse::<u64>().ok();
    let best = page.split(['"', '\'', '<', '>', ' ']).filter_map(|link| {
        let name = link.get(link.to_ascii_lowercase().find("/binaries/httpd-2.4.")?..)?.strip_prefix("/binaries/")?;
        let folder = link.get(..link.len() - name.len() - "/binaries/".len())?.rsplit('/').next()?;
        let lower = name.to_ascii_lowercase();
        let parts: Vec<&str> = lower.strip_suffix(".zip")?.split('-').collect();
        let ["httpd", version, build, "win64", vs] = parts.as_slice() else { return None };
        let compiler = number(vs.strip_prefix("vs")?)?;
        (folder.to_ascii_lowercase() == *vs).then_some(())?;
        Some(((number(version.strip_prefix("2.4.")?)?, number(build)?, compiler), format!("{folder}/binaries/{name}")))
    });
    best.max_by_key(|(n, _)| *n).map(|(_, link)| link)
}

/// The build without threads (BHServe runs PHP as FastCGI), 64 bit.
fn php(all: &Value, version: &str) -> Result<Source, String> {
    let builds = all.get(version).and_then(Value::as_object).ok_or_else(|| format!("PHP {version} is not in the list of windows.php.net (try a newer version)"))?;
    let zip = builds.iter().find(|(name, _)| name.starts_with("nts-") && name.ends_with("-x64")).and_then(|(_, b)| b.get("zip"));
    let path = zip.and_then(|z| z.get("path")?.as_str()).filter(|p| is_file_name(p));
    let path = path.ok_or_else(|| format!("windows.php.net has no 64-bit build of PHP {version}"))?;
    Ok(Source::new(format!("https://windows.php.net/downloads/releases/{path}")).with(zip.and_then(|z| z.get("sha256")?.as_str())))
}
/// It becomes part of an address.
fn is_file_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with(['.', '-']) && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

fn mariadb_address(v: &str) -> String {
    format!("https://archive.mariadb.org/mariadb-{v}/winx64-packages/mariadb-{v}-winx64.zip")
}
fn mariadb() -> Option<Source> {
    const LIST: &str = "https://downloads.mariadb.org/rest-api/mariadb/";
    let series = mariadb_series(&json(LIST).ok()?)?;
    mariadb_newest(&json(&format!("{LIST}{series}/")).ok()?)
}
fn mariadb_series(all: &Value) -> Option<String> {
    let stable = all.get("major_releases")?.as_array()?.iter().find(|r| r.get("release_status").is_some_and(|s| s == "Stable"))?;
    stable.get("release_id")?.as_str().filter(|v| is_version(v)).map(str::to_string)
}
fn mariadb_newest(series: &Value) -> Option<Source> {
    let releases = series.get("releases")?.as_object()?;
    let v = highest(releases.keys().filter(|v| is_version(v)))?;
    let name = format!("mariadb-{v}-winx64.zip");
    let files = releases.get(&v)?.get("files").and_then(Value::as_array);
    let file = files.and_then(|f| f.iter().find(|f| f.get("file_name").is_some_and(|n| n == name.as_str())));
    Some(Source::new(mariadb_address(&v)).with(file.and_then(|f| f.get("checksum")?.get("sha256sum")?.as_str())))
}

/// endoflife.date keeps the newest version of every series. `series`: only this one ("18").
fn end_of_life(product: &str, series: &str) -> Option<String> {
    end_of_life_newest(&json(&format!("https://endoflife.date/api/{product}.json")).ok()?, series)
}
fn end_of_life_newest(all: &Value, series: &str) -> Option<String> {
    let wanted = |v: &&str| is_version(v) && (series.is_empty() || v.split('.').next() == Some(series));
    highest(all.as_array()?.iter().filter_map(|c| c.get("latest")?.as_str()).filter(wanted))
}

/// One series, so that an update never jumps to the next one, which can't always read the old data.
fn mongodb(all: &Value) -> Option<Source> {
    let newest = all.get("versions")?.as_array()?.iter().find(|v| v.get("version").and_then(Value::as_str).is_some_and(|v| v.starts_with("9.0.")))?;
    let is = |d: &Value, key: &str, value: &str| d.get(key).is_some_and(|v| v == value);
    let file = newest.get("downloads")?.as_array()?.iter().find(|d| is(d, "target", "windows") && is(d, "edition", "base"))?.get("archive")?;
    let url = file.get("url")?.as_str().filter(|u| u.starts_with("https://fastdl.mongodb.org/") && u.ends_with(".zip"))?;
    let source = Source::new(url).with(file.get("sha256")?.as_str());
    source.sha.is_some().then_some(source)
}

fn latest(repo: &str, name: &str) -> Source {
    Source::new(format!("https://github.com/{repo}/releases/latest/download/{name}"))
}
/// The file of the newest release with a name that fits (in small letters).
fn github(repo: &str, fits: &dyn Fn(&str) -> bool) -> Option<Source> {
    let list = format!("https://api.github.com/repos/{repo}/releases");
    // "latest" leaves out pre-releases, and there may be nothing else.
    let latest = json(&format!("{list}/latest")).ok().and_then(|r| github_file(&r, repo, fits));
    latest.or_else(|| json(&format!("{list}?per_page=20")).ok()?.as_array()?.iter().find_map(|r| github_file(r, repo, fits)))
}
fn github_file(release: &Value, repo: &str, fits: &dyn Fn(&str) -> bool) -> Option<Source> {
    let mut files: Vec<&Value> = release.get("assets")?.as_array()?.iter().collect();
    let name = |a: &Value| a.get("name").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    files.retain(|a| fits(&name(a)));
    // Of several versions in one release: the newest.
    files.sort_by_key(|a| Reverse(name(a).split('-').nth(1).map(|v| numbers(v.split('+').next().unwrap_or_default()))));
    let file = files.first()?;
    let url = file.get("browser_download_url")?.as_str().filter(|u| u.starts_with(&format!("https://github.com/{repo}/releases/download/")))?;
    Some(Source::new(url).with(file.get("digest").and_then(Value::as_str)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "ca8fc7941378a7a18aeffcdf02761b13da0d5affc87972354e42fcdb4463efb8";

    #[test]
    fn versions_in_a_page() {
        let page = r#"<a href="/download/nginx-1.28.3.zip">nginx-1.28.3</a> nginx-1.31.9.zip nginx-1.31.11.zip nginx-1.9 nginx-x nginx-1.99.0.1"#;
        assert_eq!(highest(after(page, "nginx-")).as_deref(), Some("1.31.11"));
        assert_eq!(highest(after("nothing", "nginx-")), None);
    }

    #[test]
    fn apaches_page() {
        let page = r#"<a href="/download/VS17/binaries/httpd-2.4.72-261209-Win64-VS17.zip"> <a href="VS18/binaries/httpd-2.4.9-270101-Win64-VS18.zip">
            <a href="/download/VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"> <a href="VS18/binaries/httpd-2.4.99-261209-win32-vs18.zip">
            <a href="https://evil.example/VS18/../binaries/httpd-2.4.99-1-Win64-VS18.zip"> <a href="VS18/binaries/httpd-2.4.99-261209-Win64-VS18.zip.txt">"#;
        assert_eq!(apache(page).as_deref(), Some("VS18/binaries/httpd-2.4.72-261209-Win64-VS18.zip"));
        assert_eq!(apache(""), None);
    }

    #[test]
    fn phps_list() {
        let all = json!({"8.4": {"version": "8.4.29", "ts-vs17-x64": {"zip": {"path": "ts.zip"}}, "nts-vs17-x86": {"zip": {"path": "x86.zip"}},
            "nts-vs17-x64": {"zip": {"path": "php-8.4.29-nts-Win32-vs17-x64.zip", "sha256": SHA}}}, "8.9": {"nts-vs17-x64": {"zip": {"path": "../x.zip"}}}});
        let s = php(&all, "8.4").unwrap();
        assert_eq!((s.url.as_str(), s.sha.as_deref()), ("https://windows.php.net/downloads/releases/php-8.4.29-nts-Win32-vs17-x64.zip", Some(SHA)));
        assert!(php(&all, "7.0").is_err() && php(&all, "8.9").is_err());
    }

    #[test]
    fn databases() {
        let all = json!({"major_releases": [{"release_id": "13.2", "release_status": "RC"}, {"release_id": "13.1", "release_status": "Stable"}, {"release_id": "12.3", "release_status": "Stable"}]});
        assert_eq!(mariadb_series(&all).as_deref(), Some("13.1"));
        let series = json!({"releases": {"13.1.9": {}, "13.1.10": {"files": [{"file_name": "x"}, {"file_name": "mariadb-13.1.10-winx64.zip", "checksum": {"sha256sum": SHA}}]}}});
        let s = mariadb_newest(&series).unwrap();
        assert_eq!((s.url, s.sha.as_deref()), (mariadb_address("13.1.10"), Some(SHA)));
        let all = json!([{"latest": "19.0"}, {"latest": "18.7"}, {"latest": "9.7.1"}, {"latest": "18.x/../y"}, {}]);
        assert_eq!(["", "18", "9", "1"].map(|s| end_of_life_newest(&all, s)), [Some("19.0".into()), Some("18.7".into()), Some("9.7.1".into()), None]);
        let file = |url: &str, sha: &str| json!({"versions": [{"version": "9.1.0"}, {"version": "9.0.9", "downloads": [{"target": "windows", "edition": "enterprise"},
            {"target": "windows", "edition": "base", "archive": {"url": url, "sha256": sha}}]}]});
        assert!(mongodb(&file("https://fastdl.mongodb.org/windows/a.zip", SHA)).is_some());
        assert!(mongodb(&file("https://evil.example/a.zip", SHA)).is_none() && mongodb(&file("https://fastdl.mongodb.org/a.zip", "")).is_none());
        assert_eq!(Source::new("https://dev.mysql.com/get/x").who(), As::Curl);
    }

    #[test]
    fn githubs_list() {
        let file = |name: &str, digest: Value| json!({"name": name, "digest": digest, "browser_download_url": format!("https://github.com/a/b/releases/download/v1/{name}")});
        let release = json!({"assets": [file("a.zip", Value::Null), file("cpython-3.13.4+1-x.gz", Value::Null), file("cpython-3.13.12+1-x.gz", json!(format!("sha256:{SHA}")))]});
        let s = github_file(&release, "a/b", &|n| n.starts_with("cpython")).unwrap();
        assert!(s.url.contains("3.13.12") && s.sha.as_deref() == Some(SHA));
        assert_eq!(github_file(&release, "a/b", &|n| n == "a.zip").unwrap().sha, None);
        assert!(github_file(&release, "other/b", &|_| true).is_none() && github_file(&json!([]), "a/b", &|_| true).is_none());
    }

    /// Asks the makers' servers: cargo test -p bhserve-core every_address -- --ignored --nocapture
    #[test]
    #[ignore = "needs the internet"]
    fn every_address_is_there() {
        let mut keys = vec![("php", "8.1"), ("php", "8.5"), ("postgresql", "18")];
        keys.extend(["nginx", "apache", "mysql", "mariadb", "postgresql", "mongodb", "redis", "memcached", "mailpit", "fnm", "python", "mkcert", "cloudflared"].map(|k| (k, "")));
        std::thread::scope(|s| {
            for (key, version) in keys {
                s.spawn(move || {
                    assert!(program(key).is_some(), "{key}");
                    for source in sources(key, version, false).unwrap() {
                        let agent = if source.who() == As::Curl { vec![] } else { vec!["-A", "BHServe"] };
                        let there = std::process::Command::new("curl").args(["-fsSL", "-r", "0-99", "-o", "/dev/null"]).args(agent).arg(&source.url).status().unwrap().success();
                        println!("{key} {} {}", source.url, source.sha.as_deref().unwrap_or("(no checksum)"));
                        assert!(there, "{}", source.url);
                    }
                });
            }
        });
        println!("python, second try: {:?}", python_newest().unwrap());
    }
}
