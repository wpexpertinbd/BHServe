//! `config/bhserve.json` on macOS and Linux: read it, check a new value, make its new text.

use crate::files;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub fn file(home: &Path) -> PathBuf {
    home.join("config/bhserve.json")
}

/// Up to 2.0.2 a port could be saved as 080, which is not a number in JSON.
pub fn read(home: &Path) -> Result<Value, String> {
    let file = file(home);
    let text = files::bytes(&file).map_err(|e| format!("{} can't be read: {e}", file.display()))?;
    let text = String::from_utf8_lossy(&text);
    let fixed: Vec<String> = text.lines().map(without_zeros).collect();
    serde_json::from_str(&fixed.join("\n")).map_err(|e| format!("{} is damaged: {e}", file.display()))
}
fn without_zeros(line: &str) -> String {
    match line.split_once("_port\": ") {
        Some((a, b)) if b.trim_start_matches('0').starts_with(|c: char| c.is_ascii_digit()) => format!("{a}_port\": {}", b.trim_start_matches('0')),
        _ => line.to_string(),
    }
}

/// A value as text; empty and missing are the same.
pub fn get(settings: &Value, key: &str, default: &str) -> String {
    match settings.get(key) {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => default.to_string(),
    }
}
pub fn port(settings: &Value, key: &str, default: u16) -> u16 {
    get(settings, key, "").parse().ok().filter(|p| *p > 0).unwrap_or(default)
}

/// "8.4", "php@8.4" and "php" as the key of that PHP.
pub fn php_key(v: &str) -> String {
    if v == "php" || v.starts_with("php@") { v.to_string() } else { format!("php@{v}") }
}
pub fn is_php_key(key: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    key == "php" || key.strip_prefix("php@").and_then(|v| v.split_once('.')).is_some_and(|(a, b)| number(a) && number(b))
}

/// Is this value allowed? It comes back as it will be saved. These go into nginx's files, so they are read strictly.
/// `default_php`: what "" and "default" mean.
pub fn check(key: &str, value: &str, default_php: &str) -> Result<Value, String> {
    let refuse = |why: &str| Err(why.to_string());
    match key {
        "http_port" | "https_port" => {
            let digits = (1..=9).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit());
            match value.parse::<u32>() {
                Ok(p) if digits && (1..=65535).contains(&p) => Ok(json!(p)),
                _ => Err(format!("{key} must be a port number (1-65535)")),
            }
        }
        "tld" => {
            let good = value.starts_with(|c: char| c.is_ascii_lowercase()) && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !good || value.len() > 63 || value.ends_with('-') {
                return refuse("tld must be lowercase letters/digits/hyphen");
            }
            // macOS would send all of this ending to this computer, and refuses that for the ones of the internet.
            if cfg!(target_os = "macos") && !bhserve_admin::tasks::is_tld(value) {
                return Err(format!("'{value}' can't be the ending of your sites: it belongs to the internet"));
            }
            Ok(json!(value))
        }
        "sites_root" if value.is_empty() => refuse("sites_root cannot be empty"),
        "sites_root" if !value.starts_with('/') => refuse("sites_root must be an absolute path"),
        "sites_root" if value.contains(|c: char| "\"\\;{}$".contains(c) || c.is_control()) => {
            refuse("sites_root must not contain \" \\ ; { } $ or control characters (newline, tab…)")
        }
        "sites_root" => Ok(json!(value)),
        "default_php" => {
            let k = php_key(if matches!(value, "" | "default") { default_php } else { value });
            if is_php_key(&k) { Ok(json!(k)) } else { refuse("default_php must look like 8.4 or php@8.4") }
        }
        "default_web" if matches!(value, "nginx" | "apache") => Ok(json!(value)),
        "default_web" => refuse("default_web must be nginx|apache"),
        "autostart" if matches!(value, "true" | "false") => Ok(json!(value == "true")),
        "autostart" => refuse("autostart must be true|false"),
        _ => Err(format!("unknown/uneditable key: {key}")),
    }
}

