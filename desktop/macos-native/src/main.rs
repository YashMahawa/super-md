//! Reze for macOS: a native AppKit window (through objc2) on the shared Rust
//! document engine. Text is drawn by TextKit (NSTextView), so selection,
//! find, spelling, dictation and accessibility come from the system.

#[cfg(target_os = "macos")]
mod app;
#[cfg(target_os = "macos")]
mod math;
#[cfg(target_os = "macos")]
mod style;

#[cfg(target_os = "macos")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Reze for macOS runs only on macOS.");
}
