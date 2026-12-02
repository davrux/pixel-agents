//! The updater (SHELL-26 .. SHELL-32, SHELL-57; D31, CLAUDE.md invariant 10).
//!
//! Three layers, so that each can be tested without the one below it:
//!
//! 1. **[`Updater`]**: the contract of shell.md 3.10 (`check`, `download`, `install`, the
//!    `unsupported` reasons, the shapes of every answer) over a [`Feed`]. The production [`Feed`] is
//!    `self_update` 1.3.3's GitHub backend; tests run the very same code against a mock feed that
//!    speaks the GitHub release API over a socket.
//! 2. **[`TrayFlow`]**: the interactive tray flow (SHELL-31, shell.md 4.10) as a pure state machine
//!    that asks for native message boxes and says what to do next.
//! 3. **[`gate_event`] and [`settings_event`]**: how an answer is worded for the other two consumers
//!    (the version-gate chip and the Settings panel, SHELL-57), which are state machines of their own
//!    in `pa-ui-boot` and `pa-ui-menus`.
//!
//! What it never does: read the Electron feed. The feed is the native one, found by a TAG PREFIX
//! ([`TAG_PREFIX`]); the Electron client's single `latest` release has no such tag and
//! `self_update` skips it. And it never calls GitHub's `/releases/latest`, which returns whichever
//! release GitHub designates as the newest, Electron's included. Nothing checks by itself
//! (SHELL-32): the only automatic call is the version gate's one `check()` on a protocol mismatch,
//! and it is the chip's request, made through the same door as a click.
//!
//! The installation is AppImage-only on Linux (the `unsupported` reason otherwise, in shell.md's
//! order), never on macOS (an unsigned bundle is refused by the OS), and is a rename of the
//! downloaded file over `$APPIMAGE`: atomic on one filesystem, and the running process keeps its old
//! inode, so the relaunch is a plain spawn of the new file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pa_platform::paths::HostOs;
use sha2::{Digest, Sha256};

/// The tag prefix of the native releases (`native-0.2.0`). The Electron feed's `latest` tag does
/// not carry it, which is what keeps the two feeds apart (SHELL-26).
pub const TAG_PREFIX: &str = "native-";
/// The repository both clients publish to.
pub const REPO_OWNER: &str = "davrux";
/// The repository name.
pub const REPO_NAME: &str = "pixel-agents";
/// The asset the native client installs: `pixel-agents-native-<version>-x86_64.AppImage`.
pub const ASSET_PREFIX: &str = "pixel-agents-native-";
/// The German string of the null-updater answer (`updater.ts:106`), shown verbatim by the English UI.
pub const INACTIVE_MESSAGE: &str = "Updater ist in dieser Umgebung inaktiv";
/// The error of `download()` without a successful `check()` (`Please check update first`).
pub const CHECK_FIRST: &str = "Please check update first";
/// An update is a file the size of an AppImage; a feed that streams more than this is lying.
pub const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

/// `UpdateCheckStatus` (shell.md 3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStatus {
    /// A newer release exists.
    Available {
        /// Its version.
        version: String,
    },
    /// Nothing newer; the feed's newest version.
    None {
        /// Its version.
        version: String,
    },
    /// This build cannot update itself.
    Unsupported {
        /// Why.
        reason: String,
    },
    /// The check failed.
    Error {
        /// The message.
        error: String,
    },
}

/// The result of `download()`: never an error, always a value (U2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadResult {
    /// Whether the file is in place.
    pub ok: bool,
    /// The message when not.
    pub error: Option<String>,
}

/// `UpdateEvent` (SHELL-30): the push to every subscribed consumer.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateEvent {
    /// Download progress. `percent` is a float 0-100 (consumers round it).
    Progress {
        /// 0-100.
        percent: f64,
        /// Bytes so far.
        transferred_bytes: u64,
        /// Bytes in all, 0 when unknown.
        total_bytes: u64,
    },
    /// The download finished.
    Downloaded {
        /// The version now on disk.
        version: String,
    },
    /// Informational; the three consumers read the results instead (U4).
    Error {
        /// The message.
        message: String,
    },
}

