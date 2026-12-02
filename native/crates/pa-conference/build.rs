//! Links GIO on Linux when the engine is built.
//!
//! libwebrtc's desktop capturer talks to the xdg desktop portal through GDBus. Its build script
//! only asks pkg-config for glib's HEADERS ("because we only require headers") and links none of
//! it, so a binary that pulls the portal capturer in fails to link on `g_dbus_*` unless something
//! else links GIO. This is that something. The AppImage must carry libgio/libglib (see
//! `native/docs/OPEN.md`, "pa-conference").

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
    if linux && std::env::var_os("CARGO_FEATURE_LIVEKIT").is_some() {
        for lib in ["gio-2.0", "gobject-2.0", "glib-2.0"] {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
}
