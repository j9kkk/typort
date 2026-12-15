//! Typort desktop entry point.
//!
//! M1-1 boots the native GPUI platform loop as a cross-platform compilation
//! target; the workspace window, menus and file operations land in M1-4.

fn main() {
    gpui_platform::application().run(|_cx| {
        // M1-4 opens the WorkspaceView here.
    });
}
