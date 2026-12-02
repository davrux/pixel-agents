//! The encryption view and its dialogs (MATRIX-23 .. MATRIX-35 as a screen; EncryptionUI.ts).
//!
//! [`encryption_dialogs`] draws the whole page from an [`EncryptionView`] (what the session and the
//! app know: crypto state, busy flags, results) and an [`EncryptionDrafts`] (what the user is
//! typing), and returns [`Intent`]s. It does the validation the TypeScript does before it calls
//! the crypto layer, in the same order, so a refused submit never leaves the view:
//! an export checks `Enter a passphrase.`, then the length, then the confirmation, and leaves both
//! fields as typed on failure; once an attempt is made both are cleared whether it works or not;
//! an import without a chosen file says `Choose a key file first.`; an unlock clears its field
//! before the check and does nothing for an empty one.
//!
//! The two modal dialogs the view leads to are built by [`sign_out_confirm`] and
//! [`recovery_password_prompt`], on pa-kit's dialog primitives.

use egui::{Id, Key, ScrollArea, Ui};
use pa_kit::dialogs::{self, Outcome};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, FieldLayout, KitIntent, Modal, RichText, TextField, UserTextOpts, btn, house_label,
    user_text_ext,
};

use super::common::{error, group_label, label, muted, readonly_field, status_chip, warn};
use crate::format::{fmt_fingerprint, format_kb};
use crate::keyfile;
use crate::texts;
use crate::types::{BackupStatus, CryptoState, DeviceInfo, Devices, Intent};

/// What the backup buttons are doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupBusy {
    /// Reading the chip.
    Status,
    /// `Connect backup` is running.
    Connect,
    /// `Restore from backup` is running.
    Restore,
}

/// The key file the user chose (the app read it; the view shows its name and size).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyFileChoice {
    /// The file name (user text).
    pub name: String,
    /// Size in bytes.
    pub size: u64,
}

/// What the encryption page shows. Everything is data the app owns; the view keeps none of it.
#[derive(Debug, Clone, PartialEq)]
pub struct EncryptionView {
    /// The crypto state (MATRIX-23).
    pub crypto: CryptoState,
    /// The keys live in memory only (MATRIX-20): a warning banner.
    pub memory_storage: bool,
    /// The pixel-agents account the device belongs to.
    pub pa_user_id: String,
    /// The label of the unlock field: the secret request said the key offers a passphrase.
    pub secret_request_has_passphrase: bool,
    /// A freshly generated recovery key, shown once (MATRIX-26).
    pub revealed_key: Option<String>,
    /// `Set up recovery` is running.
    pub setup_busy: bool,
    /// The error under `Set up recovery`.
    pub setup_err: Option<String>,
    /// An unlock is being checked.
    pub unlock_busy: bool,
    /// A local unlock error (`This account uses a recovery key, not a phrase.` ...).
    pub unlock_err: Option<String>,
    /// The `Retry` of the recovery check is running.
    pub recovery_check_busy: bool,
    /// The backup chip's data; `None` until it has been read.
    pub backup: Option<BackupStatus>,
    /// What the backup buttons are doing.
    pub backup_busy: Option<BackupBusy>,
    /// `Restoring… <pct>%` / `Importing… <pct>%`.
    pub progress_pct: Option<u32>,
    /// `Restored <imported> of <total> keys.`
    pub backup_result: Option<String>,
    /// The chosen key file.
    pub key_file: Option<KeyFileChoice>,
    /// An import is running.
    pub import_busy: bool,
    /// The import error line.
    pub import_err: Option<String>,
    /// The import result line.
    pub import_result: Option<String>,
    /// An export is running.
    pub export_busy: bool,
    /// The export error line.
    pub export_err: Option<String>,
    /// This device and the others; `None` while loading.
    pub devices: Option<Devices>,
    /// An incoming verification request arrived (MATRIX-31): the persistent line.
    pub verification_note: bool,
}