/// What the host knows about how it is running (shell.md 3.10's decision inputs).
#[derive(Debug, Clone)]
pub struct Environment {
    /// Started from a build tree rather than installed (`app.isPackaged` is false).
    pub development: bool,
    /// The OS.
    pub os: HostOs,
    /// `$APPIMAGE`: the file that is running, on Linux.
    pub appimage: Option<PathBuf>,
}

impl Environment {
    /// The real one.
    pub fn current() -> Environment {
        let exe = std::env::current_exe().ok();
        let development = exe.as_deref().is_some_and(|p| {
            p.components().any(|c| c.as_os_str() == "target")
                && std::env::var_os("APPIMAGE").is_none()
        });
        Environment {
            development,
            os: HostOs::current(),
            appimage: std::env::var_os("APPIMAGE").map(PathBuf::from),
        }
    }
}

/// `support()` (shell.md 3.10): the reasons, checked in this order; `None` is "supported".
pub fn unsupported_reason(env: &Environment) -> Option<String> {
    if env.development {
        return Some("development start (not packaged)".to_owned());
    }
    match env.os {
        HostOs::MacOs => Some("macOS refuses updates without a real signature".to_owned()),
        HostOs::Linux if env.appimage.is_none() => Some("not running as an AppImage".to_owned()),
        // The only install path is a rename over `$APPIMAGE`; a packaged Windows build has no
        // such file, so claiming support would answer "available" and then fail every download.
        HostOs::Windows => Some("self-update is not available on Windows yet".to_owned()),
        _ => None,
    }
}

/// A release as the updater needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedRelease {
    /// Bare semver, no tag prefix, no `v`.
    pub version: String,
    /// The asset to install, if the release has one for this platform.
    pub asset: Option<FeedAsset>,
}

/// One downloadable file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedAsset {
    /// File name.
    pub name: String,
    /// Where to get it.
    pub url: String,
    /// `sha256:<hex>` when the feed states one.
    pub digest: Option<String>,
}

/// The seam over `self_update`: what the updater asks the outside world.
pub trait Feed: Send + Sync {
    /// The newest native release, or why there is none.
    fn newest(&self) -> Result<FeedRelease, String>;
    /// Streams `asset` into `dest`, reporting `(bytes so far, total)`.
    fn download(
        &self,
        asset: &FeedAsset,
        dest: &Path,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> Result<(), String>;
}

/// The production feed: `self_update`'s GitHub backend, native tags only.
#[derive(Debug, Clone)]
pub struct GithubFeed {
    /// `https://api.github.com` unless a mock or an enterprise host.
    pub api_base: Option<String>,
    /// Repository owner.
    pub owner: String,
    /// Repository name.
    pub repo: String,
    /// The suffix of the asset to take (`x86_64.AppImage`).
    pub asset_suffix: String,
}

impl GithubFeed {
    /// The native feed of this repository.
    pub fn native() -> GithubFeed {
        GithubFeed {
            api_base: None,
            owner: REPO_OWNER.to_owned(),
            repo: REPO_NAME.to_owned(),
            asset_suffix: format!("{}.AppImage", std::env::consts::ARCH),
        }
    }
}

impl Feed for GithubFeed {
    fn newest(&self) -> Result<FeedRelease, String> {
        let mut b = self_update::backends::github::Update::configure();
        b.repo_owner(&self.owner)
            .repo_name(&self.repo)
            .tag_prefix(TAG_PREFIX)
            .bin_name("pixel-agents-native")
            // Version 0.0.0 makes the listing "everything newer than nothing": every native
            // release, newest first. The comparison with the real version is ours (below), so
            // that "up to date" can still say what the feed offers.
            .current_version("0.0.0")
            .no_confirm(true)
            .show_output(false)
            .show_download_progress(false)
            .target(self.asset_suffix.clone())
            .bin_install_path(std::env::temp_dir().join("pixel-agents-native-update-unused"));
        if let Some(base) = &self.api_base {
            b.api_base_url(base);
        }
        let update = b.build().map_err(|e| e.to_string())?;
        // The LISTING, never `/releases/latest`: that endpoint names whichever release GitHub
        // calls the newest, and the Electron client's release is one candidate.
        let releases = update.get_newer_releases().map_err(|e| e.to_string())?;
        let newest = releases
            .all()
            .iter()
            .max_by(|a, b| version_cmp(a.version(), b.version()))
            .ok_or_else(|| "no native release has been published".to_owned())?;
        let asset = newest
            .assets()
            .iter()
            .find(|a| a.name().starts_with(ASSET_PREFIX) && a.name().ends_with(&self.asset_suffix))
            .map(|a| FeedAsset {
                name: a.name().to_owned(),
                url: a.download_url().to_owned(),
                digest: a.digest().map(str::to_owned),
            });
        Ok(FeedRelease {
            version: newest.version().to_owned(),
            asset,
        })
    }

