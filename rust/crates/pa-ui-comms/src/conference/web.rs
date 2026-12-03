//! The browser's call: livekit-client (the same SDK the Phaser client used) driven through
//! wasm-bindgen. The page must load it as the UMD global `window.LivekitClient`
//! (`livekit-client.umd.js`); without it a call says so and nothing else breaks.
//!
//! What it does, by the TypeScript's rules (`LiveKitConference.ts`): connect with adaptive stream
//! and dynacast and the capture defaults of CONFERENCE-40 (echo cancellation and noise
//! suppression on, AGC off, the stored mic as an ideal device), publish mic and — unless the token
//! says `video: false` — camera, best effort (CONFERENCE-42), the data channel's chat, reactions
//! and mute requests (CONFERENCE-60..65), per-member volume (CONFERENCE-70, `setVolume` on the
//! remote participant), remote audio as hidden `<audio>` elements, and device switching.
//!
//! Video reaches egui as textures: each video track is attached to a hidden `<video>` element and
//! drawn into a small canvas at most 15 times a second, whose pixels become the tile's frame. That
//! costs a copy per frame; DOM video positioned over the canvas would not, but would also draw
//! over every egui window, which the desktop's textures never do.
//!
//! Not here (recorded in the crate's report): the processed mic graph (gain / limiter / gate of
//! `micGraph.ts`: the browser's own capture is published, with gain and threshold not applied) and
//! camera background filters.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::media::*;
use crate::audio_settings::AudioSettings;

