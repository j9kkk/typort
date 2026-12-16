//! Network access (ureq + rustls) and the in-place replace/restart flow.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write as _;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use semver::Version;

use super::archive::verified_binary;
use super::{
    API_URL_ENV, BACKUP_SUFFIX, CheckOutcome, DEFAULT_RELEASE_API_URL, GITHUB_TOKEN_ENV,
    MAX_DOWNLOAD_BYTES, PlatformTarget, STAGED_SUFFIX, USER_AGENT, UpdateCandidate, current_target,
    outcome_for_release, parse_release_json,
};

const API_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Resolves the release API URL: non-empty override wins, otherwise GitHub.
pub fn resolve_api_url(override_url: Option<&str>) -> String {
    match override_url.map(str::trim) {
        Some(url) if !url.is_empty() => url.to_owned(),
        _ => DEFAULT_RELEASE_API_URL.to_owned(),
    }
}

/// Resolves the optional GitHub token (blank values are ignored).
pub fn resolve_token(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
}

/// Release API URL from `TYPORT_UPDATE_API_URL` or the default.
pub fn api_url() -> String {
    resolve_api_url(std::env::var(API_URL_ENV).ok().as_deref())
}

/// Optional GitHub token from `TYPORT_GITHUB_TOKEN`.
pub fn github_token() -> Option<String> {
    resolve_token(std::env::var(GITHUB_TOKEN_ENV).ok().as_deref())
}

/// Blocking GET returning the full body, capped at [`MAX_DOWNLOAD_BYTES`].
pub fn http_get(url: &str, token: Option<&str>, timeout: Duration) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(timeout)
        .build();
    let mut request = agent.get(url).set("User-Agent", USER_AGENT);
    if let Some(token) = token {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = request
        .call()
        .map_err(|err| format!("请求 {url} 失败：{err}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("读取 {url} 响应失败：{err}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(format!("下载 {url} 超过大小上限"));
    }
    Ok(bytes)
}

/// Queries the latest release and compares it with `current`.
pub fn check_for_update(
    current: &Version,
    target: PlatformTarget,
    url: &str,
    token: Option<&str>,
) -> Result<CheckOutcome, String> {
    let body = http_get(url, token, API_TIMEOUT)?;
    let body = String::from_utf8(body).map_err(|_| "Release 响应不是有效 UTF-8".to_owned())?;
    let release = parse_release_json(&body)?;
    outcome_for_release(&release, current, target)
}

/// Downloads the candidate asset, verifies it, stages the extracted binary
/// next to `current_exe`, swaps it in and relaunches the new executable.
pub fn download_and_install(
    candidate: &UpdateCandidate,
    current_exe: &Path,
    token: Option<&str>,
) -> Result<(), String> {
    let target = current_target().ok_or_else(|| "当前平台不支持在线升级".to_owned())?;
    let archive = http_get(&candidate.asset_url, token, DOWNLOAD_TIMEOUT)?;
    let checksums = match &candidate.checksums_url {
        Some(url) => {
            let body = http_get(url, token, API_TIMEOUT)?;
            Some(String::from_utf8(body).map_err(|_| "SHA256SUMS.txt 不是有效 UTF-8".to_owned())?)
        }
        None => None,
    };
    let binary = verified_binary(
        target,
        &candidate.asset_name,
        &archive,
        checksums.as_deref(),
    )?;
    apply_binary_update(current_exe, &binary)
}

// ---------------------------------------------------------------------------
// In-place replacement with rollback
// ---------------------------------------------------------------------------

/// Appends `suffix` to the full file name (`typort` -> `typort.old`).
pub fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Backup path `<current_exe>.old`.
pub fn backup_path(current_exe: &Path) -> PathBuf {
    sibling_with_suffix(current_exe, BACKUP_SUFFIX)
}

/// Staged binary path `<current_exe>.new`.
pub fn staged_path(current_exe: &Path) -> PathBuf {
    sibling_with_suffix(current_exe, STAGED_SUFFIX)
}

/// Removes a leftover `<current_exe>.old` from a previous update; missing
/// files and failures are ignored silently.
pub fn cleanup_old_binary(current_exe: &Path) {
    let _ = fs::remove_file(backup_path(current_exe));
}

/// Startup helper: cleans `<current_exe>.old` for the running binary.
pub fn cleanup_stale_backup() {
    if let Ok(current_exe) = std::env::current_exe() {
        cleanup_old_binary(&current_exe);
    }
}

fn write_staged_binary(staged: &Path, binary: &[u8]) -> Result<(), String> {
    let write_result: io::Result<()> = (|| {
        let mut file = File::create(staged)?;
        file.write_all(binary)?;
        file.sync_all()
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(staged);
        return Err(format!("写入临时升级文件失败：{err}"));
    }
    if let Err(err) = set_executable_permissions(staged) {
        let _ = fs::remove_file(staged);
        return Err(err);
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("设置可执行权限失败：{err}"))
}

#[cfg(not(unix))]
fn set_executable_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn restore_backup(backup: &Path, current: &Path) {
    if !backup.exists() {
        return;
    }
    let _ = fs::remove_file(current);
    let _ = fs::rename(backup, current);
}

/// Swaps `staged` over `current` and relaunches `current` through `spawn`.
///
/// Sequence: drop any stale backup, `rename(current, current.old)`,
/// `rename(staged, current)`, `spawn(current)`. Any failing step restores
/// `current.old` back to `current` before returning the error.
pub fn replace_and_restart(
    current: &Path,
    staged: &Path,
    spawn: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let backup = backup_path(current);
    if backup.exists() {
        fs::remove_file(&backup).map_err(|err| format!("清理旧备份失败：{err}"))?;
    }
    fs::rename(current, &backup).map_err(|err| format!("备份当前版本失败：{err}"))?;
    if let Err(err) = fs::rename(staged, current) {
        restore_backup(&backup, current);
        return Err(format!("替换可执行文件失败：{err}"));
    }
    if let Err(err) = spawn(current) {
        restore_backup(&backup, current);
        return Err(err);
    }
    Ok(())
}

/// Stages `binary` next to `current_exe`, swaps it in and relaunches it,
/// using an injectable `spawn` so tests can simulate launch failures.
pub fn apply_binary_update_with(
    current_exe: &Path,
    binary: &[u8],
    spawn: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let staged = staged_path(current_exe);
    write_staged_binary(&staged, binary)?;
    let result = replace_and_restart(current_exe, &staged, spawn);
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

/// Stages `binary` next to `current_exe`, swaps it in and relaunches it.
pub fn apply_binary_update(current_exe: &Path, binary: &[u8]) -> Result<(), String> {
    apply_binary_update_with(current_exe, binary, spawn_relaunched_binary)
}

fn spawn_relaunched_binary(path: &Path) -> Result<(), String> {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Direct exe spawn with CREATE_NO_WINDOW: no console flash, no .bat /
        // PowerShell helper.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("启动新版本失败：{err}"))
}
