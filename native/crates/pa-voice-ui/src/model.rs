//! The voice view model: what `MumbleVoice.ts` kept besides the connection itself. It folds the
//! service's events into the activity log, the join/leave alerts and the `voiceChannel` report
//! (mumble.md 4.4, 4.6, 4.7, MUMBLE-50), and records the own toggles at the press (4.5).
//!
//! Pure and clock-free: every method takes the time ([`Now`], or `now_ms` where only the alerts
//! look at it). Events arrive in the order the service sends
//! them: `UserChanged`/`UserRemoved` BEFORE the roster that includes them, so the roster held here
//! is the one from before the change and names channels as they were at that moment.

use std::collections::{BTreeMap, BTreeSet};

use pa_mumble::{MumbleEvent, Roster, service::VoiceState};

use crate::Intent;
use crate::activity::{ActivityKind, ActivityLog, audio_toggles, channel_name};
use crate::alerts::{AlertQueue, Notification};

/// `voiceChannel` reporting (MUMBLE-50): `connected ? channelName : ''` against the previous
/// value, and after a room (re)connect the last value again, but only if non-empty.
#[derive(Debug, Clone, Default)]
pub struct ChannelReporter {
    last: String,
}

impl ChannelReporter {
    /// A state emit: the name to send if it changed.
    pub fn on_state(&mut self, connected: bool, channel_name: &str) -> Option<String> {
        let now = if connected { channel_name } else { "" };
        self.on_name(now)
    }

    /// The service's own report (`OwnChannel`).
    pub fn on_name(&mut self, name: &str) -> Option<String> {
        if name == self.last {
            None
        } else {
            self.last = name.to_owned();
            Some(self.last.clone())
        }
    }

    /// The room (re)connected: re-send the last value only if non-empty.
    pub fn on_room_connected(&self) -> Option<String> {
        (!self.last.is_empty()).then(|| self.last.clone())
    }
}

/// The moment an event is folded in, on both clocks the model reads.
///
/// They are two on purpose. The alerts' coalescing window and the deadline the app's frame
/// scheduler waits for are MONOTONIC (a wall clock that steps back would hold an alert), while an
/// activity row is a timestamp a person reads and so is WALL time. Passing one number for both put
/// process uptime into the log, and every row read 1970-01-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// Monotonic milliseconds, the clock of [`VoiceModel::poll_alerts`] and the alert deadline.
    pub mono_ms: u64,
    /// Milliseconds since the Unix epoch, the activity log's timestamps.
    pub wall_ms: u64,
}

impl Now {
    /// Both clocks at `ms` (tests, where the two need not differ).
    pub fn at(ms: u64) -> Self {
        Self {
            mono_ms: ms,
            wall_ms: ms,
        }
    }
}

/// The model.
#[derive(Debug, Default)]
pub struct VoiceModel {
    /// The latest voice state.
    pub state: Option<VoiceState>,
    /// The roster as last published.
    pub roster: Roster,
    /// The activity log.
    pub log: ActivityLog,
    /// Pending join/leave alerts.
    pub alerts: AlertQueue,
    /// The `voiceChannel` reporter.
    pub reporter: ChannelReporter,
    /// Local per-user volumes by display name (persisted by the service).
    pub user_volumes: BTreeMap<String, f32>,
    /// Local mutes by display name (not persisted).
    pub muted: BTreeSet<String>,
    my_channel: u32,
    synced: bool,
}

impl VoiceModel {
    /// A model with the stored per-user volumes.
    pub fn new(user_volumes: BTreeMap<String, f32>) -> Self {
        Self {
            user_volumes,
            ..Self::default()
        }
    }

