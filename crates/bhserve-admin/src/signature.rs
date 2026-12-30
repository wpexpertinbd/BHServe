//! Our signature on a release file. Shared by the app's updater and by the task `update`.

/// The public half of the key all BiswasHost apps sign their releases with.
pub const SIGNING_KEY: [u8; 32] = include!("update_key.in");
const LABEL: &[u8] = b"BHServe release installer v1\0";

/// What is signed: the app, the file's name (so its version too) and its checksum.
pub fn signed_message(name: &str, sha256: &[u8; 32]) -> Vec<u8> {
    let mut m = LABEL.to_vec();
    m.extend_from_slice(name.as_bytes());
    m.push(0);
    m.extend_from_slice(sha256);
    m
}

pub fn signature_ok(name: &str, sha256: &[u8; 32], signature: &str) -> bool {
    use base64::Engine;
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(signature.trim()) else { return false };
    let Ok(signature) = ed25519_dalek::Signature::from_slice(&raw) else { return false };
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(&SIGNING_KEY) else { return false };
    key.verify_strict(&signed_message(name, sha256), &signature).is_ok()
}
