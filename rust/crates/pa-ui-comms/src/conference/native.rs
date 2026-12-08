//! The desktop's call: the LiveKit engine of `crate::lk` (copied from
//! `native/crates/pa-conference`) behind [`CallBackend`]. Audio goes through the one shared
//! `pa-audio` engine (`pa_client_core::audio::AudioEngineRes`): the microphone is a tap on its
//! capture chain, every participant a source in its mixer.
//!
//! Built without the `calls` feature, [`connect`] answers with [`Unavailable`]: the engine needs the
//! prebuilt libwebrtc, and the rest of the client must build without it.

use std::collections::HashMap;
use std::sync::Arc;

use super::media::*;
use crate::audio_settings::AudioSettings;
use crate::lk;

/// Connect a call with a minted token. `saved_volumes` are the remembered per-member volumes
/// (`pa-conf-peervol`).
pub fn connect(
    url: &str,
    token: &str,
    video: bool,
    audio: Option<&pa_audio::EngineHandle>,
    settings: &AudioSettings,
    saved_volumes: Vec<(String, f32)>,
    camera_pref: Option<(String, String)>,
) -> Box<dyn CallBackend> {
    let Some(audio) = audio else {
        return Box::new(Unavailable::new("No audio device engine — calls need one."));
    };
    let reply = lk::TokenReply {
        url: url.to_owned(),
        token: token.to_owned(),
        room: String::new(),
        video,
        source: String::new(),
        key: None,
    };
    let opts = lk::CallOptions {
        audio: lk_audio(settings),
        saved_volumes,
        camera_pref,
        ..lk::CallOptions::default()
    };
    match lk::Call::connect(reply, audio, opts) {
        Ok((handle, events)) => Box::new(NativeCall {
            handle,
            events,
            state: lk::CallState::default(),
            slots: HashMap::new(),
            frames: HashMap::new(),
        }),
        Err(lk::CallError::NotBuilt) => Box::new(Unavailable::new("Video calls are not available in this build.")),
        Err(e) => Box::new(Unavailable::new(e.to_string())),
    }
}

fn lk_audio(s: &AudioSettings) -> lk::AudioSettings {
    lk::AudioSettings {
        mic_id: s.mic_id.clone(),
        speaker_id: s.speaker_id.clone(),
        master: s.master,
        mic_gain: s.mic_gain,
        mic_threshold: s.mic_threshold,
    }
}

struct NativeCall {
    handle: lk::CallHandle,
    events: lk::EventRx<lk::CallEvent>,
    state: lk::CallState,
    slots: HashMap<String, lk::VideoSlot>,
    /// The frame last handed out per tile, kept so the borrow outlives the slot's lock.
    frames: HashMap<String, Arc<lk::RgbaFrame>>,
}

fn state(s: &lk::CallState) -> CallState {
    CallState {
        connected: s.connected,
        cam_on: s.cam_on,
        mic_on: s.mic_on,
        screen_on: s.screen_on,
        error: s.error.clone(),
    }
}

fn devices(d: &lk::DeviceReport) -> Devices {
    let conv = |v: &[pa_audio::DeviceInfo]| {
        v.iter()
            .map(|d| Device {
                id: d.id.clone(),
                label: d.label.clone(),
            })
            .collect()
    };
    Devices {
        cameras: conv(&d.cameras),
        mics: conv(&d.mics),
        speakers: conv(&d.speakers),
        cam_id: d.cam_id.clone(),
        mic_id: d.mic_id.clone(),
        speaker_id: d.speaker_id.clone(),
    }
}

