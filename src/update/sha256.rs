use std::fmt;

use aws_lc_rs::digest::{Context, SHA256};

pub const DIGEST_LEN: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Digest([u8; DIGEST_LEN]);

impl Digest {
    pub fn from_hex(text: &str) -> Result<Self, HashError> {
        let text = text.trim();
        if text.len() != DIGEST_LEN * 2 {
            return Err(HashError::InvalidHex);
        }
        let mut bytes = [0u8; DIGEST_LEN];
        for (index, chunk) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let pair = std::str::from_utf8(chunk).map_err(|_| HashError::InvalidHex)?;
            bytes[index] = u8::from_str_radix(pair, 16).map_err(|_| HashError::InvalidHex)?;
        }
        Ok(Self(bytes))
    }

    #[allow(dead_code)]
    pub fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
        &self.0
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest({self})")
    }
}

pub struct Hasher(Context);

impl Hasher {
    pub fn new() -> Self {
        Self(Context::new(&SHA256))
    }

    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn finish(self) -> Digest {
        let mut bytes = [0u8; DIGEST_LEN];
        bytes.copy_from_slice(self.0.finish().as_ref());
        Digest(bytes)
    }
}

impl Default for Hasher {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
pub fn digest(data: &[u8]) -> Digest {
    let mut hasher = Hasher::new();
    hasher.update(data);
    hasher.finish()
}

pub fn digest_file(path: &std::path::Path) -> std::io::Result<Digest> {
    digest_reader(&mut std::fs::File::open(path)?)
}

pub fn digest_reader(source: &mut impl std::io::Read) -> std::io::Result<Digest> {
    let mut hasher = Hasher::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        match source.read(&mut chunk)? {
            0 => return Ok(hasher.finish()),
            read => hasher.update(&chunk[..read]),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HashError {
    #[error("SHA-256 값 형식이 올바르지 않습니다")]
    InvalidHex,
}

#[cfg(test)]
#[path = "../../tests/unit/update/sha256.rs"]
mod tests;
