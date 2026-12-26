// Embeds the icon (assets/pc6502.ico) and version details into emulator.exe,
// so Explorer, the taskbar and desktop shortcuts show the retro-monitor icon.
//
// Only runs when building on Windows for Windows: it needs the Windows SDK's
// resource compiler (rc.exe), which the GitHub Windows runners have. Linux
// builds, and `cargo check --target x86_64-pc-windows-msvc` from Linux, skip
// it; they produce the same program without an icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/pc6502.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" || !cfg!(windows) {
        return;
    }

    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/pc6502.ico")
        .set("ProductName", "PC6502 Emulator")
        .set("FileDescription", "PC6502 Emulator")
        .set("LegalCopyright", "Copyright (c) 2026 Dan Werner. MIT License.");
    if let Err(e) = res.compile() {
        // A missing resource compiler shouldn't stop the build: the program
        // works the same, just without its icon.
        println!("cargo:warning=could not embed the Windows icon: {e}");
    }
}
