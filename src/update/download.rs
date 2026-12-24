use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    AvailableUpdate, CHECK_TIMEOUT, DOWNLOAD_TIMEOUT, MAX_ASSET_BYTES, MAX_CHECKSUM_BODY,
    UPDATE_ASSET_NAME, UpdateError, build_client, build_package_client, ensure_trusted_url,
    sha256::{Digest, Hasher},
};

#[derive(Debug)]
pub struct StagedUpdate {
    path: PathBuf,
    applied: bool,
}

impl StagedUpdate {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn into_applied(mut self) -> PathBuf {
        self.applied = true;
        self.path.clone()
    }
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if self.applied {
            return;
        }
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("업데이트 임시 파일을 지우지 못했습니다: {error}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub received: u64,
    pub total: Option<u64>,
}

pub async fn download(
    update: &AvailableUpdate,
    destination: PathBuf,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<StagedUpdate, UpdateError> {
    download_with_asset_name(update, destination, UPDATE_ASSET_NAME, on_progress).await
}

pub(super) async fn download_with_asset_name(
    update: &AvailableUpdate,
    destination: PathBuf,
    asset_name: &str,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<StagedUpdate, UpdateError> {
    let expected = fetch_expected_digest(&update.checksum_url, asset_name).await?;
    let opened = open_asset_response(&update.asset_url).await?;
    receive(
        opened,
        destination,
        MAX_ASSET_BYTES,
        expected,
        &mut on_progress,
    )
    .await
}

pub(crate) struct PackageSource<'a> {
    pub(crate) url: &'a str,
    pub(crate) checksum_url: &'a str,
    pub(crate) name: &'a str,
    pub(crate) max_bytes: u64,
}

pub(crate) async fn download_package(
    source: &PackageSource<'_>,
    destination: PathBuf,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<StagedUpdate, UpdateError> {
    let expected = request_digest(parse_url(source.checksum_url)?, source.name).await?;
    let opened = send_checked(
        &build_package_client()?,
        parse_url(source.url)?,
        source.max_bytes,
    )
    .await?;
    receive(
        opened,
        destination,
        source.max_bytes,
        expected,
        &mut on_progress,
    )
    .await
}

fn parse_url(url: &str) -> Result<reqwest::Url, UpdateError> {
    reqwest::Url::parse(url).map_err(|error| UpdateError::Parse(error.to_string()))
}

async fn receive(
    (mut response, total): (reqwest::Response, Option<u64>),
    destination: PathBuf,
    max_bytes: u64,
    expected: Digest,
    on_progress: &mut impl FnMut(DownloadProgress),
) -> Result<StagedUpdate, UpdateError> {
    let staged = StagedUpdate {
        path: destination,
        applied: false,
    };
    let file = std::fs::File::create(&staged.path)?;
    let actual = stream_to_file(&mut response, file, total, max_bytes, on_progress).await?;

    finalize_staged(staged, actual, expected)
}

fn finalize_staged(
    staged: StagedUpdate,
    actual: Digest,
    expected: Digest,
) -> Result<StagedUpdate, UpdateError> {
    if actual != expected {
        tracing::warn!(
            "업데이트 해시 불일치: 기대 {expected}, 실제 {actual}. 내려받은 파일을 폐기합니다."
        );
        return Err(UpdateError::ChecksumMismatch);
    }
    Ok(staged)
}

async fn open_asset_response(
    asset_url: &str,
) -> Result<(reqwest::Response, Option<u64>), UpdateError> {
    let url = parse_url(asset_url)?;
    ensure_trusted_url(&url)?;
    fetch_checked(url, DOWNLOAD_TIMEOUT, MAX_ASSET_BYTES).await
}

async fn fetch_checked(
    url: reqwest::Url,
    timeout: Duration,
    max_bytes: u64,
) -> Result<(reqwest::Response, Option<u64>), UpdateError> {
    send_checked(&build_client(timeout)?, url, max_bytes).await
}

async fn send_checked(
    client: &reqwest::Client,
    url: reqwest::Url,
    max_bytes: u64,
) -> Result<(reqwest::Response, Option<u64>), UpdateError> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| UpdateError::Network(error.to_string()))?;

    if !response.status().is_success() {
        return Err(UpdateError::Api {
            code: response.status().as_u16(),
        });
    }
    let total = response.content_length();
    if total.is_some_and(|length| length > max_bytes) {
        return Err(UpdateError::TooLarge { limit: max_bytes });
    }

    Ok((response, total))
}

async fn stream_to_file(
    response: &mut reqwest::Response,
    mut file: std::fs::File,
    total: Option<u64>,
    max_bytes: u64,
    on_progress: &mut impl FnMut(DownloadProgress),
) -> Result<Digest, UpdateError> {
    let mut hasher = Hasher::new();
    let mut written: u64 = 0;

    on_progress(DownloadProgress { received: 0, total });

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| UpdateError::Network(error.to_string()))?
    {
        written = written.saturating_add(chunk.len() as u64);
        if written > max_bytes {
            return Err(UpdateError::TooLarge { limit: max_bytes });
        }
        hasher.update(&chunk);
        file.write_all(&chunk)?;
        on_progress(DownloadProgress {
            received: written,
            total,
        });
    }

    file.flush()?;
    file.sync_all()?;
    drop(file);

    Ok(hasher.finish())
}

async fn fetch_expected_digest(url: &str, asset_name: &str) -> Result<Digest, UpdateError> {
    let parsed = parse_url(url)?;
    ensure_trusted_url(&parsed)?;
    request_digest(parsed, asset_name).await
}

async fn request_digest(url: reqwest::Url, asset_name: &str) -> Result<Digest, UpdateError> {
    let (response, _total) = fetch_checked(url, CHECK_TIMEOUT, MAX_CHECKSUM_BODY as u64).await?;

    let body = response
        .text()
        .await
        .map_err(|error| UpdateError::Network(error.to_string()))?;
    parse_checksum(&body, asset_name)
}

pub(super) fn parse_checksum(text: &str, expected_name: &str) -> Result<Digest, UpdateError> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hex) = parts.next() else {
            continue;
        };
        let name = parts.next().unwrap_or("");
        if !name.is_empty() && name != expected_name {
            continue;
        }
        return Digest::from_hex(hex).map_err(UpdateError::Hash);
    }
    Err(UpdateError::Parse(format!(
        "{expected_name}의 SHA-256 값을 찾을 수 없습니다"
    )))
}

#[cfg(test)]
#[path = "../../tests/unit/update/download.rs"]
mod tests;
