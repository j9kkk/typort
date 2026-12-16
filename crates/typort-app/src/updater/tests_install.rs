//! Install / archive / network path tests for the updater.

use super::*;
use semver::Version;
use std::time::Duration;

#[test]
fn zip_extraction_picks_the_target_binary() {
    let archive = build_zip(&[
        ("README.txt", b"hello"),
        ("nested/typort.exe", b"windows-binary"),
    ]);
    let extracted = extract_zip_entry(&archive, "typort.exe").unwrap();
    assert_eq!(extracted, b"windows-binary");
    let err = extract_zip_entry(&archive, "typort").unwrap_err();
    assert!(err.contains("未找到 typort"), "{err}");
    assert!(extract_zip_entry(b"not a zip", "typort.exe").is_err());
}

#[test]
fn tar_gz_extraction_picks_the_target_binary() {
    let archive = build_tar_gz(&[("README.md", b"docs"), ("typort", b"unix-binary")]);
    let extracted = extract_tar_gz_entry(&archive, "typort").unwrap();
    assert_eq!(extracted, b"unix-binary");
    let nested = build_tar_gz(&[("dist/typort", b"nested-binary")]);
    assert_eq!(
        extract_tar_gz_entry(&nested, "typort").unwrap(),
        b"nested-binary"
    );
    let err = extract_tar_gz_entry(&archive, "typort.exe").unwrap_err();
    assert!(err.contains("未找到 typort.exe"), "{err}");
    assert!(extract_tar_gz_entry(b"not gzip", "typort").is_err());

    let target = target_for(LINUX).unwrap();
    assert_eq!(extract_binary(target, &archive).unwrap(), b"unix-binary");
}

#[test]
fn verified_binary_requires_checksum_when_manifest_is_present() {
    let archive = build_tar_gz(&[("typort", b"binary")]);
    let target = target_for(LINUX).unwrap();
    let digest = sha256_hex(&archive);
    let manifest = format!("{digest}  typort-linux-x64.tar.gz\n");
    assert_eq!(
        verified_binary(target, "typort-linux-x64.tar.gz", &archive, Some(&manifest)).unwrap(),
        b"binary"
    );
    assert_eq!(
        verified_binary(target, "typort-linux-x64.tar.gz", &archive, None).unwrap(),
        b"binary"
    );
    let bad = format!("{}  typort-linux-x64.tar.gz\n", "0".repeat(64));
    assert!(verified_binary(target, "typort-linux-x64.tar.gz", &archive, Some(&bad)).is_err());
}

