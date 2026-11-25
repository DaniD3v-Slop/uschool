//! Random tokens and their stored form (AI-written).

use base64::Engine;
use sha2::{Digest, Sha256};

/// `n` random bytes as URL-safe base64 without padding, like Python's `secrets.token_urlsafe`.
pub fn token(n: usize) -> String {
    let mut bytes = vec![0; n];
    rand::fill(&mut bytes[..]);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// What the database keeps of a bearer or session token: a leaked database holds no usable one. The school logins
/// in `logins` are kept as they are, since the server signs in with them.
pub fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