    fn download(
        &self,
        asset: &FeedAsset,
        dest: &Path,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> Result<(), String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        // The progress callback must be 'static; relay through a shared slot polled by nobody:
        // the callback itself forwards, so it needs the caller's closure for the call's duration.
        let last = Arc::new(AtomicU64::new(0));
        let f = std::fs::File::create(dest).map_err(|e| e.to_string())?;
        let mut d = self_update::Download::from_url(&asset.url);
        d.max_download_size(MAX_DOWNLOAD_BYTES);
        d.timeout(std::time::Duration::from_secs(600));
        d.request_header(
            self_update::http_client::header::ACCEPT,
            "application/octet-stream",
        );
        // SAFETY-free lifetime trick: the callback only needs to live as long as `download_to`,
        // which is synchronous, but the API wants 'static. Share the counter and report from the
        // callback through a channel-free atomic, then drain it in the same thread below.
        let (tx, rx) = std::sync::mpsc::channel::<(u64, Option<u64>)>();
        let tx = Mutex::new(tx);
        d.progress_callback(move |done, total| {
            last.store(done, Ordering::Relaxed);
            if let Ok(tx) = tx.lock() {
                let _ = tx.send((done, total));
            }
        });
        let result = std::thread::scope(|s| {
            let h = s.spawn(|| d.download_to(&f).map_err(|e| e.to_string()));
            // Forward progress on THIS thread until the download thread ends.
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok((a, b)) => progress(a, b),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if h.is_finished() {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            h.join()
                .unwrap_or_else(|_| Err("download thread panicked".to_owned()))
        });
        while let Ok((a, b)) = rx.try_recv() {
            progress(a, b);
        }
        result
    }
}

/// Semver-ish ordering of two bare versions (`1.10.0` > `1.9.0`), with prerelease handled as
/// `self_update` does. Falls back to string order for something that is not semver.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        self_update::version::bump_is_greater(b, a),
        self_update::version::bump_is_greater(a, b),
    ) {
        (Ok(true), _) => std::cmp::Ordering::Greater,
        (_, Ok(true)) => std::cmp::Ordering::Less,
        (Ok(false), Ok(false)) => std::cmp::Ordering::Equal,
        _ => a.cmp(b),
    }
}

/// What is on disk after a successful `download()`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Downloaded {
    version: String,
    file: PathBuf,
}

#[derive(Default)]
struct State {
    /// The release the last successful `check()` found (U3: `download()` needs one).
    found: Option<FeedRelease>,
    downloaded: Option<Downloaded>,
}

/// The updater of shell.md 3.10.
pub struct Updater {
    env: Environment,
    feed: Option<Arc<dyn Feed>>,
    current_version: String,
    state: Mutex<State>,
    sink: Arc<dyn Fn(UpdateEvent) + Send + Sync>,
}

