//! The encryption page's state transitions (MATRIX-24/26/27/28/29/30): what the page shows while a
//! call runs and what each answer changes. Pure and synchronous, so the rules are tested without a
//! session; `matrix_host` runs the calls and feeds the answers in here.

use pa_matrix_session::format::describe_import_result;
use pa_matrix_session::views::{BackupBusy, EncryptionDrafts, EncryptionView, KeyFileChoice};
use pa_matrix_session::{
    BackupStatus, Devices, ImportOutcome, Intent, SetUpOutcome, UnlockOutcome, texts,
};

/// What a worker reports back to the page.
pub enum EncAnswer {
    /// `Unlock` finished.
    Unlocked(Result<UnlockOutcome, String>),
    /// `Set up recovery` finished.
    SetUp(Result<SetUpOutcome, String>),
    /// The recovery status check finished.
    RecoveryChecked,
    /// The backup chip was read.
    Backup(BackupStatus),
    /// `Connect backup` finished (and the chip was read again).
    BackupConnected(Result<(), String>, BackupStatus),
    /// Restore progress, a whole percent.
    Progress(Option<u32>),
    /// `Restore from backup` finished: `(imported, total)`.
    Restored(Result<(u32, u32), String>),
    /// The export is encrypted; the file is still to be saved.
    ExportReady(Result<Vec<u8>, String>),
    /// The export file was written, or was not (`None` is a cancelled dialog).
    ExportSaved(Option<Result<(), String>>),
    /// `Import keys` finished.
    Imported(Result<ImportOutcome, String>),
    /// The device list was read.
    Devices(Option<Devices>),
}

/// Whether an intent belongs to the encryption page and is executed by this module's callers.
pub(crate) fn is_encryption_intent(i: &Intent) -> bool {
    matches!(
        i,
        Intent::Unlock(_)
            | Intent::SetUpRecovery
            | Intent::KeySaved
            | Intent::ConnectBackup
            | Intent::RestoreBackup
            | Intent::ExportKeys { .. }
            | Intent::ChooseKeyFile
            | Intent::ClearKeyFile
            | Intent::ImportKeys { .. }
            | Intent::RetryRecoveryCheck
            | Intent::ChangePicture
    )
}

/// The page while the call of `i` runs. Returns whether a call has to start.
pub(crate) fn begin(view: &mut EncryptionView, i: &Intent) -> bool {
    match i {
        Intent::Unlock(_) => {
            view.unlock_busy = true;
            view.unlock_err = None;
        }
        Intent::SetUpRecovery => {
            view.setup_busy = true;
            view.setup_err = None;
        }
        Intent::RetryRecoveryCheck => view.recovery_check_busy = true,
        Intent::ConnectBackup => {
            view.backup_busy = Some(BackupBusy::Connect);
            view.backup_result = None;
        }
        Intent::RestoreBackup => {
            view.backup_busy = Some(BackupBusy::Restore);
            view.progress_pct = None;
            view.backup_result = None;
        }
        Intent::ExportKeys { .. } => {
            view.export_busy = true;
            view.export_err = None;
        }
        Intent::ImportKeys { .. } => {
            if view.key_file.is_none() {
                view.import_err = Some(texts::CHOOSE_KEY_FILE.to_owned());
                return false;
            }
            view.import_busy = true;
            view.import_err = None;
            view.import_result = None;
            view.progress_pct = None;
        }
        Intent::KeySaved => {
            view.revealed_key = None;
            return false;
        }
        Intent::ClearKeyFile => {
            view.key_file = None;
            view.import_err = None;
            view.import_result = None;
            return false;
        }
        _ => return false,
    }
    true
}

/// A key file was chosen: the page shows its name and size and forgets the last import's lines.
pub(crate) fn key_file_chosen(view: &mut EncryptionView, name: String, size: u64) {
    view.key_file = Some(KeyFileChoice { name, size });
    view.import_err = None;
    view.import_result = None;
}

/// What an answer asks the host to do besides updating the page.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Effects {
    /// A toast.
    pub toast: Option<String>,
    /// The exported file's bytes: ask where to save them.
    pub save_export: Option<Vec<u8>>,
}

