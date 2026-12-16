use super::archive::*;
use super::install::*;
use super::*;
use std::cell::RefCell;
use std::fs;
use std::io::{Cursor, Read, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use flate2::Compression;
use flate2::write::GzEncoder;
use zip::write::SimpleFileOptions;

const LINUX: Platform = Platform {
    os: "linux",
    arch: "x86_64",
};
const MACOS: Platform = Platform {
    os: "macos",
    arch: "aarch64",
};
const WINDOWS: Platform = Platform {
    os: "windows",
    arch: "x86_64",
};

fn temp_dir(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "typort-updater-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn release_json(tag: &str, assets: &[(&str, &str)]) -> String {
    let assets: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, url)| serde_json::json!({ "name": name, "browser_download_url": url }))
        .collect();
    serde_json::json!({ "tag_name": tag, "assets": assets }).to_string()
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn build_tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (name, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append_data(&mut header, name, *bytes).unwrap();
    }
    let encoder = builder.into_inner().unwrap();
    encoder.finish().unwrap()
}

fn serve_once(status_line: &str, body: String) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let status_line = status_line.to_owned();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 8192];
        let read = stream.read(&mut buffer).unwrap();
        let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let response = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
        stream.flush().unwrap();
        request
    });
    (format!("http://{addr}/releases/latest"), handle)
}

#[test]
fn release_tag_parsing_requires_v_prefix_and_semver() {
    assert_eq!(parse_release_version("v0.2.0"), Some(Version::new(0, 2, 0)));
    assert_eq!(
        parse_release_version("v1.2.3-beta.1"),
        Some(Version::parse("1.2.3-beta.1").unwrap())
    );
    assert_eq!(parse_release_version("0.2.0"), None, "missing v prefix");
    assert_eq!(parse_release_version("v1.2"), None, "incomplete semver");
    assert_eq!(parse_release_version("release-1"), None);
    assert_eq!(parse_release_version(""), None);
    assert_eq!(current_version(), Version::new(0, 1, 0));
}

#[test]
fn platform_targets_match_release_contract() {
    let linux = target_for(LINUX).expect("linux x64 target");
    assert_eq!(linux.asset, "typort-linux-x64.tar.gz");
    assert_eq!(linux.binary, "typort");
    assert_eq!(linux.archive, ArchiveFormat::TarGz);

    let mac = target_for(MACOS).expect("macos arm64 target");
    assert_eq!(mac.asset, "typort-macos-arm64.tar.gz");
    assert_eq!(mac.binary, "typort");
    assert_eq!(mac.archive, ArchiveFormat::TarGz);

    let windows = target_for(WINDOWS).expect("windows x64 target");
    assert_eq!(windows.asset, "typort-windows-x64.zip");
    assert_eq!(windows.binary, "typort.exe");
    assert_eq!(windows.archive, ArchiveFormat::Zip);

    assert!(
        target_for(Platform {
            os: "linux",
            arch: "aarch64"
        })
        .is_none()
    );
    assert!(
        target_for(Platform {
            os: "windows",
            arch: "aarch64"
        })
        .is_none()
    );
    assert!(
        target_for(Platform {
            os: "macos",
            arch: "x86_64"
        })
        .is_none()
    );
    assert!(
        target_for(Platform {
            os: "freebsd",
            arch: "x86_64"
        })
        .is_none()
    );
}

