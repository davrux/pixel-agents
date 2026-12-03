//! Crypto state, unlock, the secret-storage broker, set-up recovery, key backup, the device
//! panel, and room-key export / import (MATRIX-23..31, MATRIX-35).
//!
//! matrix-sdk has no `getSecretStorageKey` callback: it never asks the app for the key, the app
//! hands it the key. The broker of MATRIX-25 is therefore explicit here: an operation that needs
//! the 4S key and finds the device locked calls [`Engine::await_secret`], which raises the state
//! to `Locked`, tells the app to jump to the unlock field, and waits up to five minutes for
//! `unlock` to succeed or for `cancel_unlock`. At most one request is outstanding; a new one
//! cancels the old.
//!
//! Ported from `native/crates/pa-matrix-session/src/crypto.rs`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use matrix_sdk::Client;
use matrix_sdk::encryption::backups::BackupState;
use matrix_sdk::encryption::recovery::RecoveryState;
use matrix_sdk::ruma::api::client::uiaa;
use serde_json::Value;
use tokio::sync::watch;

use crate::session::engine::{Broker, CryptoStorage, Engine, lock};
#[cfg(not(target_family = "wasm"))]
use crate::session::error::ApiError;
use crate::session::error::MatrixError;
use crate::session::format::{KeyImportResult, progress_percent};
#[cfg(not(target_family = "wasm"))]
use crate::session::keyfile::{self, KeyFileError, KeyFileErrorKind};
use crate::session::recovery_key;
use crate::session::texts;
use crate::session::types::*;

/// MATRIX-25: how long a secret request waits.
pub const UNLOCK_WAIT: Duration = Duration::from_secs(5 * 60);

/// Asks for the account password (UIA at set-up, MATRIX-26): the message to show, the answer or
/// `None` when the user cancelled.
pub type PasswordPrompt = Arc<dyn Fn(String) -> crate::rt::BoxFuture<'static, Option<String>> + Send + Sync>;

impl Engine {
    fn client(&self) -> Option<Client> {
        self.view_read().client.as_ref().map(|c| c.sdk.clone())
    }

    // --------------------------------------------------------------------- state (§4.4)

    /// Derives the crypto state from what the homeserver and the store say.
    pub(crate) async fn derive_crypto_state(&self) -> CryptoState {
        let (client, storage) = {
            let v = self.view_read();
            (v.client.as_ref().map(|c| c.sdk.clone()), v.storage)
        };
        let Some(client) = client else {
            return CryptoState::Unavailable;
        };
        if storage == Some(CryptoStorage::Memory) {
            return CryptoState::MemoryOnly;
        }
        let enc = client.encryption();
        match enc.secret_storage().fetch_default_key_id().await {
            // A network failure is never "never set up": a false statement about a
            // security-critical fact.
            Err(_) => CryptoState::Unknown,
            Ok(None) => CryptoState::NeverSetUp,
            Ok(Some(raw)) => {
                if raw.deserialize().is_err() {
                    // Account data cannot be deleted; an empty default key means "disabled".
                    return CryptoState::NeverSetUp;
                }
                if enc.recovery().state() == RecoveryState::Enabled || enc.backups().are_enabled().await {
                    CryptoState::Ready
                } else {
                    CryptoState::Locked
                }
            }
        }
    }

    /// `refresh()`: derives and publishes. Does nothing once the client is gone, so a destroyed
    /// session never ends up reporting `Locked`.
    pub(crate) async fn refresh_crypto(&self) {
        let state = self.derive_crypto_state().await;
        if self.view_read().client.is_none() {
            return;
        }
        // An unlock in progress or a wrong key stays as it is until it resolves.
        let cur = self.view_read().crypto;
        if matches!(cur, CryptoState::Unlocking) {
            return;
        }
        self.set_crypto(state);
    }

    // ---------------------------------------------------------------------------- broker

    /// Settles the outstanding secret request, if any.
    pub(crate) fn settle_broker(&self, unlocked: bool) {
        let b = lock(&self.broker).take();
        if let Some(b) = b {
            b.timer.abort();
            let _ = b.tx.send(unlocked);
        }
    }

