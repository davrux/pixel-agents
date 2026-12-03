//! The single-writer lock of a store (MATRIX-18, amendment A9).
//!
//! The TypeScript asks the browser for an exclusive, non-waiting Web Lock named after the crypto
//! database prefix; two rust-crypto machines on one store corrupt it. The native equivalent is a
//! non-blocking exclusive lock on a file, `std::fs::File::try_lock` (stable since Rust 1.89; no
//! fs4). The kernel drops it when the process dies, so a crash never leaves a stale lock. The lock
//! file is kept apart from the store directory, because a wipe deletes the store while this lock
//! is the thing that proves nobody else is using it.
//!
//! Ported from `native/crates/pa-matrix-session/src/lock.rs`. In a browser there is no file to
//! lock; `StoreLock::browser` is a token that holds nothing, and matrix-sdk's own cross-process
//! lock of the IndexedDB crypto store is what keeps two tabs from corrupting it.

#[cfg(not(target_family = "wasm"))]
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
#[cfg(not(target_family = "wasm"))]
use std::path::{Path, PathBuf};

/// Why a lock was not taken.
#[derive(Debug)]
pub enum LockError {
    /// Another holder (this process or another) has it: the refusal of MATRIX-18.
    Held,
    /// The lock file could not be opened or the platform refused locking.
    Io(io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Held => f.write_str("the store is locked by another holder"),
            LockError::Io(e) => write!(f, "the store lock is unavailable: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

/// An exclusive lock held until dropped.
#[derive(Debug)]
pub struct StoreLock {
    #[cfg(not(target_family = "wasm"))]
    file: Option<File>,
    #[cfg(not(target_family = "wasm"))]
    path: PathBuf,
}

#[cfg(target_family = "wasm")]
impl StoreLock {
    /// The browser's token: nothing to hold.
    pub fn browser() -> StoreLock {
        StoreLock {}
    }

    /// Releases now. Idempotent.
    pub fn release(&mut self) {}
}

#[cfg(target_family = "wasm")]
impl Drop for StoreLock {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(not(target_family = "wasm"))]
impl StoreLock {
    /// Takes the lock at `path`, creating it and its directory. Never waits.
    pub fn acquire(path: &Path) -> Result<StoreLock, LockError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(LockError::Io)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(LockError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(StoreLock {
                file: Some(file),
                path: path.to_path_buf(),
            }),
            Err(TryLockError::WouldBlock) => Err(LockError::Held),
            Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
        }
    }

    /// The lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Releases now (teardown, MATRIX-07). Idempotent.
    pub fn release(&mut self) {
        if let Some(f) = self.file.take() {
            let _ = f.unlock();
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for StoreLock {
    fn drop(&mut self) {
        self.release();
    }
}
