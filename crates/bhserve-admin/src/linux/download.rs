//! Downloads of root: into a folder only root can look into, over https, and compared with the makers' checksum.

use crate::system::{asked, program, warn, Private};
use super::{no, Failed};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

const SAFE: [&str; 10] = ["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "30", "--retry", "3"];

/// A small page or list.
pub fn text(url: &str) -> Option<String> {
    let out = program("curl").args(SAFE).args(["--max-time", "40", "--max-filesize", "16777216", "--", url]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn file(url: &str, to: &str) -> Result<(), Failed> {
    let (why, good) = said_by_curl(&["--speed-limit", "2048", "--speed-time", "30", "-o", to, "--", url]);
    if good && std::fs::metadata(to).is_ok_and(|m| m.len() > 0) { Ok(()) } else { no(format!("download failed: {}", why.trim())) }
}
fn said_by_curl(more: &[&str]) -> (String, bool) {
    let all: Vec<&str> = SAFE.iter().chain(more).copied().collect();
    asked("curl", &all)
}

pub fn sha256(file: impl AsRef<Path>) -> std::io::Result<[u8; 32]> {
    let (mut f, mut sum, mut part) = (std::fs::File::open(file)?, Sha256::new(), vec![0; 1 << 16]);
    loop {
        match f.read(&mut part)? {
            0 => return Ok(sum.finalize().into()),
            n => sum.update(part.get(..n).unwrap_or_default()),
        }
    }
}
pub fn hex(sum: &[u8]) -> String {
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file of the newest release on GitHub.
pub fn newest_from_github(of: &str, name: &str, d: &Private) -> Result<String, Failed> {
    let to = d.path(name);
    let list = text(&format!("https://api.github.com/repos/{of}/releases/latest"));
    match list.as_deref().and_then(|l| asset(l, of, name)) {
        Some((url, Some(sum))) => {
            file(&url, &to)?;
            match sha256(&to) {
                Ok(s) if hex(&s) == sum => Ok(to),
                _ => no(format!("{name} is not the file its makers published (its checksum is another one) — it was not installed")),
            }
        }
        // GitHub answers this question only sixty times an hour for one address of the internet.
        _ => {
            file(&format!("https://github.com/{of}/releases/latest/download/{name}"), &to)?;
            warn(format!("GitHub did not say {name}'s checksum: only its secure connection vouches for it"));
            Ok(to)
        }
    }
}
fn asset(list: &str, of: &str, name: &str) -> Option<(String, Option<String>)> {
    let list: serde_json::Value = serde_json::from_str(list).ok()?;
    let a = list.get("assets")?.as_array()?.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?;
    let url = a.get("browser_download_url")?.as_str()?;
    let sum = a.get("digest").and_then(|d| d.as_str()?.strip_prefix("sha256:")).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    (url.starts_with(&format!("https://github.com/{of}/releases/download/")) && url.ends_with(&format!("/{name}")) && !url.contains("..")).then(|| (url.into(), sum.map(str::to_ascii_lowercase)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_makers_own_file() {
        let sum = "ab".repeat(32);
        let list = |url: &str, digest: &str| format!(r#"{{"assets":[{{"name":"other"}},{{"name":"x.zip","browser_download_url":"{url}","digest":"{digest}"}}]}}"#);
        let good = "https://github.com/a/b/releases/download/v1/x.zip";
        assert_eq!(asset(&list(good, &format!("sha256:{sum}")), "a/b", "x.zip"), Some((good.into(), Some(sum))));
        assert_eq!(asset(&list(good, "md5:1"), "a/b", "x.zip"), Some((good.into(), None)));
        for bad in ["https://github.com/c/d/releases/download/v1/x.zip", "https://github.com/a/b/releases/download/../../../c/x.zip", "http://github.com/a/b/releases/download/v1/x.zip"] {
            assert_eq!(asset(&list(bad, ""), "a/b", "x.zip"), None, "{bad}");
        }
    }
}