    /// MATRIX-25: raise a secret request and wait for the user. `true` when the device was
    /// unlocked meanwhile.
    pub(crate) async fn await_secret(self: &Arc<Self>) -> bool {
        let has_passphrase = match self.key_description().await {
            Some((_, has_pass)) => has_pass,
            None => false,
        };
        self.set_crypto(CryptoState::Locked);
        self.emit(SessionSignal::SecretRequest { has_passphrase });
        let (tx, rx) = tokio::sync::oneshot::channel();
        let me = self.clone();
        let timer = self.spawner.spawn(async move {
            crate::rt::sleep(UNLOCK_WAIT).await;
            // The timer's own entry is the one to settle.
            me.settle_broker(false);
        });
        // A stale request still waiting is resolved "no key" rather than leaked.
        let old = lock(&self.broker).replace(Broker { tx, timer });
        if let Some(old) = old {
            old.timer.abort();
            let _ = old.tx.send(false);
        }
        rx.await.unwrap_or(false)
    }

    /// The default key's id and whether its description offers a passphrase.
    async fn key_description(&self) -> Option<(String, bool)> {
        let client = self.client()?;
        let raw = client
            .encryption()
            .secret_storage()
            .fetch_default_key_id()
            .await
            .ok()??;
        let key_id = raw.deserialize().ok()?.key_id;
        let event_type = matrix_sdk::ruma::events::GlobalAccountDataEventType::SecretStorageKey(key_id.clone());
        let ev = client.account().fetch_account_data(event_type).await.ok()??;
        let v: Value = serde_json::from_str(ev.json().get()).ok()?;
        let has_pass = v
            .get("content")
            .and_then(|c| c.get("passphrase"))
            .is_some_and(Value::is_object);
        Some((key_id, has_pass))
    }

    // ----------------------------------------------------------------------------- unlock

    /// MATRIX-24. The input is tried as a recovery key and, failing that, as a passphrase.
    pub(crate) async fn unlock(self: &Arc<Self>, input: &str) -> UnlockOutcome {
        let Some(client) = self.client() else {
            return UnlockOutcome::Error;
        };
        let Some((_, has_passphrase)) = self.key_description().await else {
            return UnlockOutcome::Error;
        };
        if !recovery_key::looks_like_key(input) && !has_passphrase {
            return UnlockOutcome::NoPassphrase;
        }
        self.set_crypto(CryptoState::Unlocking);
        match client.encryption().recovery().recover(input).await {
            Ok(()) => {
                self.set_crypto(CryptoState::Ready);
                // The secrets just imported include the backup key, which the SDK turns into a
                // running backup engine itself; the device list may have changed.
                self.emit(SessionSignal::Devices);
                self.settle_broker(true);
                UnlockOutcome::Ok
            }
            Err(matrix_sdk::encryption::recovery::RecoveryError::SecretStorage(
                matrix_sdk::encryption::secret_storage::SecretStorageError::SecretStorageKey(_),
            )) => {
                // A wrong key leaves a pending request open: another try is possible.
                self.set_crypto(CryptoState::WrongKey);
                UnlockOutcome::WrongKey
            }
            Err(e) => {
                tracing::warn!("matrix: unlock failed: {e}");
                // The check itself failed: nothing was learnt about the key, so the device is as
                // locked as it was and the line says `Couldn't check that key — try again.`
                self.set_crypto(CryptoState::Locked);
                UnlockOutcome::Error
            }
        }
    }

    // ------------------------------------------------------------------------ set up recovery

