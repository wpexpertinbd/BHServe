//! Several files written as one change: when one can't be written, or the result turns out to be wrong, everything is as
//! it was. A reader (nginx, the app) never sees half a file: each one is written beside its place and then moved there.

use crate::files;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{ErrorKind, Result, Write};
#[cfg(unix)]
use std::os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// What was at a place.
enum Before {
    Nothing,
    File(Vec<u8>, Permissions),
    /// The link itself, not what it points to. (On Windows only an administrator can make one: there its text counts.)
    #[cfg(unix)]
    Link(PathBuf),
}

#[cfg(unix)]
fn same_rights(a: &Permissions, b: &Permissions) -> bool {
    a.mode() & 0o7777 == b.mode() & 0o7777
}
#[cfg(windows)]
fn same_rights(a: &Permissions, b: &Permissions) -> bool {
    a.readonly() == b.readonly()
}

/// Undone when it is dropped, unless [`Change::keep`] was called. So an early return never leaves half a change.
/// [`Change::undo`] does the same and tells what could not be put back.
#[derive(Default)]
pub struct Change {
    before: Vec<(PathBuf, Before)>,
}

impl Change {
    /// Write a file; its folder is made if needed. A link is followed: the file it points to gets the text.
    pub fn write(&mut self, path: &Path, text: &str) -> Result<()> {
        self.write_with(path, text.as_bytes(), None)
    }

    /// The same for a file of somebody else, whose letters can be in any encoding.
    pub fn write_bytes(&mut self, path: &Path, text: &[u8]) -> Result<()> {
        self.write_with(path, text, None)
    }

    /// The same for a file with a password: nobody but the user can read it, whatever it was before.
    /// (On Windows the whole BHServe folder is the user's own.)
    #[cfg(unix)]
    pub fn write_private(&mut self, path: &Path, text: &str) -> Result<()> {
        self.write_with(path, text.as_bytes(), Some(Permissions::from_mode(0o600)))
    }

    fn write_with(&mut self, path: &Path, text: &[u8], rights: Option<Permissions>) -> Result<()> {
        let path = real(path)?;
        let before = look(&path)?;
        let rights = match &before {
            Before::File(old, now) if old == text && rights.as_ref().is_none_or(|r| same_rights(r, now)) => return Ok(()),
            Before::File(_, now) => rights.or(Some(now.clone())),
            _ => rights,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // Remembered once it happened: what never changed needs no undoing.
        put(&path, text, rights)?;
        self.remember(&path, before);
        Ok(())
    }

    /// Delete a file, or the link itself if it is one. Not there: fine.
    pub fn remove(&mut self, path: &Path) -> Result<()> {
        let before = look(path)?;
        if matches!(before, Before::Nothing) {
            return Ok(());
        }
        fs::remove_file(path)?;
        self.remember(path, before);
        Ok(())
    }

    /// Give a file another name; one that has this name already is replaced.
    pub fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        let (a, b) = (look(from)?, look(to)?);
        rename(from, to)?;
        self.remember(from, a);
        self.remember(to, b);
        Ok(())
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

    /// Two changes that stay or go together. `earlier` was made first.
    #[cfg(any(windows, test))]
    pub fn with(&mut self, mut earlier: Change) {
        let later = std::mem::take(&mut self.before);
        for (path, before) in std::mem::take(&mut earlier.before).into_iter().chain(later) {
            self.remember(&path, before);
        }
    }

    /// Everything as it was. What could not be put back is named, with the reason; the rest is still put back.
    pub fn undo(&mut self) -> Vec<String> {
        let put_back = |(path, before): (PathBuf, Before)| {
            let done = match before {
                Before::File(text, rights) => put(&path, &text, Some(rights)),
                #[cfg(unix)]
                Before::Link(to) => move_there(&path, |new| symlink(&to, new)),
                Before::Nothing => fs::remove_file(&path).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) }),
            };
            done.err().map(|e| format!("{} ({e})", path.display()))
        };
        self.before.drain(..).rev().filter_map(put_back).collect()
    }
}

impl Drop for Change {
    fn drop(&mut self) {
        self.undo();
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
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Before::Nothing),
        Err(e) => Err(e),
        #[cfg(unix)]
        Ok(m) if m.is_symlink() => Ok(Before::Link(fs::read_link(path)?)),
        Ok(m) => Ok(Before::File(files::bytes(path)?, m.permissions())),
    }
}

