//! Supported release targets and asset naming.
//!
//! Release CI publishes raw binaries named after the version (without the
//! leading `v` of the tag) and the target: `rustyterm-<version>-windows-x64.exe`,
//! `rustyterm-<version>-linux-x64`, `rustyterm-<version>-linux-arm64`.
//! macOS and Windows on Arm are not self-updated; the UI points users at the
//! release page instead.

use crate::error::UpdateError;
use crate::version::Version;

/// Operating system targeted by a release asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TargetOs {
    /// Microsoft Windows.
    Windows,
    /// Linux.
    Linux,
    /// Apple macOS (manual download only).
    MacOs,
}

/// CPU architecture targeted by a release asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    /// 64-bit x86 (x86_64 / amd64).
    X64,
    /// 64-bit Arm (aarch64).
    Arm64,
}

/// A platform that may have a self-update payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    /// Operating system.
    pub os: TargetOs,
    /// CPU architecture.
    pub arch: Arch,
}

impl Target {
    /// Derives the expected asset file name for this target and `version`.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::UnsupportedPlatform`] for platforms without a
    /// self-update payload (macOS, Windows on Arm).
    pub fn asset_name(&self, version: &Version) -> Result<String, UpdateError> {
        asset_name(version, *self)
    }
}

/// Derives the expected asset file name for `version` and `target`.
///
/// The version is formatted without a leading `v` and without build metadata,
/// for example `rustyterm-0.3.0-windows-x64.exe`.
///
/// # Errors
///
/// Returns [`UpdateError::UnsupportedPlatform`] for platforms without a
/// self-update payload (macOS, Windows on Arm).
pub fn asset_name(version: &Version, target: Target) -> Result<String, UpdateError> {
    Ok(format!("rustyterm-{version}-{}", asset_suffix(target)?))
}

/// Platform-specific part of the asset name; also acts as the platform gate
/// for update checks.
pub(crate) fn asset_suffix(target: Target) -> Result<&'static str, UpdateError> {
    match (target.os, target.arch) {
        (TargetOs::Windows, Arch::X64) => Ok("windows-x64.exe"),
        (TargetOs::Linux, Arch::X64) => Ok("linux-x64"),
        (TargetOs::Linux, Arch::Arm64) => Ok("linux-arm64"),
        (TargetOs::Windows, Arch::Arm64) | (TargetOs::MacOs, _) => {
            Err(UpdateError::UnsupportedPlatform)
        }
    }
}

/// Detects the platform this build is running on.
///
/// # Errors
///
/// Returns [`UpdateError::UnsupportedPlatform`] on operating systems or
/// architectures this crate does not know about.
pub fn current_target() -> Result<Target, UpdateError> {
    let os = if cfg!(target_os = "windows") {
        TargetOs::Windows
    } else if cfg!(target_os = "linux") {
        TargetOs::Linux
    } else if cfg!(target_os = "macos") {
        TargetOs::MacOs
    } else {
        return Err(UpdateError::UnsupportedPlatform);
    };
    let arch = if cfg!(target_arch = "x86_64") {
        Arch::X64
    } else if cfg!(target_arch = "aarch64") {
        Arch::Arm64
    } else {
        return Err(UpdateError::UnsupportedPlatform);
    };
    Ok(Target { os, arch })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(tag: &str) -> Version {
        Version::parse(tag).expect("valid test version")
    }

    #[test]
    fn asset_names_follow_release_contract() {
        let v = version("v0.3.0");
        assert_eq!(
            asset_name(
                &v,
                Target {
                    os: TargetOs::Windows,
                    arch: Arch::X64
                }
            )
            .expect("windows"),
            "rustyterm-0.3.0-windows-x64.exe"
        );
        assert_eq!(
            asset_name(
                &v,
                Target {
                    os: TargetOs::Linux,
                    arch: Arch::X64
                }
            )
            .expect("linux x64"),
            "rustyterm-0.3.0-linux-x64"
        );
        assert_eq!(
            asset_name(
                &v,
                Target {
                    os: TargetOs::Linux,
                    arch: Arch::Arm64
                }
            )
            .expect("linux arm64"),
            "rustyterm-0.3.0-linux-arm64"
        );
        assert_eq!(
            Target {
                os: TargetOs::Linux,
                arch: Arch::Arm64
            }
            .asset_name(&version("v1.0.0-rc.1"))
            .expect("prerelease"),
            "rustyterm-1.0.0-rc.1-linux-arm64"
        );
    }

    #[test]
    fn unsupported_platforms_are_rejected() {
        let v = version("v0.3.0");
        for target in [
            Target {
                os: TargetOs::MacOs,
                arch: Arch::X64,
            },
            Target {
                os: TargetOs::MacOs,
                arch: Arch::Arm64,
            },
            Target {
                os: TargetOs::Windows,
                arch: Arch::Arm64,
            },
        ] {
            assert!(matches!(
                asset_name(&v, target),
                Err(UpdateError::UnsupportedPlatform)
            ));
        }
    }

    #[test]
    fn current_target_matches_compile_time_platform() {
        let target = current_target().expect("supported dev platform");
        if cfg!(target_os = "windows") {
            assert_eq!(target.os, TargetOs::Windows);
        } else if cfg!(target_os = "linux") {
            assert_eq!(target.os, TargetOs::Linux);
        } else if cfg!(target_os = "macos") {
            assert_eq!(target.os, TargetOs::MacOs);
        }
        if cfg!(target_arch = "x86_64") {
            assert_eq!(target.arch, Arch::X64);
        } else if cfg!(target_arch = "aarch64") {
            assert_eq!(target.arch, Arch::Arm64);
        }
    }
}