    /// MATRIX-26.
    pub(crate) async fn set_up_recovery(
        self: &Arc<Self>,
        ask_password: PasswordPrompt,
    ) -> Result<SetUpOutcome, MatrixError> {
        let Some(client) = self.client() else {
            return Err(MatrixError::EncryptionNotAvailable);
        };
        let enc = client.encryption();
        let user = client
            .user_id()
            .map(ToString::to_string)
            .ok_or(MatrixError::NotSignedIn)?;

        // Cross-signing first. The upload is tried with no auth; a homeserver that demands
        // user-interactive auth and offers a single-stage password flow gets the password. Never
        // a reset: that would invalidate every existing verification.
        //
        // "Needed" is decided by what the HOMESERVER holds, not by the local store:
        // `bootstrap_cross_signing_if_needed` asks the store, and the store already has the new
        // identity after a first attempt that the server refused (the cancelled password prompt),
        // so the retry would skip the upload and go on to build secret storage on keys nobody
        // else can see (DEV-MXS-06). The TypeScript has the same shape and the same hole.
        if !self.own_cross_signing_published(&client, &user).await? {
            match enc.bootstrap_cross_signing(None).await {
                Ok(()) => {}
                Err(e) => {
                    let Some(info) = e.as_uiaa_response().cloned() else {
                        return Err(MatrixError::from(&e));
                    };
                    let password_flow = info
                        .flows
                        .iter()
                        .any(|f| f.stages.len() == 1 && f.stages[0] == uiaa::AuthType::Password);
                    if !password_flow {
                        return Err(MatrixError::UnsupportedAuth);
                    }
                    let Some(password) = ask_password(texts::CONFIRM_PASSWORD.to_owned()).await else {
                        return Err(MatrixError::Cancelled);
                    };
                    let mut pw = uiaa::Password::new(
                        uiaa::UserIdentifier::Matrix(uiaa::MatrixUserIdentifier::new(user.clone())),
                        password,
                    );
                    pw.session = info.session.clone();
                    enc.bootstrap_cross_signing(Some(uiaa::AuthData::Password(pw)))
                        .await
                        .map_err(MatrixError::from)?;
                }
            }
        }

        // 4S already there: the caller is told, and falls into the unlock flow.
        if enc.secret_storage().is_enabled().await.map_err(MatrixError::from)? {
            self.refresh_crypto().await;
            return Ok(SetUpOutcome::AlreadySetUp);
        }

        // A new backup only when the account has none: replacing one orphans every key in it.
        let backup_exists = enc
            .backups()
            .fetch_exists_on_server()
            .await
            .map_err(MatrixError::from)?;
        if !backup_exists {
            enc.recovery()
                .enable_backup()
                .await
                .map_err(|e| MatrixError::Other(e.to_string()))?;
        }
        let store = enc
            .secret_storage()
            .create_secret_store()
            .await
            .map_err(|e| MatrixError::Other(e.to_string()))?;
        let key = store.secret_storage_key();
        self.refresh_crypto().await;
        self.emit(SessionSignal::Devices);
        Ok(SetUpOutcome::Created { key })
    }

    /// Whether the homeserver already publishes a master cross-signing key for `user`.
    async fn own_cross_signing_published(&self, client: &Client, user: &str) -> Result<bool, MatrixError> {
        use matrix_sdk::ruma::api::client::keys::get_keys;
        let me: matrix_sdk::ruma::OwnedUserId = user.parse().map_err(|_| MatrixError::NotSignedIn)?;
        let mut req = get_keys::v3::Request::new();
        req.device_keys.insert(me.clone(), Vec::new());
        let resp = client
            .send(req)
            .await
            .map_err(|e| MatrixError::from(matrix_sdk::Error::from(e)))?;
        Ok(resp.master_keys.contains_key(&me))
    }

    // ----------------------------------------------------------------------------- backup

    /// MATRIX-27: the chip. A failed read shows `Not connected`.
    pub(crate) async fn backup_status(&self) -> BackupStatus {
        use matrix_sdk::ruma::api::client::backup::get_latest_backup_info;
        let Some(client) = self.client() else {
            return BackupStatus::default();
        };
        let active = client.encryption().backups().are_enabled().await;
        if !active {
            return BackupStatus::default();
        }
        let version = client
            .send(get_latest_backup_info::v3::Request::new())
            .await
            .ok()
            .map(|r| r.version);
        BackupStatus { version, active: true }
    }

    /// Makes sure the backup engine runs on this device: when it does not and the account has a
    /// backup, the backup key lives in secret storage, so the device asks for the recovery key
    /// (MATRIX-25) whatever state it is in, and the unlock hands the key over. `false` when there
    /// is nothing to connect to or the user cancelled.
    async fn ensure_backup_running(self: &Arc<Self>, client: &Client) -> Result<bool, MatrixError> {
        let backups = client.encryption().backups();
        if backups.are_enabled().await {
            return Ok(true);
        }
        if !backups.fetch_exists_on_server().await.map_err(MatrixError::from)? {
            return Ok(false);
        }
        if !self.await_secret().await {
            return Ok(false);
        }
        Ok(backups.are_enabled().await)
    }

    /// `Connect backup`: ensures the backup key is local (asking for the recovery key when the
    /// device does not have it) and the backup engine is running.
    pub(crate) async fn connect_backup(self: &Arc<Self>) -> Result<(), MatrixError> {
        let Some(client) = self.client() else {
            return Ok(());
        };
        self.ensure_backup_running(&client).await.map(|_| ())
    }

