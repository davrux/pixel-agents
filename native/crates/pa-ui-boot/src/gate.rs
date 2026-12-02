//! UI-20, UI-21: the version-gate chip. Raised once (the first reason wins), worded by standing,
//! and its click runs the updater as a state machine fed by [`UpdateEvent`]s (ui.md 3.4b).

use pa_shared::consts::{PROTOCOL_VERSION, Standing, state_mismatch_flag, version_flag};

/// What the chip asks the updater (pa-app executes these against pa-shell's updater).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateRequest {
    /// The quiet pre-check done once when the chip is raised.
    QuietCheck,
    /// The click-driven check.
    Check,
    /// Download the offered package.
    Download,
    /// Install and restart.
    Install,
}

/// What the updater answers.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateEvent {
    /// Result of [`UpdateRequest::QuietCheck`]: `Some(true)` a package is offered, `Some(false)`
    /// none, `None` the check was inconclusive (leaves the answer unset).
    Quiet(Option<bool>),
    /// This build cannot update here, and why.
    Unsupported(String),
    /// The check failed.
    CheckError(String),
    /// No newer package; the feed offers this version.
    CheckNone {
        /// The version the feed offers.
        offered: String,
    },
    /// A newer package exists.
    CheckAvailable,
    /// Download progress, percent 0..=100.
    Progress(f64),
    /// The download failed (`None` = unknown error).
    DownloadFailed(Option<String>),
    /// The download finished; install follows.
    Downloaded,
    /// Anything thrown during the run.
    Failed(String),
    /// This build has no updater at all.
    ApiAbsent,
}

/// The chip.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VersionChip {
    reason: Option<String>,
    standing: Option<Standing>,
    feed_has_build: Option<bool>,
    running: bool,
    run_label: String,
    failure: Option<String>,
}

impl VersionChip {
    /// Nothing raised yet.
    pub fn new() -> VersionChip {
        VersionChip::default()
    }

    /// `checkProtocol` on a `viewerIdentity`: silent when the number is absent or equal, raised
    /// once otherwise. Returns the quiet pre-check to run, if any.
    pub fn check_protocol(
        &mut self,
        server_protocol: Option<u32>,
        server_version: Option<&str>,
    ) -> Vec<UpdateRequest> {
        if self.reason.is_some() {
            return Vec::new();
        }
        match version_flag(server_protocol, PROTOCOL_VERSION, server_version) {
            Some(f) => self.flag(f.detail, f.standing),
            None => Vec::new(),
        }
    }

    /// `reportStateMismatch(what)` (UI-21): standing `unknown`.
    pub fn report_mismatch(&mut self, what: &str) -> Vec<UpdateRequest> {
        if self.reason.is_some() {
            return Vec::new();
        }
        let f = state_mismatch_flag(what);
        self.flag(f.detail, f.standing)
    }

    fn flag(&mut self, detail: String, standing: Standing) -> Vec<UpdateRequest> {
        self.reason = Some(detail);
        self.standing = Some(standing);
        if standing != Standing::Ahead && self.feed_has_build.is_none() {
            vec![UpdateRequest::QuietCheck]
        } else {
            Vec::new()
        }
    }

    /// Whether the chip is shown at all.
    pub fn visible(&self) -> bool {
        self.reason.is_some()
    }

    /// The reason text (`protocol: server 32, this build 31`, `undecodable state: ...`).
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// The standing, once raised.
    pub fn standing(&self) -> Option<Standing> {
        self.standing
    }

    /// Whether the feed was found to offer a build (`None` = not asked).
    pub fn feed_has_build(&self) -> Option<bool> {
        self.feed_has_build
    }

    /// Whether an update run is in flight (the chip is disabled).
    pub fn running(&self) -> bool {
        self.running
    }

    /// Whether the chip accepts a click.
    pub fn enabled(&self) -> bool {
        !self.running
    }

    fn idle_label(&self) -> &'static str {
        if self.standing == Some(Standing::Ahead) {
            "Server old"
        } else if self.feed_has_build == Some(false) {
            "Mismatch"
        } else {
            "Update"
        }
    }

    /// The label beside the glyph.
    pub fn label(&self) -> String {
        if self.running {
            self.run_label.clone()
        } else {
            self.idle_label().to_owned()
        }
    }

    /// The tooltip.
    pub fn tooltip(&self) -> String {
        let detail = self.reason.as_deref().unwrap_or_default();
        if let Some(f) = &self.failure {
            return format!("{f} — click to try again.");
        }
        if self.standing == Some(Standing::Ahead) {
            format!(
                "The server is running an older protocol than this app ({detail}). Characters and furniture may be drawn wrongly. This app is already the newer build — the server is what needs updating, so there is nothing to install here."
            )
        } else if self.feed_has_build == Some(false) {
            format!(
                "This app and the server speak different protocol versions ({detail}). Characters and furniture may be drawn wrongly. No newer app package is published yet, so there is nothing to install — click to check again."
            )
        } else {
            format!(
                "This app and the server speak different protocol versions ({detail}). Characters and furniture may be drawn wrongly — click to update and restart."
            )
        }
    }

    /// A click. Ignored while a run is in flight and for `ahead` (nothing to install).
    pub fn click(&mut self) -> Vec<UpdateRequest> {
        if self.reason.is_none() || self.running || self.standing == Some(Standing::Ahead) {
            return Vec::new();
        }
        self.running = true;
        self.failure = None;
        "Checking…".clone_into(&mut self.run_label);
        vec![UpdateRequest::Check]
    }

    fn fail(&mut self, message: &str) {
        self.running = false;
        self.failure = Some(message.to_owned());
    }

    /// An answer from the updater.
    pub fn on_update(&mut self, ev: UpdateEvent) -> Vec<UpdateRequest> {
        match ev {
            UpdateEvent::Quiet(v) => {
                if let Some(b) = v {
                    self.feed_has_build = Some(b);
                }
            }
            // Late answers to a run that is not in flight are ignored (the progress listener
            // is live only for a click).
            _ if !self.running => {}
            UpdateEvent::Unsupported(r) => self.fail(&format!("Not possible here: {r}")),
            UpdateEvent::CheckError(e) => self.fail(&format!("Update check failed: {e}")),
            UpdateEvent::CheckNone { offered } => {
                self.feed_has_build = Some(false);
                self.fail(&format!(
                    "No newer package published yet (the feed offers {offered})"
                ));
            }
            UpdateEvent::CheckAvailable => {
                self.feed_has_build = Some(true);
                "Downloading…".clone_into(&mut self.run_label);
                return vec![UpdateRequest::Download];
            }
            UpdateEvent::Progress(p) => {
                self.run_label = format!("{} %", pa_shared::js::math_round(p) as i64);
            }
            UpdateEvent::DownloadFailed(e) => self.fail(&format!(
                "Download failed: {}",
                e.as_deref().unwrap_or("unknown error")
            )),
            UpdateEvent::Downloaded => {
                "Restarting…".clone_into(&mut self.run_label);
                return vec![UpdateRequest::Install];
            }
            UpdateEvent::Failed(m) => self.fail(&m),
            UpdateEvent::ApiAbsent => self.fail("This app version cannot update itself yet"),
        }
        Vec::new()
    }
}