#[test]
fn replace_and_restart_swaps_in_new_binary_and_keeps_rollback_copy() {
    let dir = temp_dir("swap");
    let current = dir.join("typort");
    let staged = staged_path(&current);
    fs::write(&current, b"old-binary").unwrap();
    fs::write(&staged, b"new-binary").unwrap();

    let launched: RefCell<Option<PathBuf>> = RefCell::new(None);
    replace_and_restart(&current, &staged, |path| {
        *launched.borrow_mut() = Some(path.to_path_buf());
        Ok(())
    })
    .unwrap();

    assert_eq!(fs::read(&current).unwrap(), b"new-binary");
    assert_eq!(fs::read(backup_path(&current)).unwrap(), b"old-binary");
    assert!(!staged.exists(), "staged binary was renamed into place");
    assert_eq!(launched.into_inner().as_deref(), Some(current.as_path()));

    cleanup_old_binary(&current);
    assert!(!backup_path(&current).exists());
    cleanup_old_binary(&current); // missing backup is silently ignored
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replace_and_restart_drops_stale_backup_before_swapping() {
    let dir = temp_dir("stale-backup");
    let current = dir.join("typort");
    let staged = staged_path(&current);
    let backup = backup_path(&current);
    fs::write(&current, b"old").unwrap();
    fs::write(&staged, b"new").unwrap();
    fs::write(&backup, b"stale").unwrap();

    replace_and_restart(&current, &staged, |_| Ok(())).unwrap();
    assert_eq!(fs::read(&current).unwrap(), b"new");
    assert_eq!(fs::read(&backup).unwrap(), b"old");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replace_and_restart_rolls_back_when_spawn_fails() {
    let dir = temp_dir("rollback-spawn");
    let current = dir.join("typort");
    let staged = staged_path(&current);
    fs::write(&current, b"old-binary").unwrap();
    fs::write(&staged, b"new-binary").unwrap();

    let err = replace_and_restart(
        &current,
        &staged,
        |_| Err("启动新版本失败：boom".to_owned()),
    )
    .unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(
        fs::read(&current).unwrap(),
        b"old-binary",
        "original binary restored"
    );
    assert!(
        !backup_path(&current).exists(),
        "backup was moved back into place"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replace_and_restart_rolls_back_when_staged_rename_fails() {
    let dir = temp_dir("rollback-rename");
    let current = dir.join("typort");
    let staged = staged_path(&current);
    fs::write(&current, b"old-binary").unwrap();
    // staged is intentionally missing, so `rename(staged, current)` fails.

    let launched = RefCell::new(false);
    let err = replace_and_restart(&current, &staged, |_| {
        *launched.borrow_mut() = true;
        Ok(())
    })
    .unwrap_err();
    assert!(err.contains("替换可执行文件失败"), "{err}");
    assert!(!launched.into_inner(), "new binary must not be launched");
    assert_eq!(fs::read(&current).unwrap(), b"old-binary");
    assert!(!backup_path(&current).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn apply_binary_update_stages_executable_and_rolls_back() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("apply");
    let current = dir.join("typort");
    fs::write(&current, b"old-binary").unwrap();

    apply_binary_update_with(&current, b"new-binary", |_| Ok(())).unwrap();
    assert_eq!(fs::read(&current).unwrap(), b"new-binary");
    assert_eq!(fs::read(backup_path(&current)).unwrap(), b"old-binary");
    assert!(!staged_path(&current).exists());
    let mode = fs::metadata(&current).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "unix binary must be executable");

    // Launch failure rolls the staged update back.
    let err = apply_binary_update_with(&current, b"broken-binary", |_| {
        Err("启动新版本失败：boom".to_owned())
    })
    .unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(fs::read(&current).unwrap(), b"new-binary");
    assert!(!backup_path(&current).exists());
    assert!(!staged_path(&current).exists());

    // A staging write failure leaves the running binary untouched.
    fs::create_dir(staged_path(&current)).unwrap();
    let err = apply_binary_update_with(&current, b"other", |_| Ok(())).unwrap_err();
    assert!(err.contains("写入临时升级文件失败"), "{err}");
    assert_eq!(fs::read(&current).unwrap(), b"new-binary");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn env_override_and_token_resolution() {
    assert_eq!(resolve_api_url(None), DEFAULT_RELEASE_API_URL);
    assert_eq!(resolve_api_url(Some("   ")), DEFAULT_RELEASE_API_URL);
    assert_eq!(
        resolve_api_url(Some(" http://127.0.0.1:8080/latest ")),
        "http://127.0.0.1:8080/latest"
    );
    assert_eq!(resolve_token(None), None);
    assert_eq!(resolve_token(Some("  ")), None);
    assert_eq!(resolve_token(Some(" tok123 ")).as_deref(), Some("tok123"));
    assert_eq!(API_URL_ENV, "TYPORT_UPDATE_API_URL");
    assert_eq!(GITHUB_TOKEN_ENV, "TYPORT_GITHUB_TOKEN");
    assert_eq!(CHECKSUMS_ASSET_NAME, "SHA256SUMS.txt");
}

#[test]
fn http_get_reads_body_and_sends_bearer_token() {
    let body = r#"{"ok":true}"#.to_owned();
    let (url, server) = serve_once("200 OK", body.clone());
    let bytes = http_get(&url, Some("secret-token"), Duration::from_secs(5)).unwrap();
    assert_eq!(String::from_utf8(bytes).unwrap(), body);
    let request = server.join().unwrap();
    assert!(
        request.starts_with("GET /releases/latest HTTP/1.1"),
        "{request}"
    );
    let lower = request.to_ascii_lowercase();
    assert!(
        lower.contains("authorization: bearer secret-token"),
        "{request}"
    );
    assert!(lower.contains("user-agent: typort/"), "{request}");

    // HTTP errors surface as Err.
    let (url, server) = serve_once("404 Not Found", "{}".to_owned());
    let err = http_get(&url, None, Duration::from_secs(5)).unwrap_err();
    let request = server.join().unwrap();
    assert!(!request.to_ascii_lowercase().contains("authorization:"));
    assert!(err.contains("404") || err.contains("失败"), "{err}");
}

#[test]
fn check_for_update_queries_override_endpoint_end_to_end() {
    let target = target_for(LINUX).unwrap();
    let body = release_json(
        "v0.2.0",
        &[
            ("typort-linux-x64.tar.gz", "https://example.test/linux.tgz"),
            ("SHA256SUMS.txt", "https://example.test/SHA256SUMS.txt"),
        ],
    );
    let (url, server) = serve_once("200 OK", body);
    let outcome = check_for_update(&Version::new(0, 1, 0), target, &url, None).unwrap();
    let _ = server.join().unwrap();
    let CheckOutcome::Available(candidate) = outcome else {
        panic!("expected available update");
    };
    assert_eq!(candidate.version, Version::new(0, 2, 0));
    assert_eq!(candidate.asset_name, "typort-linux-x64.tar.gz");

    let body = release_json("v0.1.0", &[]);
    let (url, server) = serve_once("200 OK", body);
    let outcome = check_for_update(&Version::new(0, 1, 0), target, &url, None).unwrap();
    let _ = server.join().unwrap();
    assert_eq!(
        outcome,
        CheckOutcome::UpToDate {
            current: Version::new(0, 1, 0)
        }
    );
}
