//! Files in DATA_DIR (AI-written): atomic writes, and secrets readable only by the server.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

/// Replaces `path` through a temporary file, so a crash never leaves half a file. Mode 0600: everything in DATA_DIR
/// is account data.
pub fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(tmp, path)
}

/// Reads a secret, generating it on first use.
pub fn secret(path: &Path, generate: impl FnOnce() -> String) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s.trim().to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let s = generate();
            write(path, s.as_bytes())?;
            Ok(s)
        }
        Err(e) => Err(e),
    }
}

/// Reads JSON, treating a missing or broken file as empty like the Python server did.
pub fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// `n` random bytes as URL-safe base64 without padding, like Python's `secrets.token_urlsafe`.
pub fn token(n: usize) -> String {
    use base64::Engine;
    let mut bytes = vec![0; n];
    rand::fill(&mut bytes[..]);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}