impl Updater {
    /// An updater. `feed: None` is the "null updater" of an environment with no updater at all.
    pub fn new(
        env: Environment,
        feed: Option<Arc<dyn Feed>>,
        current_version: &str,
        sink: Arc<dyn Fn(UpdateEvent) + Send + Sync>,
    ) -> Updater {
        Updater {
            env,
            feed,
            current_version: current_version.to_owned(),
            state: Mutex::new(State::default()),
            sink,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The version this build is.
    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    /// SHELL-26: whether this build may update itself, and the reason when not.
    pub fn support(&self) -> Option<String> {
        unsupported_reason(&self.env)
    }

    /// SHELL-27, `updates.check()`. Never fails: every failure is a value (U2). Contacts the feed
    /// and downloads nothing.
    pub fn check(&self) -> CheckStatus {
        if let Some(reason) = self.support() {
            return CheckStatus::Unsupported { reason };
        }
        let Some(feed) = &self.feed else {
            return CheckStatus::Error {
                error: INACTIVE_MESSAGE.to_owned(),
            };
        };
        match feed.newest() {
            Err(error) => {
                (self.sink)(UpdateEvent::Error {
                    message: error.clone(),
                });
                CheckStatus::Error { error }
            }
            Ok(rel) => {
                let newer = version_cmp(&rel.version, &self.current_version).is_gt();
                if newer && rel.asset.is_some() {
                    let version = rel.version.clone();
                    self.state().found = Some(rel);
                    CheckStatus::Available { version }
                } else {
                    // Nothing newer, or a newer release with nothing for this platform: either way
                    // there is nothing to install, and the answer names the feed's version.
                    self.state().found = None;
                    CheckStatus::None {
                        version: rel.version,
                    }
                }
            }
        }
    }

    /// SHELL-28, `updates.download()`: requires a prior successful `check()` (U3). Progress goes
    /// to the sink, then `Downloaded`. The file lands beside `$APPIMAGE` so the install is a rename
    /// on one filesystem.
    pub fn download(&self) -> DownloadResult {
        let fail = |e: String| {
            (self.sink)(UpdateEvent::Error { message: e.clone() });
            DownloadResult {
                ok: false,
                error: Some(e),
            }
        };
        let Some(feed) = &self.feed else {
            return fail(INACTIVE_MESSAGE.to_owned());
        };
        let Some(found) = self.state().found.clone() else {
            return fail(CHECK_FIRST.to_owned());
        };
        let Some(asset) = found.asset.clone() else {
            return fail("the release has no file for this platform".to_owned());
        };
        let Some(target) = self.env.appimage.clone() else {
            return fail("not running as an AppImage".to_owned());
        };
        let dest = staging_path(&target);
        let sink = self.sink.clone();
        let progress = move |done: u64, total: Option<u64>| {
            let t = total.unwrap_or(0);
            let percent = if t > 0 {
                (done as f64 / t as f64 * 100.0).min(100.0)
            } else {
                0.0
            };
            sink(UpdateEvent::Progress {
                percent,
                transferred_bytes: done,
                total_bytes: t,
            });
        };
        if let Err(e) = feed.download(&asset, &dest, &progress) {
            let _ = std::fs::remove_file(&dest);
            return fail(e);
        }
        if let Err(e) = verify_digest(&dest, asset.digest.as_deref()) {
            let _ = std::fs::remove_file(&dest);
            return fail(e);
        }
        if let Err(e) = make_executable(&dest) {
            let _ = std::fs::remove_file(&dest);
            return fail(e);
        }
        let version = found.version;
        self.state().downloaded = Some(Downloaded {
            version: version.clone(),
            file: dest,
        });
        (self.sink)(UpdateEvent::Downloaded { version });
        DownloadResult {
            ok: true,
            error: None,
        }
    }

    /// SHELL-29, `updates.install()`: replaces `$APPIMAGE` with the downloaded file and returns the
    /// path to start. The caller runs the quit sequence (so close-to-tray cannot swallow it: U6),
    /// spawns the file and exits. Without a downloaded update it errors, as `quitAndInstall` does.
    pub fn install(&self) -> Result<PathBuf, String> {
        let target = self
            .env
            .appimage
            .clone()
            .ok_or_else(|| "not running as an AppImage".to_owned())?;
        let d = self
            .state()
            .downloaded
            .take()
            .ok_or_else(|| "no update has been downloaded".to_owned())?;
        std::fs::rename(&d.file, &target)
            .map_err(|e| format!("could not replace {}: {e}", target.display()))?;
        Ok(target)
    }

    /// SHELL-32: `autoInstallOnAppQuit` for an update that is ALREADY downloaded. Called on the way
    /// out; installs without relaunching. A quit with nothing downloaded does nothing, and nothing
    /// here ever starts a check or a download.
    pub fn on_quit(&self) -> Option<PathBuf> {
        if self.state().downloaded.is_some() {
            self.install().ok()
        } else {
            None
        }
    }

    /// Whether an update is on disk waiting for a quit or an install.
    pub fn has_downloaded(&self) -> bool {
        self.state().downloaded.is_some()
    }
}

/// Where the download is staged: a hidden sibling of the AppImage.
fn staging_path(target: &Path) -> PathBuf {
    let name = target.file_name().map_or_else(
        || "pixel-agents-native".into(),
        |n| n.to_string_lossy().into_owned(),
    );
    target.with_file_name(format!(".{name}.update"))
}

/// Checks a download against the feed's `sha256:<hex>` digest. A release that states none, or a
/// digest of another algorithm, is REFUSED: an executable that replaces the running one is never
/// installed unverified.
fn verify_digest(file: &Path, digest: Option<&str>) -> Result<(), String> {
    let Some(d) = digest else {
        return Err("the release does not publish a checksum for its file".to_owned());
    };
    let Some(want) = d.strip_prefix("sha256:") else {
        return Err("the release publishes a checksum this client cannot verify".to_owned());
    };
    use std::io::Read as _;
    let mut h = Sha256::new();
    let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let got = h
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if got.eq_ignore_ascii_case(want) {
        Ok(())
    } else {
        Err("the downloaded file does not match its published checksum".to_owned())
    }
}

#[cfg(unix)]
fn make_executable(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn make_executable(_p: &Path) -> Result<(), String> {
    Ok(())
}

// ---- SHELL-57: the other two consumers -----------------------------------------------------------

/// The answer to the version-gate chip's request, worded as `pa-ui-boot` takes it.
pub fn gate_event(c: &CheckStatus, quiet: bool) -> pa_ui_boot::UpdateEvent {
    use pa_ui_boot::UpdateEvent as E;
    match c {
        CheckStatus::Available { .. } => {
            if quiet {
                E::Quiet(Some(true))
            } else {
                E::CheckAvailable
            }
        }
        CheckStatus::None { version } => {
            if quiet {
                E::Quiet(Some(false))
            } else {
                E::CheckNone {
                    offered: version.clone(),
                }
            }
        }
        // An unsupported or failed QUIET check is not recorded, so a later mismatch asks again
        // (shell.md 3.13); a click shows why.
        CheckStatus::Unsupported { reason } => {
            if quiet {
                E::Quiet(None)
            } else {
                E::Unsupported(reason.clone())
            }
        }
        CheckStatus::Error { error } => {
            if quiet {
                E::Quiet(None)
            } else {
                E::CheckError(error.clone())
            }
        }
    }
}

/// The answer to the Settings panel's request, worded as `pa-ui-menus` takes it.
pub fn settings_event(c: &CheckStatus) -> pa_ui_menus::UpdateEvent {
    use pa_ui_menus::UpdateEvent as E;
    match c {
        CheckStatus::Available { version } => E::Available(version.clone()),
        CheckStatus::None { version } => E::UpToDate(version.clone()),
        CheckStatus::Unsupported { reason } => E::Unsupported(reason.clone()),
        CheckStatus::Error { error } => E::Error(error.clone()),
    }
}

// ---- SHELL-31: the tray flow ----------------------------------------------------------------------

/// The kind of a native message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    /// Information.
    Info,
    /// Warning.
    Warning,
    /// A question with buttons.
    Question,
}

/// A native message box the tray flow asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBox {
    /// Kind.
    pub kind: BoxKind,
    /// Title line.
    pub message: String,
    /// Detail text.
    pub detail: String,
    /// Buttons, in order.
    pub buttons: Vec<String>,
    /// Default button index.
    pub default_id: usize,
    /// Cancel button index.
    pub cancel_id: usize,
}

/// What the tray flow wants next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    /// Run `check()` and feed the result to [`TrayFlow::on_check`].
    Check,
    /// Show a box. Questions are answered through [`TrayFlow::on_answer`], the rest are final.
    Show(MessageBox),
    /// Run `download()` and feed the result to [`TrayFlow::on_download`].
    Download,
    /// Run the install: quit sequence, replace, relaunch.
    Install,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayStage {
    Idle,
    Checking,
    Asking,
    Downloading,
    Installing,
}

/// The interactive update of the tray menu (SHELL-31), with its re-entry guard.
#[derive(Debug, Clone)]
pub struct TrayFlow {
    app_version: String,
    stage: TrayStage,
}

impl TrayFlow {
    /// A flow for an app of `app_version`.
    pub fn new(app_version: &str) -> TrayFlow {
        TrayFlow {
            app_version: app_version.to_owned(),
            stage: TrayStage::Idle,
        }
    }