fn get(o: &JsValue, k: &str) -> JsValue {
    Reflect::get(o, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
}

fn set(o: &JsValue, k: &str, v: impl Into<JsValue>) {
    let _ = Reflect::set(o, &JsValue::from_str(k), &v.into());
}

fn call(o: &JsValue, m: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let f: Function = get(o, m).dyn_into()?;
    f.apply(o, &args.iter().cloned().collect::<Array>())
}

fn string(v: &JsValue) -> String {
    v.as_string().unwrap_or_default()
}

fn truthy(v: &JsValue) -> bool {
    v.is_truthy()
}

/// A promise's outcome, swallowed into a Result.
async fn wait(p: Result<JsValue, JsValue>) -> Result<JsValue, JsValue> {
    let p: Promise = p?.dyn_into()?;
    JsFuture::from(p).await
}

fn error_text(e: &JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "connection failed".into())
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// The UMD global, if the page loaded it.
fn sdk() -> Option<JsValue> {
    let w = web_sys::window()?;
    let lk = get(&w, "LivekitClient");
    (!lk.is_undefined() && !lk.is_null()).then_some(lk)
}

/// A room event handler (kept alive until the call ends).
type Handler = Closure<dyn FnMut(JsValue, JsValue, JsValue)>;

/// A hidden video of one track, and the canvas its pictures are read from.
struct VideoSink {
    video: web_sys::HtmlVideoElement,
    canvas: web_sys::HtmlCanvasElement,
    ctx: web_sys::CanvasRenderingContext2d,
    track: JsValue,
    seq: u64,
    last: f64,
    pixels: Vec<u8>,
    size: (u32, u32),
}

#[derive(Default)]
struct Inner {
    room: JsValue,
    events: Vec<MediaEvent>,
    state: CallState,
    dirty: bool,
    sinks: HashMap<String, VideoSink>,
    audio: HashMap<String, web_sys::HtmlMediaElement>,
    closures: Vec<Handler>,
    throttle: HashMap<String, f64>,
    volumes: HashMap<String, f32>,
    muted: HashMap<String, bool>,
    saved: HashMap<String, f32>,
    master: f32,
    host: Option<web_sys::HtmlElement>,
    left: bool,
    tiles_sig: String,
    level_at: f64,
}

pub struct WebCall {
    inner: Rc<RefCell<Inner>>,
}

/// Connect a call (see the module doc). Returns at once; the state stream tells how it went.
pub fn connect(
    url: &str,
    token: &str,
    video: bool,
    settings: &AudioSettings,
    saved: Vec<(String, f32)>,
) -> Box<dyn CallBackend> {
    let Some(lk) = sdk() else {
        return Box::new(Unavailable::new("Video calls need livekit-client on this page."));
    };
    let opts = js_sys::Object::new();
    set(&opts, "adaptiveStream", true);
    set(&opts, "dynacast", true);
    let audio = js_sys::Object::new();
    set(&audio, "echoCancellation", true);
    set(&audio, "noiseSuppression", true);
    set(&audio, "autoGainControl", false);
    if !settings.mic_id.is_empty() {
        set(&audio, "deviceId", settings.mic_id.as_str());
    }
    set(&opts, "audioCaptureDefaults", audio);
    if !settings.speaker_id.is_empty() {
        let out = js_sys::Object::new();
        set(&out, "deviceId", settings.speaker_id.as_str());
        set(&opts, "audioOutput", out);
    }
    let ctor: Function = match get(&lk, "Room").dyn_into() {
        Ok(f) => f,
        Err(_) => return Box::new(Unavailable::new("Video calls need livekit-client on this page.")),
    };
    let room = match Reflect::construct(&ctor, &Array::of1(&opts)) {
        Ok(r) => r,
        Err(e) => return Box::new(Unavailable::new(error_text(&e))),
    };
    let host = web_sys::window().and_then(|w| w.document()).and_then(|d| {
        let el: web_sys::HtmlElement = d.create_element("div").ok()?.dyn_into().ok()?;
        let _ = el.style().set_property("position", "fixed");
        let _ = el.style().set_property("width", "1px");
        let _ = el.style().set_property("height", "1px");
        let _ = el.style().set_property("overflow", "hidden");
        let _ = el.style().set_property("opacity", "0");
        let _ = el.style().set_property("pointer-events", "none");
        d.body()?.append_child(&el).ok()?;
        Some(el)
    });
    let inner = Rc::new(RefCell::new(Inner {
        room: room.clone(),
        state: CallState::idle(),
        saved: saved.into_iter().collect(),
        master: settings.master,
        host,
        dirty: true,
        ..Default::default()
    }));
    {
        let mut i = inner.borrow_mut();
        i.state.connected = false;
    }
    wire(&lk, &room, &inner);
    let (url, token) = (url.to_owned(), token.to_owned());
    let me = inner.clone();
    spawn_local(async move {
        let res = wait(call(&room, "connect", &[url.into(), token.into()])).await;
        if me.borrow().left {
            return;
        }
        if let Err(e) = res {
            // CONFERENCE-41: only the signalling connect is fatal.
            let mut i = me.borrow_mut();
            i.state = CallState {
                connected: false,
                cam_on: false,
                mic_on: false,
                screen_on: false,
                error: Some(error_text(&e)),
            };
            let s = i.state.clone();
            i.events.push(MediaEvent::State(s));
            return;
        }
        me.borrow_mut().state.connected = true;
        let lp = get(&room, "localParticipant");
        // CONFERENCE-42: best effort, mic first ("a meeting survives without a picture").
        let mic = wait(call(&lp, "setMicrophoneEnabled", &[true.into()])).await;
        let cam = if video {
            Some(wait(call(&lp, "setCameraEnabled", &[true.into()])).await)
        } else {
            None
        };
        let mut i = me.borrow_mut();
        i.state.mic_on = mic.is_ok();
        i.state.cam_on = matches!(cam, Some(Ok(_)));
        let dead: Vec<&str> = [
            (video && !i.state.cam_on).then_some("camera"),
            (!i.state.mic_on).then_some("microphone"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !dead.is_empty() {
            i.events.push(MediaEvent::Notice(format!(
                "No {}: device unavailable.",
                dead.join(" or ")
            )));
        }
        let s = i.state.clone();
        i.events.push(MediaEvent::State(s));
        i.dirty = true;
        drop(i);
        refresh_devices(&me);
    });
    Box::new(WebCall { inner })
}

/// Subscribe to the room's events; every one marks the roster dirty (it is rebuilt from the room
/// in `poll`), data packets and disconnects are handled on their own.
fn wire(lk: &JsValue, room: &JsValue, inner: &Rc<RefCell<Inner>>) {
    let events = get(lk, "RoomEvent");
    let dirtying = [
        "ParticipantConnected",
        "ParticipantDisconnected",
        "TrackSubscribed",
        "TrackUnsubscribed",
        "TrackMuted",
        "TrackUnmuted",
        "LocalTrackPublished",
        "LocalTrackUnpublished",
        "ActiveSpeakersChanged",
        "TrackPublished",
        "TrackUnpublished",
    ];
    let add = |name: &str, f: Closure<dyn FnMut(JsValue, JsValue, JsValue)>| {
        let ev = get(&events, name);
        let _ = call(room, "on", &[ev, f.as_ref().clone()]);
        inner.borrow_mut().closures.push(f);
    };
    for name in dirtying {
        let me = Rc::downgrade(inner);
        add(
            name,
            Closure::new(move |_a: JsValue, _b: JsValue, _c: JsValue| {
                if let Some(me) = me.upgrade() {
                    me.borrow_mut().dirty = true;
                }
            }),
        );
    }
    let me = Rc::downgrade(inner);
    add(
        "DataReceived",
        Closure::new(move |payload: JsValue, participant: JsValue, _c: JsValue| {
            if let Some(me) = me.upgrade() {
                on_data(&me, &payload, &participant);
            }
        }),
    );
    let me = Rc::downgrade(inner);
    add(
        "Disconnected",
        Closure::new(move |reason: JsValue, _b: JsValue, _c: JsValue| {
            if let Some(me) = me.upgrade() {
                let mut i = me.borrow_mut();
                i.state = CallState {
                    connected: false,
                    cam_on: false,
                    mic_on: false,
                    screen_on: false,
                    error: None,
                };
                let s = i.state.clone();
                i.events.push(MediaEvent::State(s));
                i.events
                    .push(MediaEvent::Disconnected(reason.as_string().unwrap_or_default()));
            }
        }),
    );
    let me = Rc::downgrade(inner);
    add(
        "MediaDevicesChanged",
        Closure::new(move |_a: JsValue, _b: JsValue, _c: JsValue| {
            if let Some(me) = me.upgrade() {
                refresh_devices(&me);
            }
        }),
    );
}

fn label_of(p: &JsValue, local: bool) -> String {
    if local {
        return "You".into();
    }
    let name = string(&get(p, "name"));
    if name.trim().is_empty() {
        string(&get(p, "identity"))
    } else {
        name
    }
}

/// `onData` (CONFERENCE-60..65): malformed packets and unknown `t` are dropped.
fn on_data(me: &Rc<RefCell<Inner>>, payload: &JsValue, participant: &JsValue) {
    let bytes = Uint8Array::new(payload).to_vec();
    let text = String::from_utf8_lossy(&bytes);
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else {
        return;
    };
    let identity = if participant.is_undefined() {
        "?".to_owned()
    } else {
        string(&get(participant, "identity"))
    };
    let from = if participant.is_undefined() {
        "?".to_owned()
    } else {
        label_of(participant, false)
    };
    let mut i = me.borrow_mut();
    match msg.get("t").and_then(|t| t.as_str()) {
        Some("chat") => {
            let Some(t) = msg.get("text").and_then(|t| t.as_str()) else {
                return;
            };
            let at = msg.get("at").and_then(|a| a.as_f64()).unwrap_or_else(now_ms);
            i.events.push(MediaEvent::Chat {
                from,
                text: t.to_owned(),
                at,
            });
        }
        Some("react") => {
            let Some(r) = msg.get("r").and_then(|r| r.as_str()) else {
                return;
            };
            if reaction_emoji(r).is_none() || !allow(&mut i.throttle, &identity) {
                return;
            }
            i.events.push(MediaEvent::Reaction {
                from,
                identity,
                id: r.to_owned(),
            });
        }
        Some("mute") => {
            let room = i.room.clone();
            let me_id = string(&get(&get(&room, "localParticipant"), "identity"));
            if msg.get("target").and_then(|t| t.as_str()) != Some(me_id.as_str()) || !i.state.mic_on {
                return;
            }
            i.state.mic_on = false;
            let s = i.state.clone();
            i.events.push(MediaEvent::State(s));
            i.events
                .push(MediaEvent::Notice(format!("{from} muted you. Press 🎤 Mic to unmute.")));
            drop(i);
            let _ = call(&get(&room, "localParticipant"), "setMicrophoneEnabled", &[false.into()]);
        }
        _ => {}
    }
}

/// One reaction per participant per 900 ms (CONFERENCE-62).
fn allow(t: &mut HashMap<String, f64>, identity: &str) -> bool {
    let now = now_ms();
    if now - t.get(identity).copied().unwrap_or(0.0) < 900.0 {
        return false;
    }
    t.insert(identity.to_owned(), now);
    true
}

fn publish(room: &JsValue, json: &str, to: Option<&str>) {
    let bytes = Uint8Array::from(json.as_bytes());
    let opts = js_sys::Object::new();
    set(&opts, "reliable", true);
    if let Some(t) = to {
        set(&opts, "destinationIdentities", Array::of1(&t.into()));
    }
    let p = call(
        &get(room, "localParticipant"),
        "publishData",
        &[bytes.into(), opts.into()],
    );
    spawn_local(async move {
        let _ = wait(p).await;
    });
}

/// The pickers' lists (`Room.getLocalDevices`, which never prompts, CONFERENCE-80).
fn refresh_devices(me: &Rc<RefCell<Inner>>) {
    let Some(lk) = sdk() else { return };
    let me = me.clone();
    spawn_local(async move {
        let ctor = get(&lk, "Room");
        let mut lists: Vec<Vec<Device>> = Vec::new();
        for kind in ["videoinput", "audioinput", "audiooutput"] {
            let list = wait(call(&ctor, "getLocalDevices", &[kind.into(), false.into()]))
                .await
                .unwrap_or(JsValue::UNDEFINED);
            let mut out = Vec::new();
            if let Ok(arr) = list.dyn_into::<Array>() {
                for d in arr.iter() {
                    let id = string(&get(&d, "deviceId"));
                    if id == "default" || id == "communications" {
                        continue;
                    }
                    out.push(Device {
                        id,
                        label: string(&get(&d, "label")),
                    });
                }
            }
            lists.push(out);
        }
        let mut i = me.borrow_mut();
        let room = i.room.clone();
        let active = |k: &str| {
            call(&room, "getActiveDevice", &[k.into()])
                .ok()
                .and_then(|v| v.as_string())
        };
        let d = Devices {
            speakers: lists.pop().unwrap_or_default(),
            mics: lists.pop().unwrap_or_default(),
            cameras: lists.pop().unwrap_or_default(),
            cam_id: active("videoinput"),
            mic_id: active("audioinput"),
            speaker_id: active("audiooutput"),
        };
        i.events.push(MediaEvent::Devices(d));
    });
}

impl Inner {
    /// Rebuild the roster, the tiles, the video sinks and the audio elements from the room.
    fn rebuild(&mut self) {
        self.dirty = false;
        let room = self.room.clone();
        let lp = get(&room, "localParticipant");
        if lp.is_undefined() {
            return;
        }
        let mut parts = Vec::new();
        let mut tiles = Vec::new();
        let mut want_video: HashMap<String, JsValue> = HashMap::new();
        let mut want_audio: HashMap<String, JsValue> = HashMap::new();
        let mut people = vec![(lp.clone(), true)];
        if let Ok(Some(it)) =
            js_sys::try_iter(&call(&get(&room, "remoteParticipants"), "values", &[]).unwrap_or(JsValue::UNDEFINED))
        {
            for p in it.flatten() {
                people.push((p, false));
            }
        }
        for (p, local) in people {
            let identity = string(&get(&p, "identity"));
            let name = label_of(&p, local);
            let pubs = call(&p, "getTrackPublications", &[])
                .ok()
                .and_then(|v| v.dyn_into::<Array>().ok())
                .unwrap_or_default();
            let mut camera = false;
            for publ in pubs.iter() {
                let source = string(&get(&publ, "source"));
                let track = get(&publ, "track");
                let muted = truthy(&get(&publ, "isMuted"));
                let kind = string(&get(&publ, "kind"));
                if track.is_undefined() || track.is_null() {
                    continue;
                }
                match (kind.as_str(), source.as_str()) {
                    ("video", "camera") if !muted => {
                        camera = true;
                        want_video.insert(
                            if local {
                                "local-cam".into()
                            } else {
                                format!("p:{identity}")
                            },
                            track,
                        );
                    }
                    ("video", "screen_share") => {
                        let key = if local {
                            "local-screen".into()
                        } else {
                            format!("s:{}", string(&get(&publ, "trackSid")))
                        };
                        tiles.push(TileInfo {
                            key: key.clone(),
                            identity: identity.clone(),
                            screen: true,
                            local,
                        });
                        want_video.insert(key, track);
                    }
                    ("audio", _) if !local => {
                        want_audio.insert(format!("{identity}/{}", string(&get(&publ, "trackSid"))), track);
                    }
                    _ => {}
                }
            }
            tiles.insert(
                tiles.iter().filter(|t| !t.screen).count(),
                TileInfo {
                    key: if local {
                        "local-cam".into()
                    } else {
                        format!("p:{identity}")
                    },
                    identity: identity.clone(),
                    screen: false,
                    local,
                },
            );
            if !local && !self.volumes.contains_key(&identity) {
                // CONFERENCE-71: a remembered volume by name, else identity.
                let raw = string(&get(&p, "name"));
                let key = if raw.trim().is_empty() { identity.clone() } else { raw };
                if let Some(v) = self.saved.get(&key).copied() {
                    self.volumes.insert(identity.clone(), v);
                }
            }
            let volume = if local {
                1.0
            } else {
                self.volumes.get(&identity).copied().unwrap_or(1.0)
            };
            let muted_locally = !local && self.muted.get(&identity).copied().unwrap_or(false);
            if !local {
                let eff = if muted_locally {
                    0.0
                } else {
                    (volume * self.master).min(1.0)
                };
                let _ = call(&p, "setVolume", &[eff.into()]);
            }
            parts.push(Participant {
                identity,
                name,
                speaking: truthy(&get(&p, "isSpeaking")),
                mic_muted: !truthy(&get(&p, "isMicrophoneEnabled")),
                camera,
                is_local: local,
                volume,
                muted_locally,
            });
        }
        // video sinks: attach new tracks, detach gone ones
        self.sinks.retain(|k, s| {
            let keep = want_video.get(k).is_some_and(|t| t == &s.track);
            if !keep {
                let _ = call(&s.track, "detach", &[s.video.clone().into()]);
                s.video.remove();
            }
            keep
        });
        for (k, track) in want_video {
            if self.sinks.contains_key(&k) {
                continue;
            }
            if let Some(s) = make_sink(&track, self.host.as_ref()) {
                self.sinks.insert(k, s);
            }
        }
        // remote audio: one hidden element per track (CONFERENCE-56)
        self.audio.retain(|k, el| {
            let keep = want_audio.contains_key(k);
            if !keep {
                el.remove();
            }
            keep
        });
        for (k, track) in want_audio {
            if self.audio.contains_key(&k) {
                continue;
            }
            if let Ok(el) = call(&track, "attach", &[]).and_then(|e| e.dyn_into::<web_sys::HtmlMediaElement>()) {
                if let Some(h) = &self.host {
                    let _ = h.append_child(&el);
                }
                self.audio.insert(k, el);
            }
        }
        let screens = tiles.iter().filter(|t| t.screen).count();
        let sig: String = tiles.iter().map(|t| t.key.as_str()).collect::<Vec<_>>().join("|");
        if sig != self.tiles_sig {
            self.tiles_sig = sig;
            self.events.push(MediaEvent::Tiles(tiles));
            self.events.push(MediaEvent::Screens(screens));
        }
        self.events.push(MediaEvent::Participants(parts));
        // our own mic and camera as LiveKit sees them
        let mic = truthy(&get(&lp, "isMicrophoneEnabled"));
        let cam = truthy(&get(&lp, "isCameraEnabled"));
        let scr = truthy(&get(&lp, "isScreenShareEnabled"));
        if self.state.connected && (mic != self.state.mic_on || cam != self.state.cam_on || scr != self.state.screen_on)
        {
            self.state.mic_on = mic;
            self.state.cam_on = cam;
            self.state.screen_on = scr;
            let s = self.state.clone();
            self.events.push(MediaEvent::State(s));
        }
    }
}

fn make_sink(track: &JsValue, host: Option<&web_sys::HtmlElement>) -> Option<VideoSink> {
    let video: web_sys::HtmlVideoElement = call(track, "attach", &[]).ok()?.dyn_into().ok()?;
    video.set_muted(true);
    let _ = video.set_attribute("playsinline", "");
    if let Some(h) = host {
        let _ = h.append_child(&video);
    }
    let doc = web_sys::window()?.document()?;
    let canvas: web_sys::HtmlCanvasElement = doc.create_element("canvas").ok()?.dyn_into().ok()?;
    let ctx: web_sys::CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    Some(VideoSink {
        video,
        canvas,
        ctx,
        track: track.clone(),
        seq: 0,
        last: 0.0,
        pixels: Vec::new(),
        size: (0, 0),
    })
}

impl CallBackend for WebCall {
    fn poll(&mut self) -> Vec<MediaEvent> {
        let mut i = self.inner.borrow_mut();
        if i.left {
            return Vec::new();
        }
        if i.state.connected {
            // ActiveSpeakersChanged marks dirty; speaking flags also change without it, so the
            // roster is refreshed at least twice a second.
            let now = now_ms();
            if now - i.level_at > 50.0 {
                i.level_at = now;
                let l = get(&get(&i.room, "localParticipant"), "audioLevel")
                    .as_f64()
                    .unwrap_or(0.0) as f32;
                let level = if i.state.mic_on { l.clamp(0.0, 1.0) } else { 0.0 };
                i.events.push(MediaEvent::MicLevel(level));
                if (now as u64 / 50).is_multiple_of(10) {
                    i.dirty = true;
                }
            }
            if i.dirty {
                i.rebuild();
            }
        }
        std::mem::take(&mut i.events)
    }

    fn set_mic(&mut self, on: bool) {
        let me = self.inner.clone();
        let lp = get(&me.borrow().room, "localParticipant");
        spawn_local(async move {
            let ok = wait(call(&lp, "setMicrophoneEnabled", &[on.into()])).await.is_ok();
            let mut i = me.borrow_mut();
            i.state.mic_on = on && ok;
            if on && !ok {
                i.events.push(MediaEvent::Notice(
                    "Microphone unavailable. Check that your browser lets this site use it.".into(),
                ));
            }
            let s = i.state.clone();
            i.events.push(MediaEvent::State(s));
            i.dirty = true;
        });
    }

    fn set_camera(&mut self, on: bool) {
        let me = self.inner.clone();
        let lp = get(&me.borrow().room, "localParticipant");
        spawn_local(async move {
            let ok = wait(call(&lp, "setCameraEnabled", &[on.into()])).await.is_ok();
            let mut i = me.borrow_mut();
            i.state.cam_on = on && ok;
            if on && !ok {
                i.events.push(MediaEvent::Notice(
                    "Camera unavailable. Check that your browser lets this site use it.".into(),
                ));
            }
            let s = i.state.clone();
            i.events.push(MediaEvent::State(s));
            i.dirty = true;
        });
    }

    fn set_screen(&mut self, on: bool) {
        let me = self.inner.clone();
        let lp = get(&me.borrow().room, "localParticipant");
        spawn_local(async move {
            // CONFERENCE-47: a failure or a cancel is screenOn false, silently.
            let ok = wait(call(&lp, "setScreenShareEnabled", &[on.into()])).await.is_ok();
            let mut i = me.borrow_mut();
            i.state.screen_on = on && ok;
            let s = i.state.clone();
            i.events.push(MediaEvent::State(s));
            i.dirty = true;
        });
    }

    fn send_chat(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let at = now_ms();
        let json = serde_json::json!({ "t": "chat", "text": text, "at": at as i64 }).to_string();
        let mut i = self.inner.borrow_mut();
        publish(&i.room, &json, None);
        i.events.push(MediaEvent::Chat {
            from: "You".into(),
            text: text.to_owned(),
            at,
        });
    }

    fn send_reaction(&mut self, id: &str) {
        let mut i = self.inner.borrow_mut();
        let me_id = string(&get(&get(&i.room, "localParticipant"), "identity"));
        if reaction_emoji(id).is_none() || !allow(&mut i.throttle, &me_id) {
            return;
        }
        publish(&i.room, &serde_json::json!({ "t": "react", "r": id }).to_string(), None);
        i.events.push(MediaEvent::Reaction {
            from: "You".into(),
            identity: me_id,
            id: id.to_owned(),
        });
    }

    fn request_mute(&mut self, identity: &str) {
        let mut i = self.inner.borrow_mut();
        publish(
            &i.room,
            &serde_json::json!({ "t": "mute", "target": identity }).to_string(),
            Some(identity),
        );
        let p = call(&get(&i.room, "remoteParticipants"), "get", &[identity.into()]).unwrap_or(JsValue::UNDEFINED);
        let name = if p.is_undefined() {
            identity.to_owned()
        } else {
            label_of(&p, false)
        };
        i.events.push(MediaEvent::Notice(format!("Asked {name} to mute.")));
    }

    fn set_volume(&mut self, identity: &str, v: f32) {
        let mut i = self.inner.borrow_mut();
        i.volumes.insert(identity.to_owned(), v.clamp(0.0, 1.0));
        i.dirty = true;
    }

    fn set_muted(&mut self, identity: &str, muted: bool) {
        let mut i = self.inner.borrow_mut();
        i.muted.insert(identity.to_owned(), muted);
        i.dirty = true;
    }

    fn switch_camera(&mut self, id: &str) {
        switch(&self.inner, "videoinput", id);
    }
    fn switch_mic(&mut self, id: &str) {
        switch(&self.inner, "audioinput", id);
    }
    fn switch_speaker(&mut self, id: &str) {
        switch(&self.inner, "audiooutput", id);
    }

    fn apply_audio(&mut self, s: &AudioSettings) {
        let mut i = self.inner.borrow_mut();
        i.master = s.master;
        i.dirty = true;
        let room = i.room.clone();
        drop(i);
        // CONFERENCE-75: a settings change re-applies the stored devices when they are set.
        if !s.speaker_id.is_empty()
            && call(&room, "getActiveDevice", &["audiooutput".into()])
                .ok()
                .and_then(|v| v.as_string())
                .as_deref()
                != Some(s.speaker_id.as_str())
        {
            switch(&self.inner, "audiooutput", &s.speaker_id);
        }
        if !s.mic_id.is_empty()
            && call(&room, "getActiveDevice", &["audioinput".into()])
                .ok()
                .and_then(|v| v.as_string())
                .as_deref()
                != Some(s.mic_id.as_str())
        {
            switch(&self.inner, "audioinput", &s.mic_id);
        }
    }

    fn with_frame(&mut self, key: &str, known: u64, f: &mut dyn FnMut(Frame<'_>)) {
        let mut i = self.inner.borrow_mut();
        let Some(s) = i.sinks.get_mut(key) else { return };
        let now = now_ms();
        if now - s.last >= 66.0 && s.video.ready_state() >= 2 {
            let (vw, vh) = (s.video.video_width(), s.video.video_height());
            if vw > 0 && vh > 0 {
                let scale = (640.0 / vw as f64).min(1.0);
                let (w, h) = (
                    ((vw as f64) * scale).round().max(1.0) as u32,
                    ((vh as f64) * scale).round().max(1.0) as u32,
                );
                if s.size != (w, h) {
                    s.canvas.set_width(w);
                    s.canvas.set_height(h);
                    s.size = (w, h);
                }
                if s.ctx
                    .draw_image_with_html_video_element_and_dw_and_dh(&s.video, 0.0, 0.0, w as f64, h as f64)
                    .is_ok()
                    && let Ok(img) = s.ctx.get_image_data(0, 0, w as i32, h as i32)
                {
                    s.pixels = img.data().0;
                    s.seq += 1;
                    s.last = now;
                }
            }
        }
        if s.seq != known && !s.pixels.is_empty() {
            f(Frame {
                seq: s.seq,
                width: s.size.0,
                height: s.size.1,
                rgba: &s.pixels,
            });
        }
    }

    fn show_tile(&mut self, _key: &str, _visible: bool, _size: (u32, u32)) {
        // adaptive stream follows the hidden <video> elements' own visibility; nothing to tell.
    }

    fn leave(&mut self) {
        let mut i = self.inner.borrow_mut();
        if i.left {
            return;
        }
        i.left = true;
        let room = i.room.clone();
        let _ = call(&room, "removeAllListeners", &[]);
        for (_, s) in i.sinks.drain() {
            let _ = call(&s.track, "detach", &[s.video.clone().into()]);
            s.video.remove();
        }
        for (_, el) in i.audio.drain() {
            el.remove();
        }
        if let Some(h) = i.host.take() {
            h.remove();
        }
        i.closures.clear();
        let p = call(&room, "disconnect", &[]);
        spawn_local(async move {
            let _ = wait(p).await;
        });
    }
}

impl Drop for WebCall {
    fn drop(&mut self) {
        self.leave();
    }
}

fn switch(me: &Rc<RefCell<Inner>>, kind: &str, id: &str) {
    let room = me.borrow().room.clone();
    let p = call(&room, "switchActiveDevice", &[kind.into(), id.into()]);
    let me = me.clone();
    spawn_local(async move {
        let _ = wait(p).await;
        refresh_devices(&me);
    });
}

thread_local! {
    static AUDIO: RefCell<Option<web_sys::AudioContext>> = const { RefCell::new(None) };
}

/// The reaction jingles (`reactions.ts`), at the viewer's volume (CONFERENCE-67).
pub fn jingle(id: &str, volume: f32) {
    const V: f32 = 0.1;
    use web_sys::OscillatorType::{Sine, Square, Triangle};
    let notes: &[(f32, f64, f64, f32, web_sys::OscillatorType)] = match id {
        "up" => &[(523.25, 0.0, 0.1, V, Triangle), (783.99, 0.09, 0.16, V, Triangle)],
        "heart" => &[(659.25, 0.0, 0.18, V * 0.9, Sine), (987.77, 0.08, 0.3, V * 0.8, Sine)],
        "laugh" => &[
            (880.0, 0.0, 0.07, V, Square),
            (1108.73, 0.08, 0.07, V, Square),
            (880.0, 0.16, 0.1, V, Square),
        ],
        "clap" => &[
            (1500.0, 0.0, 0.04, V * 0.8, Square),
            (1300.0, 0.07, 0.04, V * 0.8, Square),
            (1600.0, 0.13, 0.05, V * 0.8, Square),
        ],
        "party" => &[
            (523.25, 0.0, 0.07, V, Triangle),
            (659.25, 0.07, 0.07, V, Triangle),
            (783.99, 0.14, 0.07, V, Triangle),
            (1046.5, 0.21, 0.22, V, Triangle),
        ],
        _ => return,
    };
    AUDIO.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = web_sys::AudioContext::new().ok();
        }
        let Some(ac) = slot.as_ref() else { return };
        let _ = ac.resume();
        let t0 = ac.current_time();
        for (freq, start, dur, vol, wave) in notes {
            let (Ok(osc), Ok(gain)) = (ac.create_oscillator(), ac.create_gain()) else {
                continue;
            };
            osc.set_type(*wave);
            osc.frequency().set_value(*freq);
            let at = t0 + start;
            let _ = gain.gain().set_value_at_time(vol * volume, at);
            let _ = gain.gain().exponential_ramp_to_value_at_time(0.0001, at + dur);
            let _ = osc.connect_with_audio_node(&gain);
            let _ = gain.connect_with_audio_node(&ac.destination());
            let _ = osc.start_with_when(at);
            let _ = osc.stop_with_when(at + dur + 0.02);
        }
    });
}
