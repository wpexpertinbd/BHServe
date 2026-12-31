//! The last way to change a file that can't be replaced by another one: a mount in a container, or one a scanner holds.

use std::fs::OpenOptions;
use std::io::{Error, ErrorKind, Read, Seek, Write};
use std::path::Path;

/// Write into the file itself. If that ends half way (a full disk), it says `old` again: that had room there before.
pub fn overwrite(file: &Path, new: &[u8], old: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(file)?;
    let mut into = |text: &[u8]| -> std::io::Result<()> {
        f.rewind()?;
        f.write_all(text)?;
        f.set_len(text.len() as u64)?;
        f.sync_all()?;
        f.rewind()?;
        let mut now = Vec::new();
        f.read_to_end(&mut now)?;
        if now == text { Ok(()) } else { Err(Error::new(ErrorKind::InvalidData, "it doesn't say what was written")) }
    };
    into(new).inspect_err(|_| {
        let _ = into(old);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_shorter_and_new() {
        let file = std::env::temp_dir().join(format!("bhserve-overwrite-{}", std::process::id()));
        for (new, old) in [("first\nlong text\n", ""), ("short\n", "first\nlong text\n"), ("", "short\n")] {
            overwrite(&file, new.as_bytes(), old.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), new);
        }
        std::fs::remove_file(&file).unwrap();
    }

    /// A device that takes nothing: both attempts fail, and that is said.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_no_success() {
        assert!(overwrite(Path::new("/dev/full"), b"new", b"old").is_err());
    }
}