impl Default for EncryptionView {
    fn default() -> Self {
        EncryptionView {
            crypto: CryptoState::Unknown,
            memory_storage: false,
            pa_user_id: String::new(),
            secret_request_has_passphrase: true,
            revealed_key: None,
            setup_busy: false,
            setup_err: None,
            unlock_busy: false,
            unlock_err: None,
            recovery_check_busy: false,
            backup: None,
            backup_busy: None,
            progress_pct: None,
            backup_result: None,
            key_file: None,
            import_busy: false,
            import_err: None,
            import_result: None,
            export_busy: false,
            export_err: None,
            devices: None,
            verification_note: false,
        }
    }
}

/// What the user is typing, and the validation lines the view itself produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncryptionDrafts {
    /// The recovery key or phrase.
    pub unlock: String,
    /// The passphrase of the key file to import (at most 256 characters).
    pub import_pass: String,
    /// The export passphrase.
    pub export_pass: String,
    /// Its confirmation.
    pub export_confirm: String,
    /// A validation failure of the export (it never reaches the app).
    pub export_local_err: Option<String>,
    /// A validation failure of the import.
    pub import_local_err: Option<String>,
    focus_unlock: bool,
}

impl EncryptionDrafts {
    /// Focus the unlock field on the next frame (a secret request, `Verify this device`, or a
    /// recovery that turned out to exist already).
    pub fn focus_unlock(&mut self) {
        self.focus_unlock = true;
    }
}

fn unlock_id() -> Id {
    Id::unique("pa-matrix-session/encryption/unlock")
}

/// A password-type or plain editable field with a visible label; reports Enter.
fn field(
    ui: &mut Ui,
    id: Id,
    name: &str,
    max_utf16: Option<usize>,
    password: bool,
    value: &mut String,
) -> (egui::Response, bool) {
    let tf = TextField {
        placeholder: String::new(),
        max_utf16,
        password,
        label: name.to_owned(),
    };
    let (resp, _) = tf.show_with(
        ui,
        value,
        FieldLayout {
            id: Some(id),
            width: None,
        },
    );
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    (resp, enter)
}

/// The whole page (`EncryptionUI`). Returns what the user asked for.
pub fn encryption_dialogs(
    ui: &mut Ui,
    view: &EncryptionView,
    drafts: &mut EncryptionDrafts,
) -> Vec<Intent> {
    let mut out = Vec::new();
    let mut kit: Vec<KitIntent> = Vec::new();

    // The subhead: ◀ and the title.
    ui.horizontal(|ui| {
        let back = btn(ui, "◀", ButtonKind::Normal, false);
        back.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Back to chats"));
        if back.on_hover_text("Back to chats").clicked() {
            out.push(Intent::Back);
        }
        house_label(ui, "Encryption", 21.0, TEXT_BRIGHT);
    });
    ui.add_space(6.0);

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            status_banner(ui, view);
            recovery(ui, view, drafts, &mut out, &mut kit);
            backup(ui, view, &mut out);
            keyfile_group(ui, view, drafts, &mut out, &mut kit);
            export_group(ui, view, drafts, &mut out);
            device_group(ui, view, drafts, &mut out, &mut kit);
            other_devices(ui, view, &mut kit);
            if view.verification_note {
                muted(ui, texts::VERIFICATION_REQUESTED);
            }
        });
    out.extend(kit.into_iter().map(Intent::Kit));
    out
}

fn status_banner(ui: &mut Ui, view: &EncryptionView) {
    if view.crypto == CryptoState::Unavailable {
        error(ui, texts::ENCRYPTION_UNAVAILABLE_COMPOSER);
    } else if view.memory_storage {
        warn(ui, texts::MEMORY_ONLY_WARNING);
    }
}

