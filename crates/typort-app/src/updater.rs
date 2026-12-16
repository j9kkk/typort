//! Cross-platform in-place online updater for the Typort desktop app.
//!
//! The pure pieces (Release JSON parsing, semver comparison, platform asset
//! selection, `SHA256SUMS.txt` verification, zip / tar.gz extraction, and the
//! rename-with-rollback swap) are unit-tested without GPUI or network access.
//! The network layer uses `ureq` with rustls (no tokio, no OpenSSL) and the
//! swap never shells out to `.bat` / PowerShell so Windows shows no console
//! flash.

use std::fmt::Write as _;

use semver::Version;
use sha2::{Digest, Sha256};

mod archive;
mod install;

pub use install::{
    api_url, check_for_update, cleanup_stale_backup, download_and_install, github_token,
};

/// Default GitHub Releases endpoint for the `j9kkk/typort` repository.
pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/j9kkk/typort/releases/latest";
/// Environment variable overriding [`DEFAULT_RELEASE_API_URL`].
pub const API_URL_ENV: &str = "TYPORT_UPDATE_API_URL";
/// Optional environment variable holding a GitHub token sent as `Bearer`.
pub const GITHUB_TOKEN_ENV: &str = "TYPORT_GITHUB_TOKEN";

/// Checksum manifest asset attached to each release.
pub const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS.txt";

/// Fixed per-platform release asset names (shared contract with the Release
/// workflow).
pub const WINDOWS_ASSET_NAME: &str = "typort-windows-x64.zip";
pub const MACOS_ASSET_NAME: &str = "typort-macos-arm64.tar.gz";
pub const LINUX_ASSET_NAME: &str = "typort-linux-x64.tar.gz";
/// Binary file name inside the release archives.
pub const WINDOWS_BINARY_NAME: &str = "typort.exe";
pub const UNIX_BINARY_NAME: &str = "typort";

/// Suffix of the backup kept next to the running executable during a swap.
pub const BACKUP_SUFFIX: &str = ".old";
/// Suffix of the staged binary written next to the running executable.
pub const STAGED_SUFFIX: &str = ".new";

/// User-Agent required by the GitHub REST API.
pub const USER_AGENT: &str = concat!("typort/", env!("CARGO_PKG_VERSION"));

/// Hard cap for a single downloaded or extracted payload.
pub(super) const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Platform / version contract
// ---------------------------------------------------------------------------

/// Target OS / architecture pair (plain strings so tests can probe every
/// platform on one host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

/// The platform the running binary was built for.
pub const fn current_platform() -> Platform {
    Platform {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
    }
}

/// Archive container used by a platform's release asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    TarGz,
}

/// Release asset + inner binary names for one supported platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformTarget {
    pub asset: &'static str,
    pub binary: &'static str,
    pub archive: ArchiveFormat,
}

/// Maps a platform to its fixed release asset contract.
pub fn target_for(platform: Platform) -> Option<PlatformTarget> {
    match (platform.os, platform.arch) {
        ("windows", "x86_64") => Some(PlatformTarget {
            asset: WINDOWS_ASSET_NAME,
            binary: WINDOWS_BINARY_NAME,
            archive: ArchiveFormat::Zip,
        }),
        ("macos", "aarch64") => Some(PlatformTarget {
            asset: MACOS_ASSET_NAME,
            binary: UNIX_BINARY_NAME,
            archive: ArchiveFormat::TarGz,
        }),
        ("linux", "x86_64") => Some(PlatformTarget {
            asset: LINUX_ASSET_NAME,
            binary: UNIX_BINARY_NAME,
            archive: ArchiveFormat::TarGz,
        }),
        _ => None,
    }
}

/// Target for the currently running binary.
pub fn current_target() -> Option<PlatformTarget> {
    target_for(current_platform())
}

/// Running app version parsed from Cargo package metadata.
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

// ---------------------------------------------------------------------------
// GitHub Release contract
// ---------------------------------------------------------------------------

/// One downloadable asset of a GitHub Release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
}

/// Parsed GitHub Release payload (`tag_name` + assets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub assets: Vec<ReleaseAsset>,
}

impl Release {
    /// Finds an asset by its exact release file name.
    pub fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// Parses a `v<semver>` release tag.
pub fn parse_release_version(tag: &str) -> Option<Version> {
    let raw = tag.trim().strip_prefix('v')?;
    Version::parse(raw).ok()
}

/// Parses a GitHub Releases API JSON body.
pub fn parse_release_json(body: &str) -> Result<Release, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|err| format!("解析 Release 响应失败：{err}"))?;
    let tag = value
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "Release 响应缺少 tag_name".to_owned())?;
    let version =
        parse_release_version(tag).ok_or_else(|| format!("无法解析 Release tag：{tag}"))?;
    let assets = value
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| {
                    let name = asset.get("name")?.as_str()?;
                    let url = asset.get("browser_download_url")?.as_str()?;
                    (!name.is_empty() && !url.is_empty()).then(|| ReleaseAsset {
                        name: name.to_owned(),
                        download_url: url.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        tag: tag.to_owned(),
        version,
        assets,
    })
}

/// Everything needed to download, verify and install a newer release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCandidate {
    pub version: Version,
    pub tag: String,
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: Option<String>,
}

/// Result of comparing a release against the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate { current: Version },
    Available(UpdateCandidate),
}