impl CallBackend for NativeCall {
    fn poll(&mut self) -> Vec<MediaEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                lk::CallEvent::Connected => {}
                lk::CallEvent::State(s) => {
                    out.push(MediaEvent::State(state(&s)));
                    self.state = s;
                }
                lk::CallEvent::Participants(list) => out.push(MediaEvent::Participants(
                    list.into_iter()
                        .map(|p| Participant {
                            identity: p.identity,
                            name: p.name,
                            speaking: p.speaking,
                            mic_muted: p.mic_muted,
                            camera: p.camera,
                            is_local: p.is_local,
                            volume: p.volume,
                            muted_locally: p.muted_locally,
                        })
                        .collect(),
                )),
                lk::CallEvent::Tiles(tiles) => {
                    self.slots = tiles.iter().map(|t| (t.key.clone(), t.slot.clone())).collect();
                    self.frames.retain(|k, _| self.slots.contains_key(k));
                    out.push(MediaEvent::Tiles(
                        tiles
                            .into_iter()
                            .map(|t| TileInfo {
                                key: t.key,
                                identity: t.identity,
                                screen: t.screen,
                                local: t.local,
                            })
                            .collect(),
                    ));
                }
                lk::CallEvent::Screens(n) => out.push(MediaEvent::Screens(n)),
                lk::CallEvent::Data {
                    from, identity, packet, ..
                } => match packet {
                    lk::DataPacket::Chat { text, at } => out.push(MediaEvent::Chat {
                        from,
                        text,
                        at: at.unwrap_or_else(now_ms),
                    }),
                    lk::DataPacket::Reaction { r } => out.push(MediaEvent::Reaction { from, identity, id: r }),
                    lk::DataPacket::Mute { .. } => {}
                },
                lk::CallEvent::Notice(t) => out.push(MediaEvent::Notice(t)),
                lk::CallEvent::Devices(d) => out.push(MediaEvent::Devices(devices(&d))),
                lk::CallEvent::Filter(_) => {}
                lk::CallEvent::FilterFellBack(t) => out.push(MediaEvent::Notice(t)),
                lk::CallEvent::MicLevel(l) => out.push(MediaEvent::MicLevel(l)),
                lk::CallEvent::Disconnected(r) => out.push(MediaEvent::Disconnected(r)),
            }
        }
        out
    }

    fn set_mic(&mut self, on: bool) {
        self.handle.set_mic(on);
    }
    fn set_camera(&mut self, on: bool) {
        self.handle.set_camera(on);
    }
    fn set_screen(&mut self, on: bool) {
        self.handle.set_screen(on.then_some(lk::ScreenSource::Picker));
    }
    fn send_chat(&mut self, text: &str) {
        self.handle.send_chat(text);
    }
    fn send_reaction(&mut self, id: &str) {
        self.handle.send_reaction(id);
    }
    fn request_mute(&mut self, identity: &str) {
        self.handle.request_mute(identity);
    }
    fn set_volume(&mut self, identity: &str, v: f32) {
        self.handle.set_volume(identity, v);
    }
    fn set_muted(&mut self, identity: &str, muted: bool) {
        self.handle.set_muted(identity, muted);
    }
    fn switch_camera(&mut self, id: &str) {
        self.handle.switch_device(id);
    }
    fn switch_mic(&mut self, id: &str) {
        self.handle.switch_mic(id);
    }
    fn switch_speaker(&mut self, id: &str) {
        self.handle.switch_speaker(id);
    }
    fn apply_audio(&mut self, s: &AudioSettings) {
        self.handle.apply_audio_settings(lk_audio(s));
    }
    fn with_frame(&mut self, key: &str, known: u64, f: &mut dyn FnMut(Frame<'_>)) {
        let Some(slot) = self.slots.get(key) else { return };
        if slot.seq() == known {
            return;
        }
        let Some(frame) = slot.latest_arc() else { return };
        f(Frame {
            seq: slot.seq(),
            width: frame.width,
            height: frame.height,
            rgba: &frame.pixels,
        });
        self.frames.insert(key.to_owned(), frame);
    }
    fn show_tile(&mut self, key: &str, visible: bool, size: (u32, u32)) {
        if let Some(slot) = self.slots.get(key) {
            slot.hide(!visible);
            if visible && size.0 > 0 && size.1 > 0 {
                slot.set_wanted(size.0, size.1);
            }
        }
    }
    fn leave(&mut self) {
        self.handle.leave();
    }
}

impl Drop for NativeCall {
    fn drop(&mut self) {
        self.handle.leave();
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}
