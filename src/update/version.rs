use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

const CURRENT_MAJOR: u32 = parse_version_component(env!("CARGO_PKG_VERSION_MAJOR"));
const CURRENT_MINOR: u32 = parse_version_component(env!("CARGO_PKG_VERSION_MINOR"));
const CURRENT_PATCH: u32 = parse_version_component(env!("CARGO_PKG_VERSION_PATCH"));
const CURRENT_PRE: &str = env!("CARGO_PKG_VERSION_PRE");

const fn parse_version_component(text: &str) -> u32 {
    let bytes = text.as_bytes();
    assert!(!bytes.is_empty(), "버전 구성요소가 비어 있습니다");

    let mut value: u32 = 0;
    let mut index = 0;
    while index < bytes.len() {
        let digit = bytes[index];
        assert!(
            digit >= b'0' && digit <= b'9',
            "버전 구성요소가 십진수가 아닙니다"
        );
        value = value * 10 + (digit - b'0') as u32;
        index += 1;
    }
    value
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
    pre: Option<String>,
}

impl Version {
    pub fn current() -> Self {
        Self {
            major: CURRENT_MAJOR,
            minor: CURRENT_MINOR,
            patch: CURRENT_PATCH,
            pre: (!CURRENT_PRE.is_empty()).then(|| CURRENT_PRE.to_string()),
        }
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }

    pub fn is_upgrade_from(&self, current: &Version) -> bool {
        !self.is_prerelease() && self > current
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then(self.minor.cmp(&other.minor))
            .then(self.patch.cmp(&other.patch))
            .then(match (&self.pre, &other.pre) {
                (None, None) | (Some(_), Some(_)) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl FromStr for Version {
    type Err = VersionParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let text = value.trim();
        let text = text.strip_prefix('v').unwrap_or(text);

        let text = text.split('+').next().unwrap_or(text);

        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_string())),
            Some(_) => return Err(VersionParseError::new(value)),
            None => (text, None),
        };

        let mut parts = core.split('.');
        let mut next = || {
            parts
                .next()
                .filter(|part| !part.is_empty())
                .and_then(|part| part.parse::<u32>().ok())
                .ok_or_else(|| VersionParseError::new(value))
        };
        let major = next()?;
        let minor = next()?;
        let patch = next()?;
        if parts.next().is_some() {
            return Err(VersionParseError::new(value));
        }

        Ok(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("버전 형식을 해석할 수 없습니다: {value}")]
pub struct VersionParseError {
    value: String,
}

impl VersionParseError {
    fn new(value: &str) -> Self {
        Self {
            value: value.to_string(),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/update/version.rs"]
mod tests;