/// Applies an answer to the page.
pub(crate) fn apply(
    view: &mut EncryptionView,
    drafts: &mut EncryptionDrafts,
    a: EncAnswer,
) -> Effects {
    let mut fx = Effects::default();
    match a {
        EncAnswer::Unlocked(r) => {
            view.unlock_busy = false;
            view.unlock_err = match r {
                Ok(o) => o.text().map(str::to_owned),
                Err(e) => Some(e),
            };
            if view.unlock_err.is_some() {
                drafts.focus_unlock();
            }
        }
        EncAnswer::SetUp(r) => {
            view.setup_busy = false;
            match r {
                Ok(SetUpOutcome::Created { key }) => view.revealed_key = Some(key),
                Ok(SetUpOutcome::AlreadySetUp) => {
                    fx.toast = Some(texts::ALREADY_SET_UP.to_owned());
                    drafts.focus_unlock();
                }
                Err(e) => view.setup_err = Some(e),
            }
        }
        EncAnswer::RecoveryChecked => view.recovery_check_busy = false,
        EncAnswer::Backup(b) => view.backup = Some(b),
        EncAnswer::BackupConnected(r, b) => {
            view.backup_busy = None;
            view.backup = Some(b);
            if let Err(e) = r {
                fx.toast = Some(e);
            }
        }
        EncAnswer::Progress(p) => view.progress_pct = p,
        EncAnswer::Restored(r) => {
            view.backup_busy = None;
            view.progress_pct = None;
            view.backup_result = Some(match r {
                Ok((imported, total)) => format!("Restored {imported} of {total} keys."),
                Err(e) => e,
            });
        }
        EncAnswer::ExportReady(r) => match r {
            Ok(bytes) => fx.save_export = Some(bytes),
            Err(e) => {
                view.export_busy = false;
                view.export_err = Some(e);
            }
        },
        EncAnswer::ExportSaved(r) => {
            view.export_busy = false;
            match r {
                Some(Ok(())) => fx.toast = Some(texts::EXPORTED.to_owned()),
                Some(Err(e)) => view.export_err = Some(e),
                None => {}
            }
        }
        EncAnswer::Imported(r) => {
            view.import_busy = false;
            view.progress_pct = None;
            match r {
                Ok(ImportOutcome::NoKeys) => {
                    view.import_result = Some(texts::NO_KEYS_IN_FILE.to_owned())
                }
                Ok(ImportOutcome::Imported(res)) => {
                    view.import_result = Some(format!(
                        "{}{}",
                        describe_import_result(&res),
                        texts::OLDER_READABLE
                    ));
                }
                Err(e) => view.import_err = Some(e),
            }
        }
        EncAnswer::Devices(d) => view.devices = d,
    }
    fx
}

