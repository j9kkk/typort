//! In-binary brand mark for the titlebar and the "关于 Typort" dialog.
//!
//! The icon PNGs in `assets/icons/` are compiled into the binary with
//! `include_bytes!`, so the single-file portable executable renders the brand
//! mark with **zero runtime asset path, working-directory or `AssetSource`
//! dependency**. The same directory ships the platform icons: `typort.ico` is
//! embedded into the Windows executable by `build.rs`, `typort.icns` targets
//! macOS bundles (see `docs/ICON_DESIGN.md`).
//!
//! [`render_brand_icon`] picks the crispest embedded PNG for the requested
//! logical box: the 32×32 PNG for the 16px titlebar glyph (sharp at 1× and 2×)
//! and the 256×256 PNG for the 48px about-dialog icon.

use std::sync::{Arc, LazyLock};

use gpui::{Image, ImageFormat, Img, ObjectFit, Pixels, Styled, StyledImage, img, px};

/// 32×32 PNG of the Typort mark — served to titlebar-sized boxes.
pub const BRAND_ICON_SMALL_PNG: &[u8] = include_bytes!("../../../assets/icons/typort-32.png");
/// 256×256 PNG of the Typort mark — served to about-dialog-sized boxes.
pub const BRAND_ICON_LARGE_PNG: &[u8] = include_bytes!("../../../assets/icons/typort-256.png");

/// Edge length of the titlebar brand icon in logical pixels.
pub const TITLEBAR_ICON_SIZE: f32 = 16.0;
/// Edge length of the about-dialog brand icon in logical pixels.
pub const ABOUT_DIALOG_ICON_SIZE: f32 = 48.0;
/// Largest box (logical px) still served by the 32×32 PNG.
pub const SMALL_ICON_MAX_SIZE: f32 = 24.0;

static SMALL_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| brand_image(BRAND_ICON_SMALL_PNG));
static LARGE_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| brand_image(BRAND_ICON_LARGE_PNG));

fn brand_image(png: &'static [u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()))
}

/// Decoded brand image for a requested icon box: the 32×32 PNG up to
/// [`SMALL_ICON_MAX_SIZE`], the 256×256 PNG above it.
///
/// Both sources are built once per process from the embedded bytes (GPUI keys
/// its image cache by [`Image::id`], which hashes those bytes) — nothing is
/// read from disk at runtime.
pub fn brand_icon_image(size: Pixels) -> Arc<Image> {
    if size <= px(SMALL_ICON_MAX_SIZE) {
        SMALL_ICON.clone()
    } else {
        LARGE_ICON.clone()
    }
}