    /// Whether a run is in flight.
    pub fn in_flight(&self) -> bool {
        self.stage != TrayStage::Idle
    }

    /// The menu item was clicked. A click while a run is in flight does nothing.
    pub fn start(&mut self) -> Vec<TrayAction> {
        if self.in_flight() {
            return Vec::new();
        }
        self.stage = TrayStage::Checking;
        vec![TrayAction::Check]
    }

    fn done(&mut self, b: MessageBox) -> Vec<TrayAction> {
        self.stage = TrayStage::Idle;
        vec![TrayAction::Show(b)]
    }

    /// `check()` answered.
    pub fn on_check(&mut self, c: CheckStatus) -> Vec<TrayAction> {
        if self.stage != TrayStage::Checking {
            return Vec::new();
        }
        let simple = |kind, message: &str, detail: String| MessageBox {
            kind,
            message: message.to_owned(),
            detail,
            buttons: vec!["OK".to_owned()],
            default_id: 0,
            cancel_id: 0,
        };
        match c {
            CheckStatus::Unsupported { reason } => self.done(simple(
                BoxKind::Info,
                "Self-update is not available here.",
                reason,
            )),
            CheckStatus::Error { error } => {
                self.done(simple(BoxKind::Warning, "Update check failed.", error))
            }
            CheckStatus::None { version } => self.done(simple(
                BoxKind::Info,
                "You are up to date.",
                format!(
                    "Installed: {} \u{2014} published: {version}",
                    self.app_version
                ),
            )),
            CheckStatus::Available { version } => {
                self.stage = TrayStage::Asking;
                vec![TrayAction::Show(MessageBox {
                    kind: BoxKind::Question,
                    message: format!("Update to {version}?"),
                    detail: format!(
                        "Installed: {}. The app downloads the update and restarts.",
                        self.app_version
                    ),
                    buttons: vec!["Update and restart".to_owned(), "Later".to_owned()],
                    default_id: 0,
                    cancel_id: 1,
                })]
            }
        }
    }