fn recovery(
    ui: &mut Ui,
    view: &EncryptionView,
    d: &mut EncryptionDrafts,
    out: &mut Vec<Intent>,
    kit: &mut Vec<KitIntent>,
) {
    group_label(ui, "RECOVERY");
    let disabled = view.crypto == CryptoState::Unavailable;
    let revealed = view.revealed_key.as_deref().filter(|k| !k.is_empty());

    if view.crypto == CryptoState::Unknown {
        muted(ui, texts::COULDNT_CHECK_RECOVERY);
        ui.add_enabled_ui(!view.recovery_check_busy, |ui| {
            if btn(ui, "Retry", ButtonKind::Normal, true).clicked() {
                out.push(Intent::RetryRecoveryCheck);
            }
        });
    }

    if view.crypto == CryptoState::NeverSetUp && revealed.is_none() {
        muted(ui, texts::NEVER_SET_UP);
        ui.add_enabled_ui(!(disabled || view.setup_busy), |ui| {
            if btn(ui, "Set up recovery", ButtonKind::Primary, true).clicked() {
                out.push(Intent::SetUpRecovery);
            }
        });
        if let Some(e) = &view.setup_err {
            error(ui, e);
        }
    }

    if let Some(key) = revealed {
        label(ui, "Recovery key");
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 90.0);
                readonly_field(ui, "Recovery key", key, "", kit);
            });
            if btn(ui, "Copy", ButtonKind::Normal, false).clicked() {
                kit.push(KitIntent::Copy(key.to_owned()));
            }
        });
        warn(ui, texts::SAVE_KEY_WARNING);
        if btn(ui, "I've saved it", ButtonKind::Primary, false).clicked() {
            out.push(Intent::KeySaved);
        }
    }

    if view.crypto.shows_unlock_panel() {
        label(
            ui,
            if view.secret_request_has_passphrase {
                texts::LABEL_KEY_OR_PHRASE
            } else {
                texts::LABEL_KEY
            },
        );
        let busy = view.unlock_busy || view.crypto == CryptoState::Unlocking;
        let name = if view.secret_request_has_passphrase {
            texts::LABEL_KEY_OR_PHRASE
        } else {
            texts::LABEL_KEY
        };
        let mut enter = false;
        ui.add_enabled_ui(!(busy || disabled), |ui| {
            let (resp, e) = field(ui, unlock_id(), name, None, true, &mut d.unlock);
            enter = e;
            if d.focus_unlock {
                d.focus_unlock = false;
                resp.request_focus();
            }
        });
        if view.crypto == CryptoState::WrongKey {
            error(ui, texts::WRONG_KEY);
        } else if let Some(e) = &view.unlock_err {
            error(ui, e);
        }
        let mut submit = enter;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!(busy || disabled), |ui| {
                let label = if busy { "Checking…" } else { "Unlock" };
                if btn(ui, label, ButtonKind::Primary, false).clicked() {
                    submit = true;
                }
            });
            if btn(ui, "Cancel", ButtonKind::Normal, false).clicked() {
                d.unlock.clear();
                out.push(Intent::CancelUnlock);
            }
        });
        if submit && !d.unlock.is_empty() {
            // Cleared before the check, as the TypeScript does: the secret does not sit in a
            // field while the PBKDF2 runs.
            out.push(Intent::Unlock(std::mem::take(&mut d.unlock)));
            d.focus_unlock = true;
        }
    }

    if view.crypto == CryptoState::Ready && revealed.is_none() {
        muted(ui, texts::RECOVERY_READY);
    }
}

fn backup(ui: &mut Ui, view: &EncryptionView, out: &mut Vec<Intent>) {
    if view.crypto != CryptoState::Ready
        || view.revealed_key.as_deref().is_some_and(|k| !k.is_empty())
    {
        return;
    }
    group_label(ui, "KEY BACKUP");
    let status = view.backup.clone().unwrap_or_default();
    status_chip(ui, &status.chip(), status.active);
    ui.add_space(6.0);
    let busy = view.backup_busy.is_some();
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            let l = if view.backup_busy == Some(BackupBusy::Connect) {
                "Connecting…"
            } else {
                "Connect backup"
            };
            if btn(ui, l, ButtonKind::Normal, false).clicked() {
                out.push(Intent::ConnectBackup);
            }
        });
        ui.add_enabled_ui(!busy && status.active, |ui| {
            let l = match (view.backup_busy, view.progress_pct) {
                (Some(BackupBusy::Restore), Some(p)) => format!("Restoring… {p}%"),
                (Some(BackupBusy::Restore), None) => "Restoring…".to_owned(),
                _ => "Restore from backup".to_owned(),
            };
            if btn(ui, &l, ButtonKind::Normal, false).clicked() {
                out.push(Intent::RestoreBackup);
            }
        });
    });
    if let Some(r) = &view.backup_result {
        muted(ui, r);
    }
}

