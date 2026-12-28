//! Several files written as one change: when one can't be written, or the result turns out to be wrong, everything is as
//! it was. A reader (nginx, the app) never sees half a file: each one is written beside its place and then moved there.

use crate::files;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

/// What a file was: its text and rights, or None = it was not there.
type Before = Option<(Vec<u8>, Permissions)>;

/// Undone when it is dropped, unless [`Change::keep`] was called. So an early return never leaves half a change.
#[derive(Default)]
pub struct Change {
    before: Vec<(PathBuf, Before)>,
}

impl Change {
    /// Write a file; its folder is made if needed. A link is followed: the file it points to gets the text.
    pub fn write(&mut self, path: &Path, text: &str) -> Result<()> {
        let path = real(path)?;
        let before = look(&path)?;
        if before.as_ref().is_some_and(|(old, _)| old == text.as_bytes()) {
            return Ok(());
        }
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let rights = before.as_ref().map(|(_, r)| r.clone());
        self.remember(&path, before);
        put(&path, text.as_bytes(), rights)
    }

    /// Delete a file, or the link itself if it is one. Not there: fine.
    pub fn remove(&mut self, path: &Path) -> Result<()> {
        let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
        // What a link pointed to can't be written back in its place, so it goes only when all else worked.
        if is_link {
            return fs::remove_file(path);
        }
        let before = look(path)?;
        if before.is_none() {
            return Ok(());
        }
        self.remember(path, before);
        fs::remove_file(path)
    }

    /// Give a file another name; one that has this name already is replaced.
    pub fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        let (a, b) = (look(from)?, look(to)?);
        self.remember(from, a);
        self.remember(to, b);
        fs::rename(from, to)
    }

    fn remember(&mut self, path: &Path, before: Before) {
        // Written twice: what counts is how it was at the start.
        if !self.before.iter().any(|(p, _)| p == path) {
            self.before.push((path.to_path_buf(), before));
        }
    }

    /// It stays.
    pub fn keep(mut self) {
        self.before.clear();
    }
}

impl Drop for Change {
    fn drop(&mut self) {
        for (path, before) in self.before.drain(..).rev() {
            // Nobody is left to tell; the others are still put back.
            let _ = match before {
                Some((text, rights)) => put(&path, &text, Some(rights)),
                None => fs::remove_file(&path),
            };
        }
    }
}

/// Where a link leads. A file that is not there yet stays as it is named.
fn real(path: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => fs::canonicalize(path),
        Ok(_) => Ok(path.to_path_buf()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(path.to_path_buf()),
        Err(e) => Err(e),
    }
}

/// "Can't be read" is an error and never "not there": undoing would delete it.
fn look(path: &Path) -> Result<Before> {
    match fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(m) => Ok(Some((files::bytes(path)?, m.permissions()))),
    }
}

fn put(path: &Path, text: &[u8], rights: Option<Permissions>) -> Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    let new = PathBuf::from(name);
    let _ = fs::remove_file(&new);
    let write = || -> Result<()> {
        // create_new: a link somebody put there is not followed.
        let mut f = OpenOptions::new().write(true).create_new(true).open(&new)?;
        f.write_all(text)?;
        if let Some(r) = rights {
            f.set_permissions(r)?;
        }
        drop(f);
        fs::rename(&new, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bhserve-change-{name}-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        d.canonicalize().unwrap()
    }
    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn everything_or_nothing() {
        let d = folder("undo");
        fs::write(d.join("a"), "old a").unwrap();
        fs::set_permissions(d.join("a"), Permissions::from_mode(0o600)).unwrap();
        fs::write(d.join("gone"), "old gone").unwrap();
        fs::create_dir(d.join("folder")).unwrap();
        let attempt = |fail: bool| -> Result<()> {
            let mut c = Change::default();
            c.write(&d.join("a"), "new a")?;
            c.write(&d.join("a"), "newer a")?;
            c.write(&d.join("sub/b"), "b")?;
            c.remove(&d.join("gone"))?;
            c.remove(&d.join("never there"))?;
            if fail {
                c.write(&d.join("folder"), "a folder is in the way")?;
            }
            c.keep();
            Ok(())
        };
        assert!(attempt(true).is_err());
        assert_eq!(fs::read_to_string(d.join("a")).unwrap(), "old a");
        assert_eq!(fs::read_to_string(d.join("gone")).unwrap(), "old gone");
        assert_eq!(names(&d), ["a", "folder", "gone", "sub"]);
        assert!(names(&d.join("sub")).is_empty());

        attempt(false).unwrap();
        assert_eq!(fs::read_to_string(d.join("a")).unwrap(), "newer a");
        assert_eq!(fs::metadata(d.join("a")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names(&d), ["a", "folder", "sub"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_name() {
        let d = folder("rename");
        fs::write(d.join("a"), "a").unwrap();
        fs::write(d.join("b"), "b").unwrap();
        for keep in [false, true] {
            let mut c = Change::default();
            c.rename(&d.join("a"), &d.join("b")).unwrap();
            assert_eq!((names(&d), fs::read_to_string(d.join("b")).unwrap()), (vec!["b".to_string()], "a".to_string()));
            if keep { c.keep() } else { drop(c) }
        }
        assert_eq!(names(&d), ["b"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn links() {
        let d = folder("links");
        fs::write(d.join("real"), "old").unwrap();
        symlink(d.join("real"), d.join("link")).unwrap();
        let mut c = Change::default();
        c.write(&d.join("link"), "new").unwrap();
        c.keep();
        assert_eq!(fs::read_to_string(d.join("real")).unwrap(), "new");
        assert!(fs::symlink_metadata(d.join("link")).unwrap().is_symlink());
        let mut c = Change::default();
        c.remove(&d.join("link")).unwrap();
        c.keep();
        assert_eq!(names(&d), ["real"]);
        // A link to nowhere is refused, not replaced.
        symlink(d.join("nowhere"), d.join("broken")).unwrap();
        assert!(Change::default().write(&d.join("broken"), "x").is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