    fn connected(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.connected)
    }

    fn alerts_on(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.join_alerts)
    }

    /// Folds one service event in; returns what the app must do (the `voiceChannel` message).
    pub fn on_event(&mut self, ev: MumbleEvent, now: Now) -> Vec<Intent> {
        let mut out = Vec::new();
        match ev {
            MumbleEvent::State(s) => {
                if s.connected && !self.synced {
                    // The sync: log and alerts restart, our channel is the landing one.
                    self.log.reset();
                    self.alerts.clear();
                    self.my_channel = s.channel;
                }
                if !s.connected {
                    self.alerts.clear();
                }
                if !s.join_alerts {
                    self.alerts.clear();
                }
                self.synced = s.connected;
                if let Some(n) = self.reporter.on_state(s.connected, &s.channel_name) {
                    out.push(Intent::ReportChannel(n));
                }
                self.state = Some(s);
            }
            MumbleEvent::OwnChannel(name) => {
                if let Some(n) = self.reporter.on_name(&name) {
                    out.push(Intent::ReportChannel(n));
                }
            }
            MumbleEvent::Roster(r) => self.roster = r,
            MumbleEvent::UserChanged { before, after } => self.user_changed(before, after, now),
            MumbleEvent::UserRemoved(u) => {
                if self.connected() && u.session != self.roster.me {
                    if u.channel == self.my_channel {
                        let on = self.alerts_on();
                        self.alerts.queue(&u.name, false, on, now.mono_ms);
                    }
                    self.log
                        .push(now.wall_ms, &u.name, ActivityKind::Left, None, None, false);
                }
            }
            MumbleEvent::Text { .. }
            | MumbleEvent::MicLevel(_)
            | MumbleEvent::PeerStats(_)
            | MumbleEvent::Fatal(_)
            | MumbleEvent::SecretsChanged(_) => {}
        }
        out
    }

    fn user_changed(&mut self, before: Option<pa_mumble::User>, after: pa_mumble::User, now: Now) {
        if !self.connected() {
            return;
        }
        let switched = before.as_ref().is_some_and(|b| b.channel != after.channel);
        let is_me = after.session == self.roster.me;
        let alerts_on = self.alerts_on();
        if is_me {
            let moved = self.my_channel != after.channel;
            self.my_channel = after.channel;
            if moved {
                self.alerts.clear();
            }
        } else if before.as_ref().map(|b| b.channel) != Some(after.channel) {
            if after.channel == self.my_channel {
                self.alerts.queue(&after.name, true, alerts_on, now.mono_ms);
            } else if before
                .as_ref()
                .is_some_and(|b| b.channel == self.my_channel)
            {
                self.alerts
                    .queue(&after.name, false, alerts_on, now.mono_ms);
            }
            if before.is_none() {
                self.log.push(
                    now.wall_ms,
                    &after.name,
                    ActivityKind::Joined,
                    None,
                    None,
                    false,
                );
            }
        }
        if switched && let Some(b) = &before {
            let from = channel_name(&self.roster, b.channel);
            let to = channel_name(&self.roster, after.channel);
            self.log.push(
                now.wall_ms,
                &after.name,
                ActivityKind::Moved,
                Some(from),
                Some(to),
                false,
            );
        }
        if let Some(b) = &before {
            audio_toggles(
                &mut self.log,
                now.wall_ms,
                b,
                &after,
                is_me,
                self.my_channel,
            );
        }
    }

    /// A flushed alert, if its window has ended. The app raises it as an OS notification.
    pub fn poll_alerts(&mut self, now_ms: u64) -> Option<Notification> {
        let (connected, on, name) = self
            .state
            .as_ref()
            .map(|s| (s.connected, s.join_alerts, s.channel_name.clone()))
            .unwrap_or_default();
        self.alerts.poll(now_ms, connected, on, &name)
    }

    /// When [`poll_alerts`](Self::poll_alerts) next has something (for the frame scheduler).
    pub fn next_alert_deadline_ms(&self) -> Option<u64> {
        self.alerts.deadline_ms()
    }

    /// Keeps the local bookkeeping the panel's own intents imply: the own toggle logged at the
    /// press (4.5) and the local volume and mute maps. Call it for every intent the app executes.
    pub fn on_intent(&mut self, intent: &Intent, now: Now) {
        let (deafened, connected) = self
            .state
            .as_ref()
            .map(|s| (s.deafened, s.connected))
            .unwrap_or_default();
        let me = self
            .roster
            .me_user()
            .map(|u| u.name.clone())
            .unwrap_or_default();
        match intent {
            Intent::Mic(on) if connected => {
                let kind = if *on {
                    if deafened {
                        ActivityKind::Undeafened
                    } else {
                        ActivityKind::Unmuted
                    }
                } else {
                    ActivityKind::Muted
                };
                // Turning the mic on while deafened logs 'undeafened' with the unmute implied.
                self.log.push(now.wall_ms, &me, kind, None, None, false);
            }
            Intent::Deaf(on) if connected => {
                let kind = if *on {
                    ActivityKind::Deafened
                } else {
                    ActivityKind::Undeafened
                };
                self.log.push(now.wall_ms, &me, kind, None, None, false);
            }
            Intent::UserVolume(name, v) => {
                self.user_volumes.insert(name.clone(), *v);
            }
            Intent::UserMute(name, m) => {
                if *m {
                    self.muted.insert(name.clone());
                } else {
                    self.muted.remove(name);
                }
            }
            _ => {}
        }
    }
}
