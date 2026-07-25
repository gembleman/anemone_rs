#![allow(dead_code)]

pub mod check;
pub mod download;
pub mod sha256;
pub mod version;

use std::time::Duration;

pub use check::AvailableUpdate;
pub use version::Version;

pub const GITHUB_OWNER: &str = "gembleman";
pub const GITHUB_REPO: &str = "anemone_rs";

pub const UPDATE_ASSET_NAME: &str = "anemone_rs-i686-pc-windows-msvc.exe";

pub const CHECKSUM_ASSET_NAME: &str = "anemone_rs-i686-pc-windows-msvc.exe.sha256";

const USER_AGENT: &str = concat!("AnemoneRS/", env!("CARGO_PKG_VERSION"));

const ALLOWED_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

const MAX_API_BODY: usize = 512 * 1024;
const MAX_CHECKSUM_BODY: usize = 4 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("업데이트 서버에 연결할 수 없습니다. 인터넷 연결을 확인해주세요. ({0})")]
    Network(String),
    #[error("확인 요청이 많아 잠시 제한되었습니다. 1시간 뒤 다시 시도해주세요.")]
    RateLimited,
    #[error("업데이트 서버가 오류를 반환했습니다 (HTTP {code})")]
    Api { code: u16 },
    #[error("업데이트 정보를 해석할 수 없습니다: {0}")]
    Parse(String),
    #[error("허용되지 않은 주소로 연결을 시도했습니다: {0}")]
    UntrustedUrl(String),
    #[error("내려받을 데이터가 너무 큽니다 (상한 {limit} 바이트)")]
    TooLarge { limit: u64 },
    #[error("내려받은 파일이 손상되었습니다. 다시 시도해주세요.")]
    ChecksumMismatch,
    #[error("해시를 계산할 수 없습니다: {0}")]
    Hash(#[from] sha256::HashError),
    #[error("파일을 저장할 수 없습니다: {0}")]
    Io(#[from] std::io::Error),
}

fn ensure_trusted_url(url: &reqwest::Url) -> Result<(), UpdateError> {
    if url.scheme() != "https" {
        return Err(UpdateError::UntrustedUrl(url.to_string()));
    }
    match url.host_str() {
        Some(host) if ALLOWED_HOSTS.contains(&host) => Ok(()),
        _ => Err(UpdateError::UntrustedUrl(url.to_string())),
    }
}

fn build_client(timeout: Duration) -> Result<reqwest::Client, UpdateError> {
    static INSTALL_PROVIDER: std::sync::Once = std::sync::Once::new();
    INSTALL_PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });

    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("리다이렉트가 너무 많습니다");
            }
            match ensure_trusted_url(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(error) => attempt.error(error.to_string()),
            }
        }))
        .build()
        .map_err(|error| UpdateError::Network(error.to_string()))
}

#[cfg(test)]
#[path = "../../tests/unit/update/mod.rs"]
mod tests;