/// The whole file with these settings, one per line (versions up to 2.7 read it line by line). What it does not know, such
/// as a setting of a newer version, stays.
pub fn text(settings: &Value, prefix: &str, user_home: &str) -> String {
    let ports = |k: &str, d: u16| json!(port(settings, k, d));
    let known: [(&str, Value); 8] = [
        ("tld", json!(get(settings, "tld", "test"))),
        ("http_port", ports("http_port", 80)),
        ("https_port", ports("https_port", 443)),
        ("default_php", json!(get(settings, "default_php", "8.5"))),
        ("default_web", json!(get(settings, "default_web", "nginx"))),
        ("brew_prefix", json!(get(settings, "brew_prefix", prefix))),
        ("sites_root", json!(get(settings, "sites_root", &format!("{user_home}/BHServe/www")))),
        ("autostart", json!(get(settings, "autostart", "false") == "true")),
    ];
    let none = Map::new();
    let others = settings.as_object().unwrap_or(&none).iter().filter(|(k, _)| known.iter().all(|(n, _)| n != k));
    let lines: Vec<String> =
        known.iter().map(|(k, v)| (*k, v)).chain(others.map(|(k, v)| (k.as_str(), v))).map(|(k, v)| format!("  {}: {v}", json!(k))).collect();
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_port_with_zeros_is_a_number() {
        assert_eq!(without_zeros("  \"http_port\": 08080,"), "  \"http_port\": 8080,");
        assert_eq!(without_zeros("  \"http_port\": 0,"), "  \"http_port\": 0,");
        assert_eq!(without_zeros("  \"tld\": \"00\""), "  \"tld\": \"00\"");
    }

    #[test]
    fn values_are_read_strictly() {
        for (k, v, want) in [
            ("http_port", "08080", json!(8080)),
            ("https_port", "65535", json!(65535)),
            ("tld", "dev-box1", json!("dev-box1")),
            ("sites_root", "/a b/ünï@x", json!("/a b/ünï@x")),
            ("default_php", "8.4", json!("php@8.4")),
            ("default_php", "php@8.4", json!("php@8.4")),
            ("default_php", "php", json!("php")),
            ("default_php", "", json!("php@8.5")),
            ("default_web", "apache", json!("apache")),
            ("autostart", "true", json!(true)),
        ] {
            assert_eq!(check(k, v, "8.5"), Ok(want), "{k} {v:?}");
        }
        for (k, v) in [
            ("http_port", "0"), ("http_port", "65536"), ("http_port", ""), ("http_port", "+80"), ("http_port", "80;"), ("http_port", "0000000080"),
            ("tld", ""), ("tld", "Test"), ("tld", "1x"), ("tld", "a.b"), ("tld", "a\n"), ("tld", "é"),
            ("sites_root", ""), ("sites_root", "www"), ("sites_root", "/a;b"), ("sites_root", "/a\"b"), ("sites_root", "/a\nb"), ("sites_root", "/$x"),
            ("default_php", "8"), ("default_php", "8.4;x"), ("default_php", "php@8.4.1"), ("default_php", "php8.4"), ("default_php", "../8.4"),
            ("default_web", "ols"), ("autostart", "yes"), ("brew_prefix", "/x"), ("", "x"),
        ] {
            assert!(check(k, v, "8.5").is_err(), "{k} {v:?}");
        }
    }

    #[test]
    fn nothing_is_lost_when_it_is_saved() {
        let s = json!({"tld": "devbox", "http_port": 8080, "sites_root": "/a \"b\"", "autostart": "true", "new_one": {"x": [1]}});
        let t = text(&s, "/opt/homebrew", "/Users/me");
        assert_eq!(
            t,
            "{\n  \"tld\": \"devbox\",\n  \"http_port\": 8080,\n  \"https_port\": 443,\n  \"default_php\": \"8.5\",\n  \"default_web\": \"nginx\",\n  \"brew_prefix\": \"/opt/homebrew\",\n  \"sites_root\": \"/a \\\"b\\\"\",\n  \"autostart\": true,\n  \"new_one\": {\"x\":[1]}\n}\n"
        );
        assert!(serde_json::from_str::<Value>(&t).is_ok());
    }
}
