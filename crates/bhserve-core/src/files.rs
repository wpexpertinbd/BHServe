//! Reading small files. This runs inside the app, so a file can't be trusted to be small or to be a file: a named pipe
//! would hang the app, and a file without end would fill the memory.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

/// Settings, site files, pid files: a few hundred bytes each.
const LIMIT: u64 = 4 * 1024 * 1024;

/// Only a real file, never waiting for somebody to write.
pub fn open(p: &Path) -> Result<File> {
    let mut how = OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NONBLOCK);
    let f = how.open(p)?;
    if f.metadata()?.is_file() { Ok(f) } else { Err(Error::new(ErrorKind::InvalidInput, "not a file")) }
}

pub fn bytes(p: &Path) -> Result<Vec<u8>> {
    let mut v = Vec::new();
    open(p)?.take(LIMIT + 1).read_to_end(&mut v)?;
    if v.len() as u64 > LIMIT { Err(Error::new(ErrorKind::InvalidData, "too large")) } else { Ok(v) }
}

pub fn text(p: impl AsRef<Path>) -> Option<String> {
    bytes(p.as_ref()).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Wait until no other command holds this lock (`run/NAME`). Held until the file is closed, also when this program is ended.
pub fn lock(home: &Path, name: &str) -> Result<File> {
    let dir = home.join("run");
    std::fs::create_dir_all(&dir)?;
    let f = OpenOptions::new().create(true).append(true).read(true).open(dir.join(name))?;
    f.lock()?;
    Ok(f)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_small_real_files() {
        let d = std::env::temp_dir().join(format!("bhserve-files-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("a"), b"x\xff").unwrap();
        assert_eq!(text(d.join("a")).unwrap(), "x\u{fffd}");
        assert!(std::process::Command::new("mkfifo").arg(d.join("pipe")).status().unwrap().success());
        File::create(d.join("big")).unwrap().set_len(1 << 40).unwrap();
        std::os::unix::fs::symlink("/dev/zero", d.join("zero")).unwrap();
        for bad in ["pipe", "big", "zero", "none", "."] {
            assert!(text(d.join(bad)).is_none(), "{bad}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
