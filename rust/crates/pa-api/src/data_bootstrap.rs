//! Development-only conveniences — a port of `server/src/dataBootstrap.ts`.
//!
//! Gated on nobody having set `PIXEL_STREAM_DATA_DIR` (the caller checks
//! [`crate::ApiConfig::dev_data_dir`]): the data directory is created, and a database is adopted
//! from a former default path when the checkout has none. The self-signed certificate is NOT
//! generated here: this server serves plain HTTP and leaves TLS to the reverse proxy (and a
//! certificate in a deployment's data dir would flip the Node server to HTTPS behind Caddy).

use std::path::{Path, PathBuf};

fn legacy_databases(data_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![data_dir.join("..").join("pixel.db")];
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join(".pixel-agents2/pixel.db"));
    }
    v
}

pub fn bootstrap_data_dir(dir: &Path) {
    let existed = dir.exists();
    if let Err(e) = std::fs::create_dir_all(dir) {
        tracing::error!("[data] cannot create {}: {e}", dir.display());
        return;
    }
    if !existed {
        tracing::info!("[data] created {}", dir.display());
    }
    let target = dir.join("pixel.db");
    if target.exists() {
        return;
    }
    if let Some(src) = legacy_databases(dir).into_iter().find(|p| p.exists()) {
        match std::fs::copy(&src, &target) {
            Ok(_) => tracing::info!(
                "[data] adopted the database from {} (the original is left in place)",
                src.display()
            ),
            Err(e) => tracing::warn!("[data] could not adopt {}: {e}", src.display()),
        }
    }
}