#[test]
fn release_json_parsing_selects_platform_asset_and_checksums() {
    let body = release_json(
        "v0.2.0",
        &[
            ("typort-windows-x64.zip", "https://example.test/win.zip"),
            ("typort-macos-arm64.tar.gz", "https://example.test/mac.tgz"),
            ("typort-linux-x64.tar.gz", "https://example.test/linux.tgz"),
            ("SHA256SUMS.txt", "https://example.test/SHA256SUMS.txt"),
            ("notes.md", "https://example.test/notes.md"),
        ],
    );
    let release = parse_release_json(&body).unwrap();
    assert_eq!(release.tag, "v0.2.0");
    assert_eq!(release.version, Version::new(0, 2, 0));
    assert_eq!(release.assets.len(), 5);

    let current = Version::new(0, 1, 0);
    let CheckOutcome::Available(linux) =
        outcome_for_release(&release, &current, target_for(LINUX).unwrap()).unwrap()
    else {
        panic!("expected linux update candidate");
    };
    assert_eq!(linux.version, Version::new(0, 2, 0));
    assert_eq!(linux.asset_name, "typort-linux-x64.tar.gz");
    assert_eq!(linux.asset_url, "https://example.test/linux.tgz");
    assert_eq!(
        linux.checksums_url.as_deref(),
        Some("https://example.test/SHA256SUMS.txt")
    );

    let CheckOutcome::Available(windows) =
        outcome_for_release(&release, &current, target_for(WINDOWS).unwrap()).unwrap()
    else {
        panic!("expected windows update candidate");
    };
    assert_eq!(windows.asset_name, "typort-windows-x64.zip");
    assert_eq!(windows.asset_url, "https://example.test/win.zip");

    let CheckOutcome::Available(macos) =
        outcome_for_release(&release, &current, target_for(MACOS).unwrap()).unwrap()
    else {
        panic!("expected macos update candidate");
    };
    assert_eq!(macos.asset_name, "typort-macos-arm64.tar.gz");

    // Equal or older versions are up to date.
    assert_eq!(
        outcome_for_release(&release, &Version::new(0, 2, 0), target_for(LINUX).unwrap()).unwrap(),
        CheckOutcome::UpToDate {
            current: Version::new(0, 2, 0)
        }
    );
    assert_eq!(
        outcome_for_release(&release, &Version::new(0, 3, 0), target_for(LINUX).unwrap()).unwrap(),
        CheckOutcome::UpToDate {
            current: Version::new(0, 3, 0)
        }
    );

    // A prerelease newer than the current stable version is offered.
    let prerelease = Release {
        tag: "v0.2.0-beta.1".to_owned(),
        version: Version::parse("0.2.0-beta.1").unwrap(),
        assets: release.assets.clone(),
    };
    assert!(matches!(
        outcome_for_release(&prerelease, &current, target_for(LINUX).unwrap()).unwrap(),
        CheckOutcome::Available(_)
    ));
}

#[test]
fn release_without_checksums_or_platform_asset_is_handled() {
    let body = release_json(
        "v0.2.0",
        &[("typort-windows-x64.zip", "https://example.test/win.zip")],
    );
    let release = parse_release_json(&body).unwrap();
    let err = outcome_for_release(&release, &Version::new(0, 1, 0), target_for(LINUX).unwrap())
        .unwrap_err();
    assert!(err.contains("typort-linux-x64.tar.gz"), "{err}");

    let body = release_json(
        "v0.2.0",
        &[("typort-linux-x64.tar.gz", "https://example.test/linux.tgz")],
    );
    let release = parse_release_json(&body).unwrap();
    let CheckOutcome::Available(candidate) =
        outcome_for_release(&release, &Version::new(0, 1, 0), target_for(LINUX).unwrap()).unwrap()
    else {
        panic!("expected candidate");
    };
    assert_eq!(candidate.checksums_url, None);
}

#[test]
fn release_json_rejects_malformed_payloads() {
    assert!(parse_release_json("not json").is_err());
    assert!(parse_release_json("{}").unwrap_err().contains("tag_name"));
    assert!(
        parse_release_json(r#"{"tag_name":123}"#)
            .unwrap_err()
            .contains("tag_name")
    );
    assert!(
        parse_release_json(r#"{"tag_name":"   "}"#)
            .unwrap_err()
            .contains("tag_name")
    );
    let err = parse_release_json(r#"{"tag_name":"0.2.0","assets":[]}"#).unwrap_err();
    assert!(err.contains("无法解析 Release tag"), "{err}");
    // Missing/malformed asset entries are skipped, valid ones survive.
    let release = parse_release_json(
        r#"{"tag_name":"v1.0.0","assets":[{"name":"a"},{"name":"","browser_download_url":"x"},{"name":"typort-linux-x64.tar.gz","browser_download_url":"https://e/x"}]}"#,
    )
    .unwrap();
    assert_eq!(release.assets.len(), 1);
    assert_eq!(release.assets[0].name, "typort-linux-x64.tar.gz");
}

#[test]
fn sha256_known_vector_and_checksum_manifest_verification() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let payload = b"release-archive-bytes";
    let digest = sha256_hex(payload);
    let manifest = format!(
        "{digest}  typort-linux-x64.tar.gz\r\n{}  *typort-windows-x64.zip\n",
        "0".repeat(64)
    );
    let entries = parse_checksums(&manifest).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].filename, "typort-linux-x64.tar.gz");
    assert_eq!(entries[0].sha256, digest);
    assert_eq!(entries[1].filename, "typort-windows-x64.zip");
    assert_eq!(
        lookup_checksum(&entries, "typort-linux-x64.tar.gz"),
        Some(digest.as_str())
    );
    assert_eq!(lookup_checksum(&entries, "missing.tgz"), None);

    verify_download(payload, "typort-linux-x64.tar.gz", Some(&manifest)).unwrap();
    verify_download(payload, "typort-linux-x64.tar.gz", None).unwrap();
    let err = verify_download(b"tampered", "typort-linux-x64.tar.gz", Some(&manifest)).unwrap_err();
    assert!(err.contains("SHA256 校验失败"), "{err}");
    let err = verify_download(payload, "typort-macos-arm64.tar.gz", Some(&manifest)).unwrap_err();
    assert!(err.contains("缺少"), "{err}");

    // Uppercase hex in the manifest is normalised.
    let upper = format!("{}  typort\n", digest.to_ascii_uppercase());
    verify_download(payload, "typort", Some(&upper)).unwrap();
    assert!(verify_sha256(payload, "not-hex").is_err());
    assert!(verify_sha256(payload, &digest[..63]).is_err());
}