fn keyfile_group(
    ui: &mut Ui,
    view: &EncryptionView,
    d: &mut EncryptionDrafts,
    out: &mut Vec<Intent>,
    kit: &mut Vec<KitIntent>,
) {
    group_label(ui, "ROOM KEY FILE");
    let disabled = view.crypto == CryptoState::Unavailable || view.import_busy;
    label(ui, "Key file");
    let shown = view
        .key_file
        .as_ref()
        .map(|f| format!("{} ({})", f.name, format_kb(f.size as f64)))
        .unwrap_or_default();
    readonly_field(ui, "Key file", &shown, "(none selected)", kit);
    ui.add_enabled_ui(!disabled, |ui| {
        ui.horizontal(|ui| {
            if btn(ui, "Choose file…", ButtonKind::Normal, false).clicked() {
                out.push(Intent::ChooseKeyFile);
            }
            if btn(ui, "Clear", ButtonKind::Normal, false).clicked() {
                d.import_pass.clear();
                d.import_local_err = None;
                out.push(Intent::ClearKeyFile);
            }
        });
        label(ui, "Passphrase");
        let (_, enter) = field(
            ui,
            Id::unique("pa-matrix-session/encryption/import-pass"),
            "Import passphrase",
            Some(keyfile::MAX_IMPORT_PASSPHRASE_CHARS),
            true,
            &mut d.import_pass,
        );
        let l = if view.import_busy {
            match view.progress_pct {
                Some(p) => format!("Importing… {p}%"),
                None => "Importing…".to_owned(),
            }
        } else {
            "Import keys".to_owned()
        };
        ui.add_space(6.0);
        let clicked = btn(ui, &l, ButtonKind::Primary, true).clicked();
        if clicked || enter {
            d.import_local_err = None;
            if view.key_file.is_none() {
                d.import_local_err = Some(texts::CHOOSE_KEY_FILE.to_owned());
            } else {
                out.push(Intent::ImportKeys {
                    passphrase: std::mem::take(&mut d.import_pass),
                });
            }
        }
    });
    ui.add_space(4.0);
    pa_kit::house_paragraph(ui, texts::IMPORT_HINT, 16.0, DIM);
    if let Some(e) = d.import_local_err.as_ref().or(view.import_err.as_ref()) {
        error(ui, e);
    }
    if let Some(r) = &view.import_result {
        muted(ui, r);
    }
}

fn export_group(
    ui: &mut Ui,
    view: &EncryptionView,
    d: &mut EncryptionDrafts,
    out: &mut Vec<Intent>,
) {
    group_label(ui, "EXPORT");
    let disabled = view.crypto == CryptoState::Unavailable || view.export_busy;
    ui.add_enabled_ui(!disabled, |ui| {
        label(ui, "Passphrase");
        let (_, e1) = field(
            ui,
            Id::unique("pa-matrix-session/encryption/export-pass"),
            "Export passphrase",
            None,
            true,
            &mut d.export_pass,
        );
        label(ui, "Confirm");
        let (_, e2) = field(
            ui,
            Id::unique("pa-matrix-session/encryption/export-confirm"),
            "Confirm export passphrase",
            None,
            true,
            &mut d.export_confirm,
        );
        ui.add_space(6.0);
        let l = if view.export_busy {
            "Encrypting…"
        } else {
            "Export room keys"
        };
        let clicked = btn(ui, l, ButtonKind::Normal, true).clicked();
        if clicked || e1 || e2 {
            match keyfile::validate_export_passphrase(&d.export_pass, &d.export_confirm) {
                Err(msg) => d.export_local_err = Some(msg.to_owned()),
                Ok(()) => {
                    d.export_local_err = None;
                    let passphrase = std::mem::take(&mut d.export_pass);
                    d.export_confirm.clear();
                    out.push(Intent::ExportKeys { passphrase });
                }
            }
        }
    });
    warn(ui, texts::EXPORT_WARNING);
    if let Some(e) = d.export_local_err.as_ref().or(view.export_err.as_ref()) {
        error(ui, e);
    }
}

