//! Release signing for BHServe's in-app updater (run on the publisher's Mac only).
//!
//!   cargo run -p bhserve --example release_sign -- sign <secret-key-file> <installer>...
//!       Writes <installer>.sig (base64) for each file, then checks it with the app's own verifier
//!       and the public key built into BHServe.
//!   cargo run -p bhserve --example release_sign -- verify <installer>...
//!       Checks each <installer>.sig against the installer's bytes now. Exits 1 on a mismatch.
//!
//! The key is the BH family update key (~/.bh-release/update-signing.key, 32 bytes). The signed
//! message carries BHServe's own label, so the signature is valid for BHServe only.
use base64::Engine;
use sha2::Digest;
use std::io::Read;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("sign") if a.len() >= 3 => a[2..].iter().for_each(|f| sign(&a[1], f)),
        Some("verify") if a.len() >= 2 => a[1..].iter().for_each(|f| verify(f)),
        _ => {
            eprintln!("usage: release_sign sign <key> <file>... | verify <file>...");
            std::process::exit(2);
        }
    }
}

fn digest_of(file: &str) -> [u8; 32] {
    let mut f = std::fs::File::open(file).unwrap_or_else(|e| die(&format!("{file}: {e}")));
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).unwrap_or_else(|e| die(&format!("{file}: {e}")));
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    h.finalize().into()
}

fn name_of(file: &str) -> String {
    std::path::Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or_else(|| die("bad file name")).to_string()
}

fn sign(key_file: &str, file: &str) {
    let seed = std::fs::read(key_file).unwrap_or_else(|e| die(&format!("{key_file}: {e}")));
    let seed: [u8; 32] = seed.try_into().unwrap_or_else(|_| die("the key file must hold exactly 32 bytes"));
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    if key.verifying_key().to_bytes() != bhserve_lib::update::SIGNING_KEY {
        die("this key is not the one BHServe trusts (update_key.in)");
    }
    let name = name_of(file);
    let d = digest_of(file);
    use ed25519_dalek::Signer;
    let sig = base64::engine::general_purpose::STANDARD.encode(key.sign(&bhserve_lib::update::signed_message(&name, &d)).to_bytes());
    std::fs::write(format!("{file}.sig"), format!("{sig}\n")).unwrap_or_else(|e| die(&format!("{file}.sig: {e}")));
    verify(file);
}

fn verify(file: &str) {
    let name = name_of(file);
    let sig = std::fs::read_to_string(format!("{file}.sig")).unwrap_or_default();
    if !bhserve_lib::update::signature_ok(&name, &digest_of(file), sig.trim()) {
        die(&format!("{name}.sig does not match {name}"));
    }
    println!("verified {name}");
}

fn die(msg: &str) -> ! {
    eprintln!("release_sign: {msg}");
    std::process::exit(1);
}
