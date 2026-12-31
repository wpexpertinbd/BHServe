//! `check_signed FILE…`: is FILE.sig BiswasHost's release signature for exactly this file, with this name? The same check, by
//! the same code, as every update. For linux/apt-repo.

use bhserve_admin::signature::signature_ok;
use sha2::{Digest, Sha256};
use std::path::Path;

fn check(file: &Path) -> Result<bool, std::io::Error> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let signature = std::fs::read_to_string(file.with_file_name(format!("{name}.sig")))?;
    Ok(signature_ok(&name, &Sha256::digest(std::fs::read(file)?).into(), &signature))
}

fn main() {
    let files: Vec<_> = std::env::args_os().skip(1).collect();
    let mut good = !files.is_empty();
    for file in files.iter().map(Path::new) {
        let answer = check(file);
        good &= matches!(answer, Ok(true));
        match answer {
            Ok(true) => println!("signed: {}", file.display()),
            Ok(false) => eprintln!("NOT signed: {}", file.display()),
            Err(why) => eprintln!("NOT signed: {}: {why}", file.display()),
        }
    }
    std::process::exit(i32::from(!good));
}