    /// The question was answered with button `index` (`response != 0` stops).
    pub fn on_answer(&mut self, index: usize) -> Vec<TrayAction> {
        if self.stage != TrayStage::Asking {
            return Vec::new();
        }
        if index != 0 {
            self.stage = TrayStage::Idle;
            return Vec::new();
        }
        self.stage = TrayStage::Downloading;
        vec![TrayAction::Download]
    }

    /// `download()` answered.
    pub fn on_download(&mut self, d: DownloadResult) -> Vec<TrayAction> {
        if self.stage != TrayStage::Downloading {
            return Vec::new();
        }
        if d.ok {
            self.stage = TrayStage::Installing;
            return vec![TrayAction::Install];
        }
        self.done(MessageBox {
            kind: BoxKind::Warning,
            message: "Update download failed.".to_owned(),
            detail: d.error.unwrap_or_default(),
            buttons: vec!["OK".to_owned()],
            default_id: 0,
            cancel_id: 0,
        })
    }

    /// Anything that went wrong outside the answers above (`finally`: never rethrows, the guard is
    /// cleared). The caller logs `[updater] interactive check failed:`.
    pub fn on_failure(&mut self) {
        self.stage = TrayStage::Idle;
    }

    /// The install ended (the process is about to quit, or it failed): the guard clears.
    pub fn on_installed(&mut self) {
        self.stage = TrayStage::Idle;
    }
}

/// What a worker reports back to the main thread (`AppEvent::Update`).
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateOutcome {
    /// `check()` finished for this consumer.
    Check(Consumer, CheckStatus),
    /// `download()` finished for this consumer.
    Download(Consumer, DownloadResult),
    /// The push of SHELL-30.
    Event(UpdateEvent),
    /// `install()` finished: the path to start, or the failure.
    Install(Consumer, Result<PathBuf, String>),
}

/// Which of the three consumers asked (SHELL-57).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consumer {
    /// The version-gate chip's automatic check.
    GateQuiet,
    /// The version-gate chip, after a click.
    Gate,
    /// The Settings panel.
    Settings,
    /// The tray item.
    Tray,
}

#[cfg(test)]
mod tests;
