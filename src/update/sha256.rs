use std::fmt;

use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALGORITHM, BCryptCloseAlgorithmProvider,
    BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
    BCryptOpenAlgorithmProvider,
};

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

pub struct Hasher {
    hash: HashHandle,
    _algorithm: AlgorithmHandle,
}

impl Hasher {
    pub fn new() -> Result<Self, HashError> {
        let algorithm = unsafe {
            let mut handle = BCRYPT_ALG_HANDLE::default();
            let status = BCryptOpenAlgorithmProvider(
                &mut handle,
                BCRYPT_SHA256_ALGORITHM,
                std::ptr::null(),
                0,
            );
            if status != 0 {
                return Err(HashError::Cng(format!(
                    "BCryptOpenAlgorithmProvider: 0x{status:08X}"
                )));
            }
            AlgorithmHandle(handle)
        };

        let hash = unsafe {
            let mut handle = BCRYPT_HASH_HANDLE::default();
            let status = BCryptCreateHash(
                algorithm.0,
                &mut handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                0,
                0,
            );
            if status != 0 {
                return Err(HashError::Cng(format!("BCryptCreateHash: 0x{status:08X}")));
            }
            HashHandle(handle)
        };

        Ok(Self {
            hash,
            _algorithm: algorithm,
        })
    }

    pub fn update(&mut self, data: &[u8]) -> Result<(), HashError> {
        if data.is_empty() {
            return Ok(());
        }
        for chunk in data.chunks(u32::MAX as usize) {
            unsafe {
                let status = BCryptHashData(self.hash.0, chunk.as_ptr(), chunk.len() as u32, 0);
                if status != 0 {
                    return Err(HashError::Cng(format!("BCryptHashData: 0x{status:08X}")));
                }
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Digest, HashError> {
        let mut digest = [0u8; DIGEST_LEN];
        unsafe {
            let status = BCryptFinishHash(self.hash.0, digest.as_mut_ptr(), digest.len() as u32, 0);
            if status != 0 {
                return Err(HashError::Cng(format!("BCryptFinishHash: 0x{status:08X}")));
            }
        }
        Ok(Digest(digest))
    }
}

pub fn digest(data: &[u8]) -> Result<Digest, HashError> {
    let mut hasher = Hasher::new()?;
    hasher.update(data)?;
    hasher.finish()
}

struct AlgorithmHandle(BCRYPT_ALG_HANDLE);

impl Drop for AlgorithmHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptCloseAlgorithmProvider(self.0, 0);
        }
    }
}

struct HashHandle(BCRYPT_HASH_HANDLE);

impl Drop for HashHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HashError {
    #[error("해시 계산에 실패했습니다: {0}")]
    Cng(String),
    #[error("SHA-256 값 형식이 올바르지 않습니다")]
    InvalidHex,
}

#[cfg(test)]
#[path = "../../tests/unit/update/sha256.rs"]
mod tests;