fn put(path: &Path, text: &[u8], rights: Option<Permissions>) -> Result<()> {
    move_there(path, |new| {
        let mut o = OpenOptions::new();
        // create_new: a link somebody put there is not followed.
        o.write(true).create_new(true);
        // Nobody else reads a private file in the moment before it has its own rights again.
        #[cfg(unix)]
        if rights.is_some() {
            o.mode(0o600);
        }
        let mut f = o.open(new)?;
        f.write_all(text)?;
        rights.map_or(Ok(()), |r| f.set_permissions(r))
    })
}

/// For what has to be there when the computer goes off a moment later. Not every disk can say when that is so.
pub fn on_disk(path: &Path) {
    let _ = OpenOptions::new().write(true).open(path).and_then(|f| f.sync_all());
    #[cfg(unix)]
    let _ = path.parent().map(|dir| fs::File::open(dir).and_then(|d| d.sync_all()));
}

/// Made beside its place, then moved there.
fn move_there(path: &Path, make: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    // In a site's folder nginx shows any other file as text to whoever asks, also a half-written one with a password.
    if path.extension().is_some_and(|e| e == "php") {
        name.push(".php");
    }
    let new = PathBuf::from(name);
    let _ = fs::remove_file(&new);
    make(&new).and_then(|()| rename(&new, path)).inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

/// On Windows a file somebody reads this very moment (a virus scanner, the app) can't be replaced: a little later it can.
fn rename(from: &Path, to: &Path) -> Result<()> {
    let mut tries = if cfg!(windows) { 10 } else { 0 };
    loop {
        match fs::rename(from, to) {
            Err(e) if tries > 0 && e.kind() == ErrorKind::PermissionDenied => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            done => return done,
        }
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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

        // Two that belong together: as it was before the first one.
        let write = |text: &str| {
            let mut c = Change::default();
            c.write(&d.join("a"), text).unwrap();
            c
        };
        let first = write("first");
        let mut second = write("second");
        second.with(first);
        assert_eq!(fs::read_to_string(d.join("a")).unwrap(), "second");
        drop(second);
        assert_eq!(fs::read_to_string(d.join("a")).unwrap(), "old a");

        attempt(false).unwrap();
        assert_eq!(fs::read_to_string(d.join("a")).unwrap(), "newer a");
        assert_eq!(fs::metadata(d.join("a")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names(&d), ["a", "folder", "sub"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_private_file() {
        let d = folder("private");
        let (new, open) = (d.join("new"), d.join("open"));
        fs::write(&open, "same").unwrap();
        fs::set_permissions(&open, Permissions::from_mode(0o644)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let mut c = Change::default();
        c.write_private(&new, "x").unwrap();
        c.write_private(&open, "same").unwrap();
        assert_eq!((mode(&new), mode(&open)), (0o600, 0o600));
        assert!(c.undo().is_empty());
        assert_eq!((new.exists(), mode(&open)), (false, 0o644));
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
        // Undone, a link is a link again, also one to nowhere that was replaced.
        symlink(d.join("real"), d.join("a")).unwrap();
        symlink(d.join("nowhere"), d.join("b")).unwrap();
        for step in ["remove", "rename"] {
            let mut c = Change::default();
            if step == "remove" { c.remove(&d.join("a")).unwrap() } else { c.rename(&d.join("a"), &d.join("b")).unwrap() }
            assert!(fs::symlink_metadata(d.join("a")).is_err(), "{step}");
            assert!(c.undo().is_empty(), "{step}");
            assert_eq!((fs::read_link(d.join("a")).unwrap(), fs::read_link(d.join("b")).unwrap()), (d.join("real"), d.join("nowhere")), "{step}");
        }
        // What can't be put back is said.
        fs::create_dir(d.join("sub")).unwrap();
        fs::write(d.join("sub/x"), "x").unwrap();
        let mut c = Change::default();
        c.remove(&d.join("sub/x")).unwrap();
        fs::remove_dir(d.join("sub")).unwrap();
        assert!(c.undo().first().is_some_and(|w| w.contains("sub/x (")));
        // What could not be changed is as it was, and no reason to say anything.
        fs::create_dir(d.join("closed")).unwrap();
        fs::write(d.join("closed/x"), "x").unwrap();
        fs::set_permissions(d.join("closed"), Permissions::from_mode(0o500)).unwrap();
        let mut c = Change::default();
        if c.remove(&d.join("closed/x")).is_err() {
            assert!(c.write(&d.join("closed/x"), "y").is_err() && c.undo().is_empty());
        }
        fs::set_permissions(d.join("closed"), Permissions::from_mode(0o700)).unwrap();
        // A link to nowhere is refused, not replaced.
        symlink(d.join("nowhere"), d.join("broken")).unwrap();
        assert!(Change::default().write(&d.join("broken"), "x").is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