/// Compares `release` with `current` and selects the platform asset.
pub fn outcome_for_release(
    release: &Release,
    current: &Version,
    target: PlatformTarget,
) -> Result<CheckOutcome, String> {
    if release.version <= *current {
        return Ok(CheckOutcome::UpToDate {
            current: current.clone(),
        });
    }
    let asset = release
        .asset(target.asset)
        .ok_or_else(|| format!("新版本 {} 缺少当前平台资产 {}", release.tag, target.asset))?;
    let checksums_url = release
        .asset(CHECKSUMS_ASSET_NAME)
        .map(|asset| asset.download_url.clone());
    Ok(CheckOutcome::Available(UpdateCandidate {
        version: release.version.clone(),
        tag: release.tag.clone(),
        asset_name: asset.name.clone(),
        asset_url: asset.download_url.clone(),
        checksums_url,
    }))
}

// ---------------------------------------------------------------------------
// SHA256SUMS.txt parsing and verification
// ---------------------------------------------------------------------------

/// One parsed `<64hex>  <filename>` checksum line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumEntry {
    pub filename: String,
    pub sha256: String,
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Parses `SHA256SUMS.txt` (`<64hex>  <filename>` per line).
pub fn parse_checksums(body: &str) -> Result<Vec<ChecksumEntry>, String> {
    let mut entries = Vec::new();
    for (index, raw_line) in body.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let line_no = index + 1;
        let mut parts = line.splitn(2, char::is_whitespace);
        let sha256 = parts.next().unwrap_or_default();
        let filename = parts
            .next()
            .unwrap_or_default()
            .trim_start()
            .trim_start_matches('*');
        if !is_sha256_hex(sha256) {
            return Err(format!("SHA256SUMS.txt 第 {line_no} 行校验值格式错误"));
        }
        if filename.is_empty() {
            return Err(format!("SHA256SUMS.txt 第 {line_no} 行缺少文件名"));
        }
        entries.push(ChecksumEntry {
            filename: filename.to_owned(),
            sha256: sha256.to_ascii_lowercase(),
        });
    }
    Ok(entries)
}

/// Looks up the expected lowercase hex digest for `filename`.
pub fn lookup_checksum<'a>(entries: &'a [ChecksumEntry], filename: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry.filename == filename)
        .map(|entry| entry.sha256.as_str())
}

/// Lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Verifies `bytes` against a 64-hex expected digest.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if !is_sha256_hex(&expected) {
        return Err(format!("校验值格式错误：{expected_hex}"));
    }
    let actual = sha256_hex(bytes);
    if actual == expected {
        Ok(())
    } else {
        Err(format!("SHA256 校验失败：期望 {expected}，实际 {actual}"))
    }
}

/// Verifies a downloaded asset whenever a `SHA256SUMS.txt` manifest exists.
/// A missing manifest leaves the asset unverified; a manifest that omits the
/// asset or mismatches its digest fails the update.
pub fn verify_download(
    bytes: &[u8],
    filename: &str,
    checksums_body: Option<&str>,
) -> Result<(), String> {
    let Some(body) = checksums_body else {
        return Ok(());
    };
    let entries = parse_checksums(body)?;
    let expected = lookup_checksum(&entries, filename)
        .ok_or_else(|| format!("SHA256SUMS.txt 缺少 {filename} 的校验值"))?;
    verify_sha256(bytes, expected)
}

// ---------------------------------------------------------------------------
// Status model (GPUI-free)
// ---------------------------------------------------------------------------

/// Updater phase mirrored into the status bar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdatePhase {
    #[default]
    Idle,
    Checking,
    UpToDate(Version),
    Available(UpdateCandidate),
    Downloading(Version),
    Installing(Version),
    Failed(String),
}

/// Visual category of the compact status-bar update badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateBadgeKind {
    Action,
    Busy,
    Info,
    Error,
}

/// Compact status-bar badge text + interaction category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateBadge {
    pub label: String,
    pub kind: UpdateBadgeKind,
}

impl UpdateBadge {
    /// Whether clicking the badge triggers the one-click install.
    pub fn is_actionable(&self) -> bool {
        self.kind == UpdateBadgeKind::Action
    }
}

impl UpdatePhase {
    /// A check / download / install is in flight; new requests are ignored.
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(_) | Self::Installing(_)
        )
    }

    /// One-shot feedback (manual check result / failure) that may fade out.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::UpToDate(_) | Self::Failed(_))
    }

    /// The candidate currently offered for one-click install.
    pub fn available(&self) -> Option<&UpdateCandidate> {
        match self {
            Self::Available(candidate) => Some(candidate),
            _ => None,
        }
    }

    /// Compact status-bar badge; `None` while idle (no permanent button).
    pub fn badge(&self) -> Option<UpdateBadge> {
        match self {
            Self::Idle => None,
            Self::Checking => Some(UpdateBadge {
                label: "检查更新…".to_owned(),
                kind: UpdateBadgeKind::Busy,
            }),
            Self::UpToDate(version) => Some(UpdateBadge {
                label: format!("已是最新版本 v{version}"),
                kind: UpdateBadgeKind::Info,
            }),
            Self::Available(candidate) => Some(UpdateBadge {
                label: format!("发现新版本 v{} · 立即升级", candidate.version),
                kind: UpdateBadgeKind::Action,
            }),
            Self::Downloading(version) => Some(UpdateBadge {
                label: format!("正在下载更新 v{version}…"),
                kind: UpdateBadgeKind::Busy,
            }),
            Self::Installing(version) => Some(UpdateBadge {
                label: format!("正在安装更新 v{version}…"),
                kind: UpdateBadgeKind::Busy,
            }),
            Self::Failed(message) => Some(UpdateBadge {
                label: format!("更新失败：{message}"),
                kind: UpdateBadgeKind::Error,
            }),
        }
    }
}

#[cfg(test)]
mod tests;
