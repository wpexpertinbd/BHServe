//! `logs --list` and `logs [name] [lines]`.

use crate::{files, Ctx, Output, NOT_INITIALIZED};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub fn run(ctx: &Ctx, args: &[String]) -> Output {
    let arg = |i: usize, default: &'static str| args.get(i).map(String::as_str).filter(|a| !a.is_empty()).unwrap_or(default);
    let list = arg(0, "") == "--list" || (cfg!(windows) && arg(0, "") == "list");
    // Before the first setup Windows has an empty list, the others refuse. It always was like that.
    if !ctx.initialized() && !(list && cfg!(windows)) {
        return Output::error(NOT_INITIALIZED);
    }
    let dir = ctx.home.join("logs");
    if list {
        return Output::text(format!("{}\n", serde_json::Value::from(names(&dir))));
    }
    let name = arg(0, "nginx-error.log");
    if name.contains('/') || name.contains("..") || (cfg!(windows) && name.contains(['\\', ':'])) {
        return Output::error("invalid log name");
    }
    let lines = arg(1, "200");
    let lines = match lines.parse::<usize>() {
        Ok(n) if lines.bytes().all(|b| b.is_ascii_digit()) => n,
        _ if cfg!(windows) => 200,
        _ => return Output::error(&format!("'{lines}' is not a number of lines — bhserve logs [file.log|--list] [lines]")),
    };
    let mut file = dir.join(name);
    if cfg!(windows) && !file.is_file() {
        file = dir.join(windows_name(name));
    }
    if !file.is_file() {
        let pad = if cfg!(windows) { "    " } else { "" };
        return Output::text(format!("{pad}(no log yet: {name})\n"));
    }
    match tail(&file, lines) {
        Ok(stdout) => Output { code: 0, stdout, stderr: Vec::new() },
        Err(e) => Output::error(&format!("{name} can't be read: {e}")),
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    if cfg!(windows) {
        v.retain(|n| n.to_lowercase().ends_with(".log") && !dir.join(n).is_dir());
        v.sort_by_key(|n| n.to_lowercase());
    } else {
        v.retain(|n| n.ends_with(".log") && !n.starts_with('.'));
        v.sort();
    }
    v
}

/// The app asks for the macOS and Linux names of the Node and Python logs.
fn windows_name(name: &str) -> String {
    let Some(base) = name.strip_suffix(".log") else { return name.into() };
    if let Some(n) = base.strip_prefix("node-") {
        for (short, long) in [("-fe", "-frontend"), ("-be", "-backend")] {
            if let Some(site) = n.strip_suffix(short).filter(|s| !s.is_empty()) {
                return format!("nodesite-{site}{long}.log");
            }
        }
    }
    match base.strip_prefix("py-") {
        Some(site) if !site.is_empty() => format!("pysite-{site}.log"),
        _ => name.into(),
    }
}

/// The last lines of a file, read from its end: logs can be very large, and so can one line. Of more than 8 MB only the
/// end is shown.
fn tail(path: &Path, lines: usize) -> std::io::Result<Vec<u8>> {
    const STEP: u64 = 64 * 1024;
    const MOST: usize = 128; // steps
    let mut f = files::open(path)?;
    let mut pos = f.seek(SeekFrom::End(0))?;
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut breaks = 0usize;
    // One more than asked for: the last one usually ends the file.
    while pos > 0 && breaks <= lines && parts.len() < MOST {
        let step = pos.min(STEP);
        pos -= step;
        f.seek(SeekFrom::Start(pos))?;
        let mut part = Vec::new();
        (&mut f).take(step).read_to_end(&mut part)?;
        breaks += part.iter().filter(|b| **b == b'\n').count();
        parts.push(part);
    }
    parts.reverse();
    let all = parts.concat();
    let body = all.strip_suffix(b"\n").unwrap_or(&all);
    if lines == 0 || all.is_empty() {
        return Ok(Vec::new());
    }
    let start = body.iter().enumerate().rev().filter(|(_, b)| **b == b'\n').nth(lines - 1).map_or(0, |(i, _)| i + 1);
    Ok(all.get(start..).unwrap_or_default().to_vec())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_last_lines_as_tail_gives_them() {
        let d = std::env::temp_dir().join(format!("bhserve-tail-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        let f = d.join("x.log");
        let t = |text: &[u8], n| {
            std::fs::write(&f, text).unwrap();
            String::from_utf8(tail(&f, n).unwrap()).unwrap()
        };
        assert_eq!(t(b"a\nb\nc\n", 2), "b\nc\n");
        assert_eq!(t(b"a\nb\nc", 2), "b\nc");
        assert_eq!(t(b"a\nb\n", 9), "a\nb\n");
        assert_eq!(t(b"a\n\n\n", 2), "\n\n");
        assert_eq!(t(b"a\n", 0), "");
        assert_eq!(t(b"", 5), "");
        // longer than one read, with the wanted line across the border
        let long = format!("{}\n", "x".repeat(100_000));
        assert_eq!(t(long.repeat(5).as_bytes(), 2), long.repeat(2));
        // one line without end
        std::fs::File::create(&f).unwrap().set_len(32 << 20).unwrap();
        assert_eq!(tail(&f, 5).unwrap().len(), 8 << 20);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn app_logs_have_other_names_on_windows() {
        assert_eq!(windows_name("node-shop-fe.log"), "nodesite-shop-frontend.log");
        assert_eq!(windows_name("node-my-be-be.log"), "nodesite-my-be-backend.log");
        assert_eq!(windows_name("py-api.log"), "pysite-api.log");
        assert_eq!(windows_name("nginx-error.log"), "nginx-error.log");
    }
}
