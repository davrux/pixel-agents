//! Where native state lives (SHELL-02, DEV-18). The directory name is a constant, never derived from
//! the display name.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::identity::{DATA_DIR_NAME, ELECTRON_DATA_DIR_NAME};
use crate::{PlatformError, Result};

/// The operating systems the layout rules know. Resolution is pure over an environment lookup so
/// all three can be tested on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    /// Linux and other XDG systems.
    Linux,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
}

impl HostOs {
    /// The OS this binary was compiled for.
    pub const fn current() -> HostOs {
        if cfg!(target_os = "macos") {
            HostOs::MacOs
        } else if cfg!(windows) {
            HostOs::Windows
        } else {
            HostOs::Linux
        }
    }
}

/// Where native state lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Config/state root.
    pub data_dir: PathBuf,
    /// Single-instance lock file.
    pub lock_file: PathBuf,
}

/// The per-user "appData" parent, the same one Electron uses: `$XDG_CONFIG_HOME` (when absolute,
/// default `~/.config`), `~/Library/Application Support`, `%APPDATA%`.
pub fn app_data_dir(os: HostOs, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let abs = |k: &str| env(k).map(PathBuf::from).filter(|p| p.is_absolute());
    match os {
        HostOs::Linux => abs("XDG_CONFIG_HOME").or_else(|| abs("HOME").map(|h| h.join(".config"))),
        HostOs::MacOs => abs("HOME").map(|h| h.join("Library").join("Application Support")),
        HostOs::Windows => abs("APPDATA"),
    }
}

impl AppPaths {
    /// Resolves the per-user paths for this OS.
    pub fn resolve() -> Result<AppPaths> {
        Self::resolve_with(HostOs::current(), &|k| std::env::var_os(k))
    }

    /// [`AppPaths::resolve`] over an explicit OS and environment.
    pub fn resolve_with(os: HostOs, env: &dyn Fn(&str) -> Option<OsString>) -> Result<AppPaths> {
        let base = app_data_dir(os, env).ok_or_else(|| {
            PlatformError::Unavailable("no per-user application data directory".into())
        })?;
        Ok(AppPaths::at(&base.join(DATA_DIR_NAME)))
    }

    /// Paths rooted at `dir` (tests, portable mode).
    pub fn at(dir: &Path) -> AppPaths {
        AppPaths {
            data_dir: dir.to_path_buf(),
            lock_file: dir.join("instance.lock"),
        }
    }

    /// The Electron client's `userData` directory (`<appData>/pixel-agents`), the source of the
    /// one-way import. Never written, never locked.
    pub fn electron_user_data(
        os: HostOs,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Option<PathBuf> {
        app_data_dir(os, env).map(|b| b.join(ELECTRON_DATA_DIR_NAME))
    }

    /// Creates the data directory (owner-only on Unix) if it does not exist.
    pub fn ensure(&self) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.data_dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&self.data_dir)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let m: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn shell_02_directory_per_os() {
        let p = AppPaths::resolve_with(HostOs::Linux, &env(&[("HOME", "/home/u")])).unwrap();
        assert_eq!(p.data_dir, Path::new("/home/u/.config/pixel-agents-native"));
        assert_eq!(
            p.lock_file,
            Path::new("/home/u/.config/pixel-agents-native/instance.lock")
        );
        let p = AppPaths::resolve_with(
            HostOs::Linux,
            &env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/x/cfg")]),
        )
        .unwrap();
        assert_eq!(p.data_dir, Path::new("/x/cfg/pixel-agents-native"));
        // A relative XDG_CONFIG_HOME is ignored, per the XDG specification.
        let p = AppPaths::resolve_with(
            HostOs::Linux,
            &env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "rel")]),
        )
        .unwrap();
        assert_eq!(p.data_dir, Path::new("/home/u/.config/pixel-agents-native"));
        let p = AppPaths::resolve_with(HostOs::MacOs, &env(&[("HOME", "/Users/u")])).unwrap();
        assert_eq!(
            p.data_dir,
            Path::new("/Users/u/Library/Application Support/pixel-agents-native")
        );
        let p = AppPaths::resolve_with(
            HostOs::Windows,
            &env(&[("APPDATA", "/ignored/abs/AppData/Roaming")]),
        );
        assert!(p.is_ok());
        assert!(AppPaths::resolve_with(HostOs::Linux, &env(&[])).is_err());
    }

    #[test]
    fn shell_02_electron_directory_is_a_different_directory() {
        let e = env(&[("HOME", "/home/u")]);
        let theirs = AppPaths::electron_user_data(HostOs::Linux, &e).unwrap();
        let ours = AppPaths::resolve_with(HostOs::Linux, &e).unwrap().data_dir;
        assert_eq!(theirs, Path::new("/home/u/.config/pixel-agents"));
        assert_ne!(theirs, ours);
        assert!(!ours.starts_with(&theirs));
    }
}
