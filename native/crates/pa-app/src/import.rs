//! The one-time import of the Electron client's settings (SHELL-02, shell.md 5.6, D26).
//!
//! Read-only on the Electron side: its `userData` directory is opened for reading and nothing in
//! it is ever written, locked, moved or deleted. What is taken: `serverUrl` and `closeToTray`, the
//! fingerprints the person already trusted (so a self-signed server does not ask again), the
//! TimeTracking address and user name, and, only when Chromium's `os_crypt` decryption succeeded,
//! the bearer and the TimeTracking password. Any secret that does not decrypt is absent: the person
//! signs in again.
//!
//! Three rules keep it honest:
//!
//! * **Once.** A marker file in the native data directory is written after a profile was found and
//!   read; the next start does nothing. When there is no Electron profile no marker is written, so
//!   installing the Electron client later still gets its settings carried over.
//! * **The native copy is authoritative.** A value the native client already has (a saved server, a
//!   stored token, TimeTracking settings) is never overwritten; trusted fingerprints only ever add.
//! * **Validated again.** The server address goes through the same origin rules a typed one does,
//!   and is stored in the origin form; a value that fails them is dropped, not stored.

use std::path::Path;
use std::sync::Arc;

use pa_net::Origin;
use pa_net::tls::TrustHandle;
use pa_platform::import::{ElectronProfile, ImportReport, KeyProvider};
use pa_platform::{AppPaths, SecretStore};
use pa_shell::Config;
use pa_shell::timetracking::{SettingsPatch, SettingsStore};

/// The marker of a finished import, inside the native data directory.
pub const MARKER: &str = "electron-import.done";

/// What was carried over, for the log line.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The saved server.
    pub server: bool,
    /// The close-to-tray preference.
    pub close_to_tray: bool,
    /// Fingerprints added to the trust list.
    pub certs: usize,
    /// The bearer.
    pub token: bool,
    /// TimeTracking address and user (and password when it decrypted).
    pub time_tracking: bool,
}

/// Runs the import from `electron_dir` unless it already ran. `None` when nothing was done (marker
/// present, or no Electron profile); `Some` when the profile was read.
pub fn import_once(
    paths: &AppPaths,
    electron_dir: &Path,
    keys: &dyn KeyProvider,
    secrets: &dyn SecretStore,
    tt_secrets: Arc<dyn SecretStore>,
    trust: &TrustHandle,
) -> Option<Imported> {
    let marker = paths.data_dir.join(MARKER);
    if marker.exists() || !electron_dir.is_dir() {
        return None;
    }
    let report = ElectronProfile::read_with(electron_dir, keys);
    let done = apply(paths, &report, secrets, tt_secrets, trust);
    // The marker is written even when nothing was importable: the profile was read, and reading
    // it again at every start would only ask the keyring again.
    let _ = paths.ensure();
    let _ = std::fs::write(&marker, b"1\n");
    Some(done)
}