    /// `Restore from backup`: downloads every room's keys from the backup, counting what arrives.
    /// matrix-sdk offers no bulk restore with totals (DEV-MXS-05), so the total is the server's
    /// count and the progress runs over rooms.
    pub(crate) async fn restore_backup(
        self: &Arc<Self>,
        progress: &(dyn Fn(Option<u32>) + Send + Sync),
    ) -> Result<(u32, u32), MatrixError> {
        use matrix_sdk::ruma::api::client::backup::get_latest_backup_info;
        let Some(client) = self.client() else {
            return Ok((0, 0));
        };
        let backups = client.encryption().backups();
        if !self.ensure_backup_running(&client).await? {
            return Ok((0, 0));
        }
        let total = client
            .send(get_latest_backup_info::v3::Request::new())
            .await
            .ok()
            .map_or(0, |r| u32::try_from(r.count).unwrap_or(u32::MAX));
        let mut received = client.encryption().room_keys_received_stream().await;
        let rooms = client.rooms();
        let n = u32::try_from(rooms.len()).unwrap_or(u32::MAX);
        let mut imported = 0u32;
        for (i, room) in rooms.iter().enumerate() {
            backups
                .download_room_keys_for_room(room.room_id())
                .await
                .map_err(MatrixError::from)?;
            if let Some(stream) = received.as_mut() {
                while let Ok(Some(Ok(batch))) = crate::rt::timeout(Duration::from_millis(50), stream.next()).await {
                    imported = imported.saturating_add(u32::try_from(batch.len()).unwrap_or(u32::MAX));
                }
            }
            progress(progress_percent(u32::try_from(i + 1).unwrap_or(u32::MAX), n));
        }
        Ok((imported.min(total.max(imported)), total))
    }

    // ----------------------------------------------------------------------------- devices

    /// MATRIX-30.
    pub(crate) async fn devices(&self) -> Option<Devices> {
        let client = self.client()?;
        let enc = client.encryption();
        let me = client.user_id()?.to_owned();
        let my_device = client.device_id().map(ToString::to_string).unwrap_or_default();
        let ed25519 = enc.ed25519_key().await.unwrap_or_default();
        let own_verified = match enc.get_own_device().await {
            Ok(Some(d)) => d.is_cross_signed_by_owner(),
            _ => false,
        };
        let own = DeviceInfo {
            device_id: my_device.clone(),
            display_name: None,
            ed25519,
            verified: own_verified,
            is_current: true,
        };
        let mut others = Vec::new();
        if let Ok(devs) = enc.get_user_devices(&me).await {
            for d in devs.devices() {
                if d.device_id().as_str() == my_device {
                    continue;
                }
                others.push(DeviceInfo {
                    device_id: d.device_id().to_string(),
                    display_name: d.display_name().map(str::to_owned),
                    ed25519: d.ed25519_key().map(|k| k.to_base64()).unwrap_or_default(),
                    verified: d.is_cross_signed_by_owner(),
                    is_current: false,
                });
            }
        }
        others.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        Some(Devices { own, others })
    }

    // ------------------------------------------------------------------------ key files

    /// MATRIX-28 in a browser: matrix-sdk 0.20 exports room keys only to a file path, which a
    /// browser does not have, so the key file is not offered there yet.
    #[cfg(target_family = "wasm")]
    pub(crate) async fn export_keys(&self, _passphrase: &str) -> Result<Vec<u8>, MatrixError> {
        Err(MatrixError::Other(
            "Exporting keys isn't available in the browser yet.".to_owned(),
        ))
    }

    /// MATRIX-29 in a browser: see [`Engine::export_keys`].
    #[cfg(target_family = "wasm")]
    pub(crate) async fn import_keys(&self, _file: &[u8], _passphrase: &str) -> Result<ImportOutcome, MatrixError> {
        Err(MatrixError::Other(
            "Importing keys isn't available in the browser yet.".to_owned(),
        ))
    }