fn device_group(
    ui: &mut Ui,
    view: &EncryptionView,
    d: &mut EncryptionDrafts,
    out: &mut Vec<Intent>,
    kit: &mut Vec<KitIntent>,
) {
    group_label(ui, "THIS DEVICE");
    let own: Option<&DeviceInfo> = view.devices.as_ref().map(|x| &x.own);
    label(ui, "Device");
    readonly_field(
        ui,
        "Device",
        own.map_or("", |o| o.device_id.as_str()),
        "",
        kit,
    );
    label(ui, "Fingerprint");
    let fp = own.map(|o| fmt_fingerprint(&o.ed25519)).unwrap_or_default();
    readonly_field(ui, "Fingerprint", &fp, "", kit);
    let verified = own.is_some_and(|o| o.verified);
    status_chip(
        ui,
        if verified {
            "Verified ✓"
        } else {
            "Not verified"
        },
        verified,
    );
    ui.add_space(6.0);
    muted(ui, &format!("This device belongs to {}.", view.pa_user_id));
    ui.horizontal(|ui| {
        ui.add_enabled_ui(view.crypto != CryptoState::Unavailable, |ui| {
            if btn(ui, "Verify this device", ButtonKind::Primary, false).clicked() {
                // Only focuses the unlock field (MATRIX-30).
                d.focus_unlock();
            }
        });
        if btn(ui, "Sign out", ButtonKind::Danger, false).clicked() {
            out.push(Intent::AskSignOut);
        }
    });
}

fn other_devices(ui: &mut Ui, view: &EncryptionView, kit: &mut Vec<KitIntent>) {
    let n = view.devices.as_ref().map_or(0, |d| d.others.len());
    group_label(ui, &format!("OTHER DEVICES ({n})"));
    let Some(devices) = &view.devices else {
        muted(ui, "Loading devices…");
        return;
    };
    if devices.others.is_empty() {
        muted(ui, texts::ONLY_DEVICE);
    }
    for dev in &devices.others {
        pa_kit::list_row(ui, false, |ui| {
            ui.horizontal(|ui| {
                let name = dev
                    .display_name
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(&dev.device_id);
                user_text_ext(
                    ui,
                    &RichText::plain(name),
                    &UserTextOpts {
                        size: 19.0,
                        color: TEXT,
                        wrap: false,
                        selectable: true,
                        ..UserTextOpts::default()
                    },
                    kit,
                );
                user_text_ext(
                    ui,
                    &RichText::plain(&dev.device_id),
                    &UserTextOpts {
                        size: 15.0,
                        color: DIM,
                        wrap: false,
                        selectable: true,
                        ..UserTextOpts::default()
                    },
                    kit,
                );
                status_chip(
                    ui,
                    if dev.verified {
                        "Verified ✓"
                    } else {
                        "Not verified"
                    },
                    dev.verified,
                );
            });
        });
    }
}

/// MATRIX-16: `Sign out of Matrix? ...` with a danger `Sign out`. The answer arrives in `outcome`;
/// `Ok` becomes `Intent::Logout { hard: true }` (the app does that, nothing here does).
pub fn sign_out_confirm(outcome: Outcome) -> Box<dyn Modal> {
    dialogs::confirm(
        "Sign out of Matrix?",
        texts::SIGN_OUT_CONFIRM,
        "Sign out",
        true,
        outcome,
    )
}

/// MATRIX-26: the user-interactive-auth prompt of `Set up recovery`.
pub fn recovery_password_prompt(outcome: Outcome) -> Box<dyn Modal> {
    dialogs::password_prompt(texts::CONFIRM_PASSWORD, false, None, outcome)
}