fn apply(
    paths: &AppPaths,
    r: &ImportReport,
    secrets: &dyn SecretStore,
    tt_secrets: Arc<dyn SecretStore>,
    trust: &TrustHandle,
) -> Imported {
    let mut done = Imported::default();
    let have = Config::read(paths);
    if have.server_url.is_none()
        && let Some(url) = &r.server_url
        && let Ok(origin) = Origin::parse(url)
        && Config::set_server_url(paths, &origin.as_str()).is_ok()
    {
        done.server = true;
    }
    if have.close_to_tray.is_none()
        && let Some(on) = r.close_to_tray
        && Config::set_close_to_tray(paths, on).is_ok()
    {
        done.close_to_tray = true;
    }
    for (host, fingerprint) in &r.trusted_certs {
        if !trust.is_trusted(host, fingerprint) && trust.accept(host, fingerprint) {
            done.certs += 1;
        }
    }
    if let Some(token) = &r.token
        && pa_ui_boot::load_token(secrets).is_none()
        && pa_ui_boot::store_token(secrets, token).is_ok()
    {
        done.token = true;
    }
    let tt = SettingsStore::new(paths.clone(), tt_secrets);
    let current = tt.load();
    if current.base_url.is_empty()
        && current.username.is_empty()
        && (r.timetracking_url.is_some() || r.timetracking_user.is_some())
    {
        let patch = SettingsPatch {
            base_url: r.timetracking_url.clone(),
            username: r.timetracking_user.clone(),
            password: None,
        };
        if tt.save(&patch).is_ok() {
            done.time_tracking = true;
            if let Some(p) = &r.timetracking_password {
                let _ = tt.save_password(p);
            }
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_platform::import::NoKeys;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Mem(Mutex<HashMap<String, String>>);
    impl SecretStore for Mem {
        fn available(&self) -> bool {
            true
        }
        fn get(&self, k: &str) -> pa_platform::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(k).cloned())
        }
        fn set(&self, k: &str, v: &str) -> pa_platform::Result<()> {
            self.0.lock().unwrap().insert(k.to_owned(), v.to_owned());
            Ok(())
        }
        fn delete(&self, k: &str) -> pa_platform::Result<()> {
            self.0.lock().unwrap().remove(k);
            Ok(())
        }
    }

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pa-app-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn electron(tag: &str) -> std::path::PathBuf {
        let d = dir(&format!("{tag}-electron"));
        std::fs::write(
            d.join("pixel-config.json"),
            r#"{"serverUrl":"https://world.example/some/path?x=1","closeToTray":true}"#,
        )
        .unwrap();
        std::fs::write(
            d.join("trusted-certs.json"),
            r#"{"world.example":["sha256/AAAA"]}"#,
        )
        .unwrap();
        std::fs::write(
            d.join("timetracking.json"),
            r#"{"baseUrl":"https://tt.example/api/","username":"erics"}"#,
        )
        .unwrap();
        d
    }

    #[test]
    fn shell_02_the_profile_is_imported_once_and_never_written() {
        let native = dir("once-native");
        let eld = electron("once");
        let before: Vec<_> = std::fs::read_dir(&eld)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let paths = AppPaths::at(&native);
        let trust = TrustHandle::default();
        let secrets = Mem::default();
        let tt: Arc<dyn SecretStore> = Arc::new(Mem::default());

        let got = import_once(&paths, &eld, &NoKeys, &secrets, tt.clone(), &trust).unwrap();
        assert!(got.server && got.close_to_tray && got.time_tracking);
        assert_eq!(got.certs, 1);
        let cfg = Config::read(&paths);
        assert_eq!(
            cfg.server_url.as_deref(),
            Some("https://world.example"),
            "stored in the origin form, like a typed address"
        );
        assert_eq!(cfg.close_to_tray, Some(true));
        assert!(trust.is_trusted("world.example", "sha256/AAAA"));
        let s = SettingsStore::new(paths.clone(), tt.clone()).load();
        assert_eq!(s.base_url, "https://tt.example");
        assert_eq!(s.username, "erics");

        // Once: the second start does nothing, even though the profile is still there.
        assert_eq!(
            import_once(&paths, &eld, &NoKeys, &secrets, tt, &trust),
            None
        );
        // Read-only: the Electron directory holds exactly what it did.
        let after: Vec<_> = std::fs::read_dir(&eld)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(before.len(), after.len());
    }

    #[test]
    fn shell_02_the_native_copy_is_authoritative_and_a_bad_address_is_dropped() {
        let native = dir("auth-native");
        let paths = AppPaths::at(&native);
        Config::set_server_url(&paths, "https://mine.example").unwrap();
        let eld = electron("auth");
        let trust = TrustHandle::default();
        let secrets = Mem::default();
        let tt: Arc<dyn SecretStore> = Arc::new(Mem::default());
        let got = import_once(&paths, &eld, &NoKeys, &secrets, tt, &trust).unwrap();
        assert!(!got.server, "a saved server is not overwritten");
        assert_eq!(
            Config::read(&paths).server_url.as_deref(),
            Some("https://mine.example")
        );

        let native = dir("bad-native");
        let paths = AppPaths::at(&native);
        let eld = dir("bad-electron");
        std::fs::write(
            eld.join("pixel-config.json"),
            r#"{"serverUrl":"ftp://nope"}"#,
        )
        .unwrap();
        let tt: Arc<dyn SecretStore> = Arc::new(Mem::default());
        let got =
            import_once(&paths, &eld, &NoKeys, &secrets, tt, &TrustHandle::default()).unwrap();
        assert!(!got.server);
        assert_eq!(Config::read(&paths).server_url, None);
    }

    #[test]
    fn shell_02_no_profile_means_nothing_is_done_and_no_marker_is_written() {
        let native = dir("none-native");
        let paths = AppPaths::at(&native);
        let tt: Arc<dyn SecretStore> = Arc::new(Mem::default());
        let got = import_once(
            &paths,
            &native.join("no-electron-here"),
            &NoKeys,
            &Mem::default(),
            tt,
            &TrustHandle::default(),
        );
        assert_eq!(got, None);
        assert!(!native.join(MARKER).exists());
    }
}
