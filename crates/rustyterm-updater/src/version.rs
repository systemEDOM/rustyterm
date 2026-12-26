//! Release tag parsing and ordering.
//!
//! Tags follow `v<MAJOR>.<MINOR>.<PATCH>` with an optional `-prerelease`
//! suffix and optional `+build` metadata. The leading `v` is optional on
//! parse, build metadata is ignored for ordering, and a stable version always
//! sorts after a prerelease of the same numeric version.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use crate::error::UpdateError;
use crate::text::truncate_utf8;

/// Maximum accepted length of a release tag or version string.
pub(crate) const MAX_TAG_LEN: usize = 128;

/// A parsed release version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PreId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PreId {
    Numeric(u64),
    Alpha(String),
}

impl Version {
    /// Parses a tag such as `v0.3.0`, `0.3.0-rc.1` or `v1.2.3+build.7`.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::InvalidRelease`] when the text is not a valid
    /// `[v]MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD]` version.
    pub fn parse(tag: &str) -> Result<Self, UpdateError> {
        let invalid = || {
            UpdateError::InvalidRelease(format!("invalid version tag `{}`", truncate_utf8(tag, 64)))
        };
        if tag.is_empty() || tag.len() > MAX_TAG_LEN || !tag.is_ascii() {
            return Err(invalid());
        }
        let rest = tag.strip_prefix('v').unwrap_or(tag);
        let (rest, build) = match rest.split_once('+') {
            Some((head, build)) => (head, Some(build)),
            None => (rest, None),
        };
        if let Some(build) = build
            && !valid_identifiers(build, false)
        {
            return Err(invalid());
        }
        let (core, pre) = match rest.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (rest, None),
        };
        let mut parts = core.split('.');
        let major = parts
            .next()
            .and_then(parse_core_number)
            .ok_or_else(invalid)?;
        let minor = parts
            .next()
            .and_then(parse_core_number)
            .ok_or_else(invalid)?;
        let patch = parts
            .next()
            .and_then(parse_core_number)
            .ok_or_else(invalid)?;
        if parts.next().is_some() {
            return Err(invalid());
        }
        let prerelease = match pre {
            Some(pre) => parse_prerelease(pre).ok_or_else(invalid)?,
            None => Vec::new(),
        };
        Ok(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }

    /// Major version number.
    #[must_use]
    pub fn major(&self) -> u64 {
        self.major
    }

    /// Minor version number.
    #[must_use]
    pub fn minor(&self) -> u64 {
        self.minor
    }

    /// Patch version number.
    #[must_use]
    pub fn patch(&self) -> u64 {
        self.patch
    }

    /// True when this version has a `-prerelease` suffix.
    #[must_use]
    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (index, id) in self.prerelease.iter().enumerate() {
            if index == 0 {
                f.write_str("-")?;
            } else {
                f.write_str(".")?;
            }
            match id {
                PreId::Numeric(value) => write!(f, "{value}")?,
                PreId::Alpha(value) => f.write_str(value)?,
            }
        }
        Ok(())
    }
}

impl FromStr for Version {
    type Err = UpdateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_core_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    text.parse().ok()
}

fn valid_identifiers(text: &str, prerelease: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    text.split('.').all(|part| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !(prerelease && is_numeric(part) && part.len() > 1 && part.starts_with('0'))
    })
}

fn is_numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn parse_prerelease(text: &str) -> Option<Vec<PreId>> {
    if !valid_identifiers(text, true) {
        return None;
    }
    let mut out = Vec::new();
    for part in text.split('.') {
        if is_numeric(part) {
            out.push(PreId::Numeric(part.parse().ok()?));
        } else {
            out.push(PreId::Alpha(part.to_owned()));
        }
    }
    Some(out)
}

fn compare_prerelease(a: &[PreId], b: &[PreId]) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left, right) in a.iter().zip(b.iter()) {
        let ordering = match (left, right) {
            (PreId::Numeric(x), PreId::Numeric(y)) => x.cmp(y),
            (PreId::Numeric(_), PreId::Alpha(_)) => Ordering::Less,
            (PreId::Alpha(_), PreId::Numeric(_)) => Ordering::Greater,
            (PreId::Alpha(x), PreId::Alpha(y)) => x.cmp(y),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(tag: &str) -> Version {
        Version::parse(tag).expect("valid test version")
    }

    #[test]
    fn parses_optional_v_prerelease_and_build_metadata() {
        let plain = version("v0.3.0");
        assert_eq!((plain.major(), plain.minor(), plain.patch()), (0, 3, 0));
        assert!(!plain.is_prerelease());
        assert_eq!(plain.to_string(), "0.3.0");
        assert_eq!(version("0.3.0"), plain);
        assert_eq!(version("v0.3.0+0123456789abcdef"), plain);
        assert_eq!(version("v1.2.3+build.5"), version("1.2.3"));

        let pre = version("v0.3.0-rc.1");
        assert!(pre.is_prerelease());
        assert_eq!(pre.to_string(), "0.3.0-rc.1");
        assert_eq!(version("0.3.0-rc.1+meta"), pre);
        assert_eq!(
            "v2.0.0".parse::<Version>().expect("FromStr"),
            version("2.0.0")
        );
    }

    #[test]
    fn orders_numerically_and_semver_style() {
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version("1.0.0") > version("1.0.0-rc.1"));
        assert!(version("1.0.0-rc.1") > version("1.0.0-beta.2"));
        assert!(version("1.0.0-beta.11") > version("1.0.0-beta.2"));
        assert!(version("1.0.0-alpha.1") > version("1.0.0-alpha"));
        assert!(version("1.0.0-alpha.beta") > version("1.0.0-alpha.1"));
        assert!(version("1.0.0-beta") > version("1.0.0-alpha.beta"));
        assert_eq!(version("1.2.3"), version("1.2.3"));
    }

    #[test]
    fn rejects_malformed_tags() {
        for bad in [
            "",
            "v",
            "v1",
            "v1.2",
            "v1.2.3.4",
            "v1.2.x",
            "vv1.2.3",
            "V1.2.3",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-alpha..1",
            "1.2.3-alpha+",
            "v01.2.3",
            "v1.2.3-01",
            "v1.2.3 ",
            "release-1.2.3",
            "v1.2.3-ä",
            "v99999999999999999999.0.0",
        ] {
            assert!(
                matches!(Version::parse(bad), Err(UpdateError::InvalidRelease(_))),
                "expected `{bad}` to be rejected"
            );
        }
    }
}