/// Renders the embedded brand icon at `size` × `size` logical pixels.
pub fn render_brand_icon(size: Pixels) -> Img {
    img(brand_icon_image(size))
        .w(size)
        .h(size)
        .flex_shrink_0()
        .object_fit(ObjectFit::Contain)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `assets/icons/typort.ico` — only read here to validate the container
    /// that `build.rs` compiles into the Windows executable.
    const BRAND_ICO: &[u8] = include_bytes!("../../../assets/icons/typort.ico");

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    /// Minimal PNG container walk: signature, chunk lengths, per-chunk CRC32,
    /// IHDR geometry, IDAT presence and a terminating IEND. Returns
    /// `(width, height)`.
    fn parse_png(png: &[u8]) -> (u32, u32) {
        assert!(png.len() > 8, "png too short: {} bytes", png.len());
        assert_eq!(&png[..8], &PNG_SIGNATURE, "bad PNG signature");

        let mut offset = 8usize;
        let mut ihdr: Option<(u32, u32, u8, u8)> = None;
        let mut saw_idat = false;
        let mut saw_iend = false;

        while offset + 8 <= png.len() {
            let len = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
            let kind = &png[offset + 4..offset + 8];
            let data_start = offset + 8;
            let data_end = data_start + len;
            assert!(
                data_end + 4 <= png.len(),
                "chunk {} overruns the file",
                String::from_utf8_lossy(kind)
            );
            let stored = u32::from_be_bytes(png[data_end..data_end + 4].try_into().unwrap());
            let computed = crc32(&png[offset + 4..data_end]);
            assert_eq!(
                stored,
                computed,
                "chunk {} CRC mismatch: stored {stored:08x} != computed {computed:08x}",
                String::from_utf8_lossy(kind)
            );
            match kind {
                b"IHDR" => {
                    assert_eq!(len, 13, "IHDR must be 13 bytes");
                    let width =
                        u32::from_be_bytes(png[data_start..data_start + 4].try_into().unwrap());
                    let height =
                        u32::from_be_bytes(png[data_start + 4..data_start + 8].try_into().unwrap());
                    let bit_depth = png[data_start + 8];
                    let color_type = png[data_start + 9];
                    assert!(width > 0 && height > 0, "zero-sized PNG {width}x{height}");
                    ihdr = Some((width, height, bit_depth, color_type));
                }
                b"IDAT" => saw_idat = true,
                b"IEND" => {
                    assert_eq!(len, 0, "IEND must be empty");
                    saw_iend = true;
                }
                _ => {}
            }
            offset = data_end + 4;
            if saw_iend {
                break;
            }
        }

        let (width, height, bit_depth, color_type) = ihdr.expect("PNG missing IHDR");
        assert!(saw_idat, "PNG missing IDAT");
        assert!(saw_iend, "PNG missing IEND");
        // The brand PNGs are 8-bit RGBA (6) or 8-bit RGB (2).
        assert_eq!(bit_depth, 8, "unexpected bit depth {bit_depth}");
        assert!(
            color_type == 6 || color_type == 2,
            "unexpected color type {color_type}"
        );
        (width, height)
    }

    #[test]
    fn embedded_brand_pngs_are_non_empty_and_decode_to_expected_sizes() {
        assert!(BRAND_ICON_SMALL_PNG.len() > 100);
        assert!(BRAND_ICON_LARGE_PNG.len() > 1_000);
        assert_eq!(parse_png(BRAND_ICON_SMALL_PNG), (32, 32));
        assert_eq!(parse_png(BRAND_ICON_LARGE_PNG), (256, 256));
    }

    #[test]
    fn brand_icon_selection_matches_requested_box() {
        assert_eq!(TITLEBAR_ICON_SIZE, 16.0);
        assert_eq!(ABOUT_DIALOG_ICON_SIZE, 48.0);

        let small = brand_icon_image(px(TITLEBAR_ICON_SIZE));
        let large = brand_icon_image(px(ABOUT_DIALOG_ICON_SIZE));
        assert_eq!(small.format, ImageFormat::Png);
        assert_eq!(large.format, ImageFormat::Png);
        assert_ne!(
            small.id(),
            large.id(),
            "small and large sources must differ"
        );
        assert_eq!(small.id(), brand_icon_image(px(16.0)).id());
        // Up to the threshold the 32×32 PNG serves the box; one step above it
        // (including the 48px about dialog) switches to the 256×256 PNG.
        assert_eq!(brand_icon_image(px(SMALL_ICON_MAX_SIZE)).id(), small.id());
        assert_eq!(
            brand_icon_image(px(SMALL_ICON_MAX_SIZE + 0.5)).id(),
            large.id()
        );
        assert_ne!(small.id(), large.id());

        // Decoded bytes are the embedded PNGs, not an external file.
        assert_eq!(small.bytes, BRAND_ICON_SMALL_PNG);
        assert_eq!(large.bytes, BRAND_ICON_LARGE_PNG);
    }

    #[test]
    fn windows_ico_container_is_valid_and_wired_into_the_build_script() {
        // ICONDIR: reserved=0, type=1 (icon), count>=1, then image entries.
        assert!(
            BRAND_ICO.len() > 1_000,
            "ico too small: {}",
            BRAND_ICO.len()
        );
        assert_eq!(&BRAND_ICO[..2], &[0, 0], "ICONDIR reserved field");
        assert_eq!(&BRAND_ICO[2..4], &[1, 0], "ICONDIR type must be 1 (icon)");
        let count = u16::from_le_bytes(BRAND_ICO[4..6].try_into().unwrap());
        assert!(count >= 1, "ico has no image entries");
        assert!(
            BRAND_ICO.len() >= 6 + 16 * usize::from(count),
            "icon directory truncated"
        );
        let mut encodings: Vec<u16> = Vec::new();
        for entry in 0..usize::from(count) {
            let base = 6 + entry * 16;
            let width = if BRAND_ICO[base] == 0 {
                256
            } else {
                u32::from(BRAND_ICO[base])
            };
            let height = if BRAND_ICO[base + 1] == 0 {
                256
            } else {
                u32::from(BRAND_ICO[base + 1])
            };
            assert_eq!(width, height, "ico entries must be square");
            let bytes = u32::from_le_bytes(BRAND_ICO[base + 8..base + 12].try_into().unwrap());
            assert!(bytes > 0, "ico entry {entry} has no image bytes");
            // The directory stores 256 as 0.
            encodings.push(if BRAND_ICO[base] == 0 {
                256
            } else {
                u16::from(BRAND_ICO[base])
            });
        }
        for expected in [16u16, 32, 48, 256] {
            assert!(
                encodings.contains(&expected),
                "ico missing {expected}px image (encodings: {encodings:?})"
            );
        }

        // build.rs is the only place that turns the .ico into Win32 resources
        // and must stay Windows-gated so Linux/macOS builds gain no dependency.
        let build_script = include_str!("../build.rs");
        assert!(build_script.contains("../../assets/icons/typort.ico"));
        assert!(build_script.contains("winresource::WindowsResource::new()"));
        assert!(build_script.contains("set_icon("));
        assert!(
            build_script.contains("cfg(target_os = \"windows\")"),
            "winresource must only run for Windows targets"
        );
    }

    #[test]
    fn winresource_is_a_windows_only_build_dependency() {
        let manifest = include_str!("../Cargo.toml");
        let (before, after) = manifest
            .split_once("[target.'cfg(windows)'.build-dependencies]")
            .expect("missing Windows-only build-dependencies section");
        assert!(after.contains("winresource"));
        assert!(
            !before.contains("winresource"),
            "winresource must not be a cross-platform dependency"
        );
    }
}
