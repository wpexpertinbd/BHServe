//! HTTPS: this computer believes certificates of the user's own authority (mkcert's). The authority belongs to the user,
//! who can make it say anything anyway; root only ever sees its public half.

use crate::system::{as_user, installed, is_program, ok, quiet, remove, said, write, Who};
use super::{no, Done};
use bhserve_admin::tasks::certificate_in;
use sha2::{Digest, Sha256};
use std::path::Path;

const FOLDER: &str = "/usr/local/share/ca-certificates";
const MKCERT: &str = "/usr/bin/mkcert";

pub fn add(who: &Who) -> Done {
    if !installed("mkcert") || !is_program(Path::new(MKCERT)) {
        return no("mkcert is not installed");
    }
    let file = who.home.join(".local/share/mkcert/rootCA.pem");
    // Read by a program of the user: a link there leads nowhere the user could not look anyway.
    // With an end: it could be a pipe nobody writes into, and all other tasks would wait.
    let read = || said(as_user(who, "/usr/bin/timeout").args(["-k", "5", "20", "/usr/bin/head", "-c", "65536", "--"]).arg(&file)).0;
    let mut certificate = certificate_in(&read());
    if certificate.is_none() {
        // The first certificate makes the authority.
        let script = "t=$(mktemp -d) && mkcert -cert-file \"$t/c.pem\" -key-file \"$t/k.pem\" bhserve.test; rm -rf \"${t:?}\"";
        said(as_user(who, "/usr/bin/timeout").args(["-k", "5", "60", "/bin/sh", "-c", script]));
        certificate = certificate_in(&read());
    }
    let Some(certificate) = certificate else { return no("could not make the local certificate authority") };
    if known(&certificate) {
        return Ok(());
    }
    let sum: String = Sha256::digest(&certificate).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let to = format!("{FOLDER}/bhserve-{sum}.crt");
    write(&to, pem(&certificate).as_bytes(), 0o644)?;
    if !quiet("update-ca-certificates", &[]) {
        remove(&to)?;
        return no("the system did not take the local certificate authority");
    }
    ok("this computer trusts BHServe's certificates");
    Ok(())
}

/// By us or by mkcert itself.
fn known(certificate: &[u8]) -> bool {
    let Ok(all) = std::fs::read_dir(FOLDER) else { return false };
    all.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "crt")).any(|f| crate::system::read(f.path()).and_then(|t| certificate_in(&t)).as_deref() == Some(certificate))
        && Path::new("/etc/ssl/certs/ca-certificates.crt").is_file()
}

/// Written anew from the certificate alone: nothing else that was in the user's file comes along.
fn pem(certificate: &[u8]) -> String {
    use base64::Engine;
    let letters = base64::engine::general_purpose::STANDARD.encode(certificate);
    let mut text = String::from("-----BEGIN CERTIFICATE-----\n");
    for (i, c) in letters.chars().enumerate() {
        if i > 0 && i % 64 == 0 {
            text.push('\n');
        }
        text.push(c);
    }
    text + "\n-----END CERTIFICATE-----\n"
}

#[cfg(test)]
mod tests {
    #[test]
    fn written_and_read_again() {
        for size in [0x100usize, 0x132, 0x3ff] {
            let mut der = vec![0x30, 0x82, (size >> 8) as u8, (size & 255) as u8, 0x30];
            der.resize(size + 4, 0xa5);
            assert_eq!(super::certificate_in(&super::pem(&der)), Some(der));
        }
    }
}