#[test]
fn checksum_manifest_rejects_malformed_lines() {
    let err = parse_checksums("xyz  typort\n").unwrap_err();
    assert!(err.contains("第 1 行校验值格式错误"), "{err}");
    let err = parse_checksums(&format!("{}  \n", "a".repeat(64))).unwrap_err();
    assert!(err.contains("缺少文件名"), "{err}");
    // Blank lines and trailing CRLF are tolerated.
    let manifest = format!("\n  \n{}  typort\r\n\r\n", "b".repeat(64));
    let entries = parse_checksums(&manifest).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sha256, "b".repeat(64));
}

#[test]
fn status_bar_badge_is_only_shown_for_actionable_or_feedback_phases() {
    assert_eq!(UpdatePhase::Idle.badge(), None);
    assert!(!UpdatePhase::Idle.is_busy());
    assert!(!UpdatePhase::Idle.is_transient());

    let candidate = UpdateCandidate {
        version: Version::new(0, 2, 0),
        tag: "v0.2.0".to_owned(),
        asset_name: LINUX_ASSET_NAME.to_owned(),
        asset_url: "https://example.test/linux.tgz".to_owned(),
        checksums_url: None,
    };

    let checking = UpdatePhase::Checking.badge().unwrap();
    assert_eq!(checking.kind, UpdateBadgeKind::Busy);
    assert!(!checking.is_actionable());
    assert!(UpdatePhase::Checking.is_busy());

    let available_phase = UpdatePhase::Available(candidate.clone());
    let available = available_phase.badge().unwrap();
    assert_eq!(available.kind, UpdateBadgeKind::Action);
    assert!(available.is_actionable());
    assert!(available.label.contains("v0.2.0"), "{}", available.label);
    assert!(available.label.contains("立即升级"), "{}", available.label);
    assert_eq!(available_phase.available(), Some(&candidate));

    let up_to_date = UpdatePhase::UpToDate(Version::new(0, 1, 0));
    let info = up_to_date.badge().unwrap();
    assert_eq!(info.kind, UpdateBadgeKind::Info);
    assert!(info.label.contains("已是最新版本"), "{}", info.label);
    assert!(up_to_date.is_transient());
    assert!(!info.is_actionable());

    let downloading = UpdatePhase::Downloading(Version::new(0, 2, 0));
    assert_eq!(downloading.badge().unwrap().kind, UpdateBadgeKind::Busy);
    assert!(downloading.badge().unwrap().label.contains("正在下载"));
    assert!(downloading.is_busy());

    let installing = UpdatePhase::Installing(Version::new(0, 2, 0));
    assert_eq!(installing.badge().unwrap().kind, UpdateBadgeKind::Busy);
    assert!(installing.badge().unwrap().label.contains("正在安装"));
    assert!(installing.is_busy());

    let failed = UpdatePhase::Failed("网络超时".to_owned());
    let error = failed.badge().unwrap();
    assert_eq!(error.kind, UpdateBadgeKind::Error);
    assert!(
        error.label.contains("更新失败：网络超时"),
        "{}",
        error.label
    );
    assert!(!error.is_actionable());
    assert!(failed.is_transient());
}

#[path = "tests_install.rs"]
mod install_cases;
