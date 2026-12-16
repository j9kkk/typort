//! Archive extraction (zip on Windows, tar.gz on macOS/Linux).

use std::io::{Cursor, Read};

use flate2::read::GzDecoder;

use super::{ArchiveFormat, MAX_DOWNLOAD_BYTES, PlatformTarget, verify_download};

fn basename_matches(path: &str, expected: &str) -> bool {
    path.rsplit(['/', '\\']).next() == Some(expected)
}

fn read_limited(reader: impl Read, label: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("解压 {label} 失败：{err}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(format!("解压 {label} 超过大小上限"));
    }
    Ok(bytes)
}

/// Extracts the entry named `binary_name` (root or nested) from a zip archive.
pub fn extract_zip_entry(archive: &[u8], binary_name: &str) -> Result<Vec<u8>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|err| format!("打开 zip 失败：{err}"))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("读取 zip 条目失败：{err}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|err| format!("读取 zip 条目名失败：{err}"))?;
        if basename_matches(name.as_ref(), binary_name) {
            return read_limited(&mut entry, binary_name);
        }
    }
    Err(format!("压缩包中未找到 {binary_name}"))
}

/// Extracts the entry named `binary_name` (root or nested) from a `.tar.gz`.
pub fn extract_tar_gz_entry(archive: &[u8], binary_name: &str) -> Result<Vec<u8>, String> {
    let decoder = GzDecoder::new(Cursor::new(archive));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|err| format!("打开 tar.gz 失败：{err}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|err| format!("读取 tar.gz 条目失败：{err}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|err| format!("读取 tar.gz 条目路径失败：{err}"))?;
        let matches = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == binary_name);
        if matches {
            return read_limited(&mut entry, binary_name);
        }
    }
    Err(format!("压缩包中未找到 {binary_name}"))
}

/// Extracts the target binary from the platform's release archive.
pub fn extract_binary(target: PlatformTarget, archive: &[u8]) -> Result<Vec<u8>, String> {
    match target.archive {
        ArchiveFormat::Zip => extract_zip_entry(archive, target.binary),
        ArchiveFormat::TarGz => extract_tar_gz_entry(archive, target.binary),
    }
}

/// Verifies the downloaded archive against the optional manifest, then
/// extracts the target binary.
pub fn verified_binary(
    target: PlatformTarget,
    asset_name: &str,
    archive: &[u8],
    checksums_body: Option<&str>,
) -> Result<Vec<u8>, String> {
    verify_download(archive, asset_name, checksums_body)?;
    extract_binary(target, archive)
}