    /// MATRIX-28: all room keys in the Element file format, wrapped at 64 columns.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn export_keys(&self, passphrase: &str) -> Result<Vec<u8>, MatrixError> {
        let Some(client) = self.client() else {
            return Err(MatrixError::EncryptionNotAvailable);
        };
        if let Err(msg) = keyfile::validate_export_passphrase(passphrase, passphrase) {
            return Err(MatrixError::Other(msg.to_owned()));
        }
        let dir = self.local.scratch_dir();
        crate::session::storage::create_private_dir(&dir).map_err(|e| MatrixError::Other(e.to_string()))?;
        let path = dir.join(format!("export-{}.txt", scratch_name()));
        let result = client
            .encryption()
            .export_room_keys(path.clone(), passphrase, |_| true)
            .await;
        let read = std::fs::read_to_string(&path);
        let _ = std::fs::remove_file(&path);
        result.map_err(MatrixError::from)?;
        let text = read.map_err(|e| MatrixError::Other(e.to_string()))?;
        let canonical = keyfile::canonical_export(&text).map_err(MatrixError::KeyFile)?;
        Ok(canonical.into_bytes())
    }

    /// MATRIX-29. Everything that needs no key is checked first and in the TypeScript's order
    /// (size, header and footer, structure, rounds); then the SDK checks the HMAC and imports.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn import_keys(&self, file: &[u8], passphrase: &str) -> Result<ImportOutcome, MatrixError> {
        let Some(client) = self.client() else {
            return Err(MatrixError::EncryptionNotAvailable);
        };
        if file.len() as u64 > keyfile::MAX_FILE_BYTES {
            return Err(MatrixError::Other(texts::KEY_FILE_TOO_LARGE.to_owned()));
        }
        let text = String::from_utf8_lossy(file);
        let inspected = keyfile::inspect(&text).map_err(MatrixError::KeyFile)?;
        let dir = self.local.scratch_dir();
        crate::session::storage::create_private_dir(&dir).map_err(|e| MatrixError::Other(e.to_string()))?;
        let path = dir.join(format!("import-{}.txt", scratch_name()));
        std::fs::write(&path, inspected.canonical.as_bytes()).map_err(|e| MatrixError::Other(e.to_string()))?;
        let r = client.encryption().import_room_keys(path.clone(), passphrase).await;
        let _ = std::fs::remove_file(&path);
        match r {
            Ok(res) => {
                if res.total_count == 0 {
                    return Ok(ImportOutcome::NoKeys);
                }
                Ok(ImportOutcome::Imported(KeyImportResult {
                    imported: u32::try_from(res.imported_count).unwrap_or(u32::MAX),
                    total: u32::try_from(res.total_count).unwrap_or(u32::MAX),
                    // The SDK reports what it imported and what the file held, not which keys it
                    // could not read (DEV-MXS-05).
                    failures: 0,
                    counted: true,
                }))
            }
            Err(matrix_sdk::encryption::RoomKeyImportError::Export(e)) => {
                use matrix_sdk::encryption::KeyExportError as K;
                tracing::debug!("matrix: key import refused: {e}");
                let kind = match e {
                    K::InvalidMac => KeyFileErrorKind::BadPassphrase,
                    K::InvalidHeaders => KeyFileErrorKind::NotAKeyFile,
                    _ => KeyFileErrorKind::Corrupt,
                };
                Err(MatrixError::KeyFile(KeyFileError { kind }))
            }
            Err(e) => Err(MatrixError::Api(ApiError::local(&e.to_string()))),
        }
    }
}

/// What an import ended in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The file held no keys (the result line says so; nothing was imported).
    NoKeys,
    /// Keys were imported.
    Imported(KeyImportResult),
}

#[cfg(not(target_family = "wasm"))]
fn scratch_name() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Keeps the crypto state fresh: once at start, then whenever the recovery state, the backup
/// state or the device list changes.
pub(crate) async fn crypto_task(eng: Arc<Engine>, client: Client, mut stop: watch::Receiver<bool>) {
    eng.refresh_crypto().await;
    let enc = client.encryption();
    let mut recovery = Box::pin(enc.recovery().state_stream());
    let backups = enc.backups();
    let mut backup = Box::pin(backups.state_stream());
    let mut devices = match enc.devices_stream().await {
        Ok(s) => Some(Box::pin(s)),
        Err(_) => None,
    };
    loop {
        tokio::select! {
            _ = crate::session::engine::stopped(&mut stop) => return,
            Some(_) = recovery.next() => eng.refresh_crypto().await,
            Some(Ok(state)) = backup.next() => {
                if matches!(state, BackupState::Enabled | BackupState::Unknown) {
                    eng.refresh_crypto().await;
                }
            }
            Some(_) = async { match devices.as_mut() { Some(d) => d.next().await, None => std::future::pending().await } } => {
                eng.emit(SessionSignal::Devices);
            }
            else => return,
        }
    }
}
