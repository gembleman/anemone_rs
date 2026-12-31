use serde::Deserialize;

use super::{
    CHECK_TIMEOUT, CHECKSUM_ASSET_NAME, GITHUB_OWNER, GITHUB_REPO, MAX_API_BODY, UPDATE_ASSET_NAME,
    UpdateError, Version, build_client, download::PackageSource, ensure_trusted_url,
};

pub(crate) struct PublishedPackage {
    pub(crate) repository: &'static str,
    pub(crate) asset: &'static str,
    pub(crate) max_bytes: u64,
}

impl PublishedPackage {
    pub(crate) async fn latest(&self) -> Result<PackageSource, UpdateError> {
        let body = fetch_release_info(self.repository, "releases/latest").await?;
        self.in_release(&body)
    }

    fn in_release(&self, body: &str) -> Result<PackageSource, UpdateError> {
        let release: Release =
            serde_json::from_str(body).map_err(|error| UpdateError::Parse(error.to_string()))?;
        let missing =
            |what: &str| UpdateError::IncompleteRelease(format!("{} {what}", release.tag_name));
        let version = release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name);
        let asset_name = self.asset.replace("{version}", version);
        let asset = release
            .asset(&asset_name)
            .ok_or_else(|| missing(&asset_name))?;
        let sha256 = asset
            .digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .ok_or_else(|| missing("SHA-256"))?;
        let url = reqwest::Url::parse(&asset.browser_download_url)
            .map_err(|error| UpdateError::Parse(error.to_string()))?;
        ensure_trusted_url(&url)?;
        Ok(PackageSource {
            version: release.tag_name.clone(),
            url: url.into(),
            sha256: Some(sha256.to_string()),
            max_bytes: self.max_bytes,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    Available(AvailableUpdate),
    Unsupported {
        version: Version,
        reason: String,
        release_page_url: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: Version,
    pub asset_url: String,
    pub checksum_url: String,
    pub release_page_url: String,
}

pub async fn fetch_latest(current: &Version) -> Result<UpdateCheck, UpdateError> {
    let repository = format!("{GITHUB_OWNER}/{GITHUB_REPO}");
    let body = fetch_release_info(&repository, "releases?per_page=100").await?;
    parse_releases(&body, current)
}

async fn fetch_release_info(repository: &str, resource: &str) -> Result<String, UpdateError> {
    let url = format!("https://api.github.com/repos/{repository}/{resource}");
    let parsed =
        reqwest::Url::parse(&url).map_err(|error| UpdateError::Parse(error.to_string()))?;
    ensure_trusted_url(&parsed)?;

    let client = build_client(CHECK_TIMEOUT)?;
    let response = client
        .get(parsed)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| UpdateError::Network(error.to_string()))?;

    let status = response.status();
    if !status.is_success() {
        let exhausted = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim() == "0");
        if status.as_u16() == 429 || (status.as_u16() == 403 && exhausted) {
            return Err(UpdateError::RateLimited);
        }
        return Err(UpdateError::Api {
            code: status.as_u16(),
        });
    }

    read_limited(response, MAX_API_BODY).await
}

async fn read_limited(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<String, UpdateError> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(UpdateError::TooLarge {
            limit: limit as u64,
        });
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| UpdateError::Network(error.to_string()))?
    {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(UpdateError::TooLarge {
                limit: limit as u64,
            });
        }
        bytes.extend_from_slice(&chunk);
    }

    String::from_utf8(bytes).map_err(|error| UpdateError::Parse(error.to_string()))
}

pub(super) fn parse_releases(body: &str, current: &Version) -> Result<UpdateCheck, UpdateError> {
    let releases: Vec<Release> =
        serde_json::from_str(body).map_err(|error| UpdateError::Parse(error.to_string()))?;

    let candidate = releases
        .into_iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| {
            let version: Version = release.tag_name.parse().ok()?;
            (!version.is_prerelease()).then_some((release, version))
        })
        .max_by(|(_, left), (_, right)| left.cmp(right));

    let Some((release, version)) = candidate else {
        return Ok(UpdateCheck::UpToDate);
    };

    evaluate_release(release, version, current)
}

fn evaluate_release(
    release: Release,
    version: Version,
    current: &Version,
) -> Result<UpdateCheck, UpdateError> {
    if !version.is_upgrade_from(current) {
        return Ok(UpdateCheck::UpToDate);
    }

    let unsupported = |reason: &str| {
        Ok(UpdateCheck::Unsupported {
            version: version.clone(),
            reason: reason.to_string(),
            release_page_url: release.html_url.clone(),
        })
    };

    let Some(asset) = release.asset(UPDATE_ASSET_NAME) else {
        return unsupported("이 릴리스에는 자동 업데이트 파일이 없습니다");
    };
    let Some(checksum) = release.asset(CHECKSUM_ASSET_NAME) else {
        return unsupported("이 릴리스에는 무결성 검증 파일이 없습니다");
    };

    for url in [&asset.browser_download_url, &checksum.browser_download_url] {
        let parsed =
            reqwest::Url::parse(url).map_err(|error| UpdateError::Parse(error.to_string()))?;
        ensure_trusted_url(&parsed)?;
    }

    Ok(UpdateCheck::Available(AvailableUpdate {
        version,
        asset_url: asset.browser_download_url.clone(),
        checksum_url: checksum.browser_download_url.clone(),
        release_page_url: release.html_url,
    }))
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

impl Release {
    fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

#[derive(Debug, Deserialize)]
struct ReleaseAsset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[cfg(test)]
#[path = "../../tests/unit/update/check.rs"]
mod tests;