/// `YYYY-MM-DD` in UTC for a Unix time in seconds (the export file's name).
pub(crate) fn utc_date(epoch_secs: i64) -> String {
    let z = epoch_secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_matrix_session::format::KeyImportResult;

    fn fresh() -> (EncryptionView, EncryptionDrafts) {
        (EncryptionView::default(), EncryptionDrafts::default())
    }

    #[test]
    fn every_encryption_page_intent_is_claimed() {
        for i in [
            Intent::Unlock("k".into()),
            Intent::SetUpRecovery,
            Intent::KeySaved,
            Intent::ConnectBackup,
            Intent::RestoreBackup,
            Intent::ExportKeys {
                passphrase: "p".into(),
            },
            Intent::ChooseKeyFile,
            Intent::ClearKeyFile,
            Intent::ImportKeys {
                passphrase: "p".into(),
            },
            Intent::RetryRecoveryCheck,
            Intent::ChangePicture,
        ] {
            assert!(is_encryption_intent(&i), "{i:?}");
        }
        assert!(!is_encryption_intent(&Intent::RetryNow));
    }

    #[test]
    fn unlock_shows_checking_then_the_outcome_line() {
        let (mut v, mut d) = fresh();
        assert!(begin(&mut v, &Intent::Unlock("k".into())));
        assert!(v.unlock_busy);
        apply(
            &mut v,
            &mut d,
            EncAnswer::Unlocked(Ok(UnlockOutcome::WrongKey)),
        );
        assert!(!v.unlock_busy);
        assert_eq!(v.unlock_err.as_deref(), Some(texts::WRONG_KEY));
        begin(&mut v, &Intent::Unlock("k".into()));
        assert_eq!(v.unlock_err, None);
        apply(&mut v, &mut d, EncAnswer::Unlocked(Ok(UnlockOutcome::Ok)));
        assert_eq!(v.unlock_err, None);
    }

    #[test]
    fn set_up_reveals_the_key_once_and_the_saved_button_hides_it() {
        let (mut v, mut d) = fresh();
        begin(&mut v, &Intent::SetUpRecovery);
        assert!(v.setup_busy);
        apply(
            &mut v,
            &mut d,
            EncAnswer::SetUp(Ok(SetUpOutcome::Created {
                key: "AAAA BBBB".into(),
            })),
        );
        assert!(!v.setup_busy);
        assert_eq!(v.revealed_key.as_deref(), Some("AAAA BBBB"));
        assert!(!begin(&mut v, &Intent::KeySaved));
        assert_eq!(v.revealed_key, None);
    }

    #[test]
    fn set_up_on_an_account_that_has_recovery_toasts_and_focuses_unlock() {
        let (mut v, mut d) = fresh();
        let fx = apply(
            &mut v,
            &mut d,
            EncAnswer::SetUp(Ok(SetUpOutcome::AlreadySetUp)),
        );
        assert_eq!(fx.toast.as_deref(), Some(texts::ALREADY_SET_UP));
        assert_eq!(v.revealed_key, None);
    }

    #[test]
    fn restore_counts_and_clears_progress() {
        let (mut v, mut d) = fresh();
        begin(&mut v, &Intent::RestoreBackup);
        apply(&mut v, &mut d, EncAnswer::Progress(Some(40)));
        assert_eq!(v.progress_pct, Some(40));
        apply(&mut v, &mut d, EncAnswer::Restored(Ok((7, 9))));
        assert_eq!(v.backup_busy, None);
        assert_eq!(v.progress_pct, None);
        assert_eq!(v.backup_result.as_deref(), Some("Restored 7 of 9 keys."));
    }

    #[test]
    fn connect_backup_takes_the_new_chip() {
        let (mut v, mut d) = fresh();
        begin(&mut v, &Intent::ConnectBackup);
        assert_eq!(v.backup_busy, Some(BackupBusy::Connect));
        let b = BackupStatus {
            version: Some("3".into()),
            active: true,
        };
        apply(
            &mut v,
            &mut d,
            EncAnswer::BackupConnected(Ok(()), b.clone()),
        );
        assert_eq!(v.backup, Some(b));
        assert_eq!(v.backup_busy, None);
    }

    #[test]
    fn export_asks_for_a_place_and_only_then_finishes() {
        let (mut v, mut d) = fresh();
        begin(
            &mut v,
            &Intent::ExportKeys {
                passphrase: "pass1234".into(),
            },
        );
        let fx = apply(&mut v, &mut d, EncAnswer::ExportReady(Ok(vec![1, 2])));
        assert_eq!(fx.save_export, Some(vec![1, 2]));
        assert!(v.export_busy);
        let fx = apply(&mut v, &mut d, EncAnswer::ExportSaved(Some(Ok(()))));
        assert!(!v.export_busy);
        assert_eq!(fx.toast.as_deref(), Some(texts::EXPORTED));
    }

    #[test]
    fn a_failed_export_shows_its_error_and_saves_nothing() {
        let (mut v, mut d) = fresh();
        begin(
            &mut v,
            &Intent::ExportKeys {
                passphrase: "x".into(),
            },
        );
        let fx = apply(&mut v, &mut d, EncAnswer::ExportReady(Err("boom".into())));
        assert_eq!(fx, Effects::default());
        assert!(!v.export_busy);
        assert_eq!(v.export_err.as_deref(), Some("boom"));
    }

    #[test]
    fn import_needs_a_chosen_file_and_reports_counts() {
        let (mut v, mut d) = fresh();
        assert!(!begin(
            &mut v,
            &Intent::ImportKeys {
                passphrase: "p".into()
            }
        ));
        assert_eq!(v.import_err.as_deref(), Some(texts::CHOOSE_KEY_FILE));
        key_file_chosen(&mut v, "keys.txt".into(), 2048);
        assert_eq!(v.import_err, None);
        assert!(begin(
            &mut v,
            &Intent::ImportKeys {
                passphrase: "p".into()
            }
        ));
        assert!(v.import_busy);
        let res = KeyImportResult {
            imported: 3,
            total: 3,
            failures: 0,
            counted: true,
        };
        apply(
            &mut v,
            &mut d,
            EncAnswer::Imported(Ok(ImportOutcome::Imported(res))),
        );
        assert!(!v.import_busy);
        assert_eq!(
            v.import_result.as_deref(),
            Some("Imported 3 keys. Older messages should now be readable.")
        );
        assert!(!begin(&mut v, &Intent::ClearKeyFile));
        assert!(v.key_file.is_none() && v.import_result.is_none());
    }

    #[test]
    fn devices_replace_the_loading_line() {
        let (mut v, mut d) = fresh();
        assert!(v.devices.is_none());
        let info = pa_matrix_session::DeviceInfo {
            device_id: "D".into(),
            display_name: None,
            ed25519: "abcd".into(),
            verified: true,
            is_current: true,
        };
        apply(
            &mut v,
            &mut d,
            EncAnswer::Devices(Some(Devices {
                own: info,
                others: vec![],
            })),
        );
        assert!(v.devices.is_some());
    }

    #[test]
    fn export_file_date_is_utc() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(1_795_910_400), "2026-11-29");
        assert_eq!(utc_date(951_782_400), "2000-02-29");
    }
}
