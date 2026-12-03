//! Links GIO on Linux when the desktop call engine (`calls`) is built in.
//!
//! libwebrtc's desktop capturer talks to the xdg desktop portal through GDBus. Its build script
//! only asks pkg-config for glib's HEADERS and links none of it, so a binary that pulls the portal
//! capturer in fails to link on `g_dbus_*` unless something else links GIO — the same fix as
//! `native/crates/pa-conference/build.rs`, placed on the binary because the link line is its.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
    if linux && std::env::var_os("CARGO_FEATURE_CALLS").is_some() {
        // By SONAME (`+verbatim`): the runtime libraries are enough, no `-dev` package needed.
        for lib in ["gio-2.0", "gobject-2.0", "glib-2.0"] {
            println!("cargo:rustc-link-lib=dylib:+verbatim=lib{lib}.so.0");
        }
    }
}
