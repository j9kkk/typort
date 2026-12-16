//! Build script: embeds `assets/icons/typort.ico` into the Windows
//! executable's Win32 resource table so Explorer, the taskbar and Alt+Tab all
//! show the Typort brand mark.
//!
//! `winresource` is declared under `[target.'cfg(windows)'.build-dependencies]`
//! in `Cargo.toml`, so it only exists for Windows targets. Build scripts are
//! compiled for the *host*, so the resource step is gated with
//! `#[cfg(target_os = "windows")]`: native Windows builds (the CI
//! `windows-latest` runner) compile the icon, and Linux/macOS builds pull in
//! no extra dependency and emit no resource work. `assets/icons/typort.ico`
//! carries 16/24/32/48/64/128/256 px images (`docs/ICON_DESIGN.md`).
//!
//! The icon lives inside the binary, so the release archive keeps exactly one
//! root entry (`typort.exe`) — the online-updater contract.

/// Path to the multi-resolution Windows icon, relative to this crate.
const ICON_PATH: &str = "../../assets/icons/typort.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON_PATH}");

    #[cfg(target_os = "windows")]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(ICON_PATH);
        resource
            .compile()
            .expect("failed to compile the Typort Windows icon resource");
    }
}
