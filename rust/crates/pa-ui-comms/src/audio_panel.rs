//! The Audio panel (`voice/AudioSettingsUI.ts`, CONFERENCE-76): the viewer's microphone and
//! playback settings and nothing else. Rows `Mic` and `Speaker` (first option `System default`),
//! `Mic sens.` 0..2000, `Volume` 0..200, `Threshold` 0..100, the `Level` meter with `Test`, and
//! the explanation. Every input writes [`SharedAudio`] at once; a running call follows.
//!
//! Desktop: devices and the test come from the shared `pa-audio` engine (the test is a tap on
//! its capture chain, so the meter shows what a call would send). Browser:
//! `navigator.mediaDevices` and a `getUserMedia` graph of its own.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32, CornerRadius, Sense, Stroke, StrokeKind, Ui, Vec2};
use pa_client_core::kit::{self, tok};

use crate::audio_settings::{AudioSettings, MicLevel, SharedAudio};
use crate::ids;
use crate::look;

/// The disabled `Test` button's tooltip.
pub const TEST_BLOCKED: &str = "A call is using the mic — this is its live level";

/// One device in a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub id: String,
    pub label: String,
}

/// The panel's own state.
#[derive(Resource, Default)]
pub struct AudioPanel {
    pub inputs: Vec<DeviceEntry>,
    pub outputs: Vec<DeviceEntry>,
    pub testing: bool,
    /// `No mic` until this time (seconds).
    pub failed_until: Option<f64>,
    pub test_level: f32,
    watching: bool,
    #[cfg(target_arch = "wasm32")]
    web: web::WebAudio,
    #[cfg(not(target_arch = "wasm32"))]
    tap: Option<std::sync::Mutex<NativeTest>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct NativeTest {
    tap: pa_audio::MicTap,
    gain_before: f32,
    buf: Vec<f32>,
}

#[cfg(not(target_arch = "wasm32"))]
type EngineRef<'a> = Option<&'a pa_client_core::audio::AudioEngineRes>;
#[cfg(target_arch = "wasm32")]
type EngineRef<'a> = Option<&'a ()>;

pub struct AudioPanelPlugin;

impl Plugin for AudioPanelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioPanel>()
            .add_systems(Update, tick)
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// `label || Device <n>` (CONFERENCE-76).
pub fn device_label(d: &DeviceEntry, i: usize) -> String {
    if d.label.is_empty() {
        format!("Device {}", i + 1)
    } else {
        d.label.clone()
    }
}

/// The level meter (`#pa-as-meter`, `#pa-mb-meter`): a 16 px well with a 2 px border and .3 rem
/// corners, the fill as wide as the level (lit green when `level > 0.001 && level >= threshold`)
/// and a 2 px yellow marker at the threshold.
pub fn level_meter(ui: &mut Ui, pen: look::Pen, rect: egui::Rect, level: f32, threshold: f32) {
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(6),
        pen.c(tok::DEEP_INSET),
        Stroke::new(tok::BORDER_W, pen.c(tok::BORDER)),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(tok::BORDER_W);
    let lit = level > 0.001 && level >= threshold;
    let mut fill = inner;
    fill.set_width((inner.width() * level.clamp(0.0, 1.0)).round());
    p.rect_filled(
        fill,
        CornerRadius::ZERO,
        pen.c(if lit { tok::LIVE_DARK } else { Color32::from_rgb(0x6b, 0x72, 0x80) }),
    );
    let x = inner.left() + inner.width() * threshold.clamp(0.0, 1.0);
    p.rect_filled(
        egui::Rect::from_min_max(egui::pos2(x, inner.top()), egui::pos2(x + 2.0, inner.bottom())),
        0,
        pen.c(tok::HIGHLIGHT),
    );
}

/// The options of a device `<select>` (`System default` first when `with_default`).
pub fn device_options(list: &[DeviceEntry], with_default: bool) -> Vec<(String, String)> {
    let mut v = Vec::new();
    if with_default {
        v.push((String::new(), "System default".to_owned()));
    }
    v.extend(list.iter().enumerate().map(|(i, d)| (d.id.clone(), device_label(d, i))));
    v
}

/// What a device `<select>` shows: with none of that kind a disabled `—`; otherwise the active
/// device's label, and `System default` (or the first device where there is no such entry).
pub fn device_shown(list: &[DeviceEntry], current: &str, with_default: bool) -> String {
    if list.is_empty() {
        return "\u{2014}".to_owned();
    }
    match list.iter().enumerate().find(|(_, d)| d.id == current) {
        Some((i, d)) => device_label(d, i),
        None if with_default => "System default".to_owned(),
        None => device_label(&list[0], 0),
    }
}

fn tick(
    mut panel: ResMut<AudioPanel>,
    panels: Res<Panels>,
    level: Res<MicLevel>,
    audio: Res<SharedAudio>,
    #[cfg(not(target_arch = "wasm32"))] engine: Option<Res<pa_client_core::audio::AudioEngineRes>>,
) {
    let open = panels.is_open(ids::AUDIO);
    #[cfg(not(target_arch = "wasm32"))]
    let eng: EngineRef = engine.as_deref();
    #[cfg(target_arch = "wasm32")]
    let eng: EngineRef = None;
    // A call owns the mic: the test steps aside (`setMicLevel`).
    if (level.from_call || !open) && panel.testing {
        stop_test(&mut panel, eng);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(e) = engine.as_deref() {
        if open != panel.watching {
            panel.watching = open;
            e.handle.watch_devices(open);
        }
        if open {
            let d = e.handle.devices();
            let conv = |v: &[pa_audio::DeviceInfo]| {
                v.iter()
                    .map(|d| DeviceEntry {
                        id: d.id.clone(),
                        label: d.label.clone(),
                    })
                    .collect()
            };
            panel.inputs = conv(&d.inputs);
            panel.outputs = conv(&d.outputs);
        }
        if let Some(t) = panel.tap.as_mut().and_then(|m| m.get_mut().ok()) {
            let n = t.tap.frame_len();
            t.buf.resize(n, 0.0);
            while t.tap.pop(&mut t.buf) {}
            if audio.is_changed() {
                e.handle.capture().set_gain(audio.settings.mic_gain);
            }
            panel.test_level = e.handle.capture().level();
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        if open && !panel.watching {
            panel.watching = true;
            panel.web.refresh();
        } else if !open {
            panel.watching = false;
        }
        let (ins, outs) = panel.web.devices();
        panel.inputs = ins;
        panel.outputs = outs;
        if panel.testing {
            if audio.is_changed() {
                panel.web.set_gain(audio.settings.mic_gain);
            }
            match panel.web.level() {
                Some(l) => panel.test_level = l,
                None if panel.web.failed() => {
                    panel.testing = false;
                    panel.failed_until = Some(web::now() + 2.0);
                }
                None => {}
            }
        }
    }
    let _ = &audio;
}

fn stop_test(panel: &mut AudioPanel, engine: EngineRef) {
    panel.testing = false;
    panel.test_level = 0.0;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(t) = panel.tap.take().and_then(|m| m.into_inner().ok())
        && let Some(e) = engine
    {
        e.handle.capture().set_gain(t.gain_before);
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = engine;
        panel.web.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut panel: ResMut<AudioPanel>,
    mut audio: ResMut<SharedAudio>,
    level: Res<MicLevel>,
    time: Res<Time<Real>>,
    #[cfg(not(target_arch = "wasm32"))] engine: Option<Res<pa_client_core::audio::AudioEngineRes>>,
) -> Result {
    let mut open = panels.is_open(ids::AUDIO);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let now = time.elapsed_secs_f64();
    if panel.failed_until.is_some_and(|t| now > t) {
        panel.failed_until = None;
    }
    let mut s: AudioSettings = audio.settings.clone();
    let mut test_clicked = false;
    kit::popover(&ctx, "pa-audio", "Audio", false, &mut open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let pen = look::Pen::default();
        let w = ui.available_width();
        let label_w = 4.5 * tok::REM;
        let gap = 0.55 * tok::REM;
        let row = |ui: &mut Ui, h: f32| ui.allocate_exact_size(Vec2::new(w, h), Sense::hover()).0;
        let label = |ui: &Ui, r: egui::Rect, text: &str, cy: f32| {
            look::text(ui, r.left(), cy, text, 18.0, tok::MUTED);
        };
        let ctl_x = label_w + gap;
        ui.add_space(9.0);
        // Mic and Speaker: a <select> 39 px high.
        for (which, name) in [(0, "Mic"), (1, "Speaker")] {
            let r = row(ui, 39.0);
            label(ui, r, name, r.center().y);
            let sel = egui::Rect::from_min_max(egui::pos2(r.left() + ctl_x, r.top()), r.right_bottom());
            let (list, cur) = if which == 0 { (&panel.inputs, &s.mic_id) } else { (&panel.outputs, &s.speaker_id) };
            let shown = device_shown(list, cur, true);
            let picked = look::select(
                ui,
                pen,
                sel,
                ("pa-as", which),
                &shown,
                17.0,
                13.0,
                &device_options(list, true),
                !list.is_empty(),
            );
            if let Some(id) = picked {
                if which == 0 {
                    s.mic_id = id;
                } else {
                    s.speaker_id = id;
                }
            }
            ui.add_space(9.0);
        }
        // The three ranges: 20 px rows, the input 2 px in from its box.
        let ranges = |ui: &mut Ui, name: &str, id: &str, v: &mut f32, max: f32| -> bool {
            let r = row(ui, 20.0);
            label(ui, r, name, r.top() + 10.0);
            let rng = egui::Rect::from_min_max(
                egui::pos2(r.left() + ctl_x + 2.0, r.top() + 2.0),
                egui::pos2(r.right() - 2.0, r.top() + 18.0),
            );
            let mut f = *v / max;
            let resp = look::range(ui, pen, rng, id, &mut f);
            ui.add_space(9.0);
            if resp.changed() {
                *v = (f * max).round();
                true
            } else {
                false
            }
        };
        let mut g = (s.mic_gain * 100.0).round();
        if ranges(ui, "Mic sens.", "gain", &mut g, 2000.0) {
            s.mic_gain = g / 100.0;
        }
        let mut m = (s.master * 100.0).round();
        if ranges(ui, "Volume", "master", &mut m, 200.0) {
            s.master = m / 100.0;
        }
        let mut t = (s.mic_threshold * 100.0).round();
        if ranges(ui, "Threshold", "thresh", &mut t, 100.0) {
            s.mic_threshold = t / 100.0;
        }
        // Level: the meter (16 px, centred in a 30 px row) and the Test button.
        let r = row(ui, 30.0);
        label(ui, r, "Level", r.top() + 15.0 - 0.5);
        let shown = if level.from_call { level.level } else { panel.test_level };
        let meter = egui::Rect::from_min_size(
            egui::pos2(r.left() + ctl_x, r.top() + 7.0),
            Vec2::new(r.width() - ctl_x - 50.0 - gap, 16.0),
        );
        level_meter(ui, pen, meter, shown, s.mic_threshold);
        let name = if panel.failed_until.is_some() {
            "No mic"
        } else if panel.testing {
            "Stop"
        } else {
            "Test"
        };
        let bw = look::width(ui, name, 16.0) + 2.0 * (12.0 + tok::BORDER_W);
        let br = egui::Rect::from_min_size(egui::pos2(r.right() - bw.max(50.0), r.top()), Vec2::new(bw.max(50.0), 30.0));
        ui.add_enabled_ui(!level.from_call, |ui| {
            let look = kit::Look { size: 16.0, radius: 7, ..kit::Look::SMALL };
            let resp = kit::button_at_look(
                ui,
                br,
                name,
                kit::Look { text: tok::TEXT, ..look },
                if panel.testing { kit::Tone::Primary } else { kit::Tone::Plain },
            );
            let resp = if level.from_call {
                resp.on_disabled_hover_text(TEST_BLOCKED)
            } else {
                resp.on_hover_text("Open the mic to check your level")
            };
            if resp.clicked() {
                test_clicked = true;
            }
        });
        // The explanation: .78 rem, 1.5 line height, 12 px under the row.
        ui.add_space(12.0);
        let hint = "Used by every call you join. Below the threshold nothing is transmitted, so raise it until the meter stops twitching at silence.";
        let font = egui::FontId::proportional(15.6);
        let lines = kit::wrap_words(ui.painter(), hint, &font, w);
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 23.4 * lines.len() as f32), Sense::hover());
        for (i, l) in lines.iter().enumerate() {
            pa_client_core::emoji::paint_text(ui.painter(), hr.left(), hr.top() + 23.4 * i as f32 + 10.7, l, &font, tok::DIM);
        }
    });
    if s != audio.settings {
        let before = audio.settings.clone();
        if audio.set(s.clone()) {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(e) = engine.as_deref() {
                apply_devices(&e.handle, &before, &s);
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = before;
                if panel.testing && s.mic_id != audio.settings.mic_id {
                    panel.web.stop();
                    panel.web.start(&s.mic_id, s.mic_gain);
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let eng: EngineRef = engine.as_deref();
    #[cfg(target_arch = "wasm32")]
    let eng: EngineRef = None;
    if test_clicked && !level.from_call {
        if panel.testing {
            stop_test(&mut panel, eng);
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            match eng {
                Some(e) => {
                    let chain = e.handle.capture();
                    let gain_before = chain.gain();
                    chain.set_gain(audio.settings.mic_gain);
                    panel.tap = Some(std::sync::Mutex::new(NativeTest {
                        tap: e.handle.mic_tap(pa_audio::LIVEKIT_FRAME),
                        gain_before,
                        buf: Vec::new(),
                    }));
                    panel.testing = true;
                }
                None => panel.failed_until = Some(now + 2.0),
            }
            #[cfg(target_arch = "wasm32")]
            {
                panel.web.start(&audio.settings.mic_id, audio.settings.mic_gain);
                panel.testing = true;
            }
        }
    }
    panels.set(ids::AUDIO, open);
    if panel.testing || level.from_call {
        ctx.request_repaint();
    }
    Ok(())
}

/// The engine follows a device choice (off the UI thread: switching can take a moment).
#[cfg(not(target_arch = "wasm32"))]
pub fn apply_devices(h: &pa_audio::EngineHandle, before: &AudioSettings, after: &AudioSettings) {
    let opt = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    if before.mic_id != after.mic_id {
        let (h, id) = (h.clone(), opt(&after.mic_id));
        std::thread::spawn(move || {
            if let Err(e) = h.set_input(id) {
                bevy::log::warn!("audio: could not switch the microphone: {e}");
            }
        });
    }
    if before.speaker_id != after.speaker_id {
        let (h, id) = (h.clone(), opt(&after.speaker_id));
        std::thread::spawn(move || {
            if let Err(e) = h.set_output(id) {
                bevy::log::warn!("audio: could not switch the speaker: {e}");
            }
        });
    }
}

/// The meter's mapping (`micGraph.ts`): -60 dB is 0, -10 dB is 1, linear in dB between.
pub fn level_from_rms(rms: f32) -> f32 {
    let db = 20.0 * (if rms > 0.0 { rms } else { 1e-7 }).log10();
    ((db + 60.0) / 50.0).clamp(0.0, 1.0)
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! The browser's side of the panel: `enumerateDevices` and a test graph
    //! (`getUserMedia` → gain → analyser), polled per frame.

    use std::cell::RefCell;
    use std::rc::Rc;

    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    use super::DeviceEntry;

    pub fn now() -> f64 {
        js_sys::Date::now() / 1000.0
    }

    #[derive(Default)]
    struct Inner {
        inputs: Vec<DeviceEntry>,
        outputs: Vec<DeviceEntry>,
        graph: Option<Graph>,
        failed: bool,
        /// Bumped by every start/stop, so a late `getUserMedia` answer is dropped.
        generation: u32,
    }

    struct Graph {
        stream: web_sys::MediaStream,
        ctx: web_sys::AudioContext,
        gain: web_sys::GainNode,
        analyser: web_sys::AnalyserNode,
    }

    thread_local! {
        /// The browser's state lives on its one thread; the panel resource only names it.
        static STATE: Rc<RefCell<Inner>> = Rc::new(RefCell::new(Inner::default()));
    }

    /// A handle on the browser state (the panel holds one; it carries no JS object itself, so
    /// the resource stays `Send`).
    #[derive(Default, Clone, Copy)]
    pub struct WebAudio;

    impl WebAudio {
        fn s(&self) -> Rc<RefCell<Inner>> {
            STATE.with(Rc::clone)
        }
    }

    impl WebAudio {
        pub fn refresh(&self) {
            let me = *self;
            spawn_local(async move {
                let Some(md) = web_sys::window().and_then(|w| w.navigator().media_devices().ok()) else {
                    return;
                };
                let Ok(p) = md.enumerate_devices() else { return };
                let Ok(list) = JsFuture::from(p).await else { return };
                let arr: js_sys::Array = list.unchecked_into();
                let (mut ins, mut outs) = (Vec::new(), Vec::new());
                for d in arr.iter() {
                    let d: web_sys::MediaDeviceInfo = d.unchecked_into();
                    let e = DeviceEntry {
                        id: d.device_id(),
                        label: d.label(),
                    };
                    match d.kind() {
                        web_sys::MediaDeviceKind::Audioinput => ins.push(e),
                        web_sys::MediaDeviceKind::Audiooutput => outs.push(e),
                        _ => {}
                    }
                }
                // "default"/"communications" are the browser's own aliases of System default.
                ins.retain(|d| d.id != "default" && d.id != "communications");
                outs.retain(|d| d.id != "default" && d.id != "communications");
                let st = me.s();
                let mut i = st.borrow_mut();
                i.inputs = ins;
                i.outputs = outs;
            });
        }

        pub fn devices(&self) -> (Vec<DeviceEntry>, Vec<DeviceEntry>) {
            let st = self.s();
            let i = st.borrow();
            (i.inputs.clone(), i.outputs.clone())
        }

        pub fn start(&self, mic_id: &str, gain: f32) {
            let me = *self;
            let generation = {
                let st = self.s();
                let mut i = st.borrow_mut();
                i.failed = false;
                i.generation += 1;
                i.generation
            };
            let mic_id = mic_id.to_owned();
            spawn_local(async move {
                let result = open(&mic_id, gain).await;
                let st = me.s();
                let mut i = st.borrow_mut();
                if i.generation != generation {
                    if let Ok(g) = result {
                        close(g);
                    }
                    return;
                }
                match result {
                    Ok(g) => i.graph = Some(g),
                    Err(()) => i.failed = true,
                }
                drop(i);
                // Labels appear only once a permission exists.
                me.refresh();
            });
        }

        pub fn stop(&self) {
            let st = self.s();
            let mut i = st.borrow_mut();
            i.generation += 1;
            if let Some(g) = i.graph.take() {
                close(g);
            }
        }

        pub fn failed(&self) -> bool {
            self.s().borrow().failed
        }

        pub fn set_gain(&self, g: f32) {
            if let Some(gr) = &self.s().borrow().graph {
                gr.gain.gain().set_value(g);
            }
        }

        pub fn level(&self) -> Option<f32> {
            let st = self.s();
            let i = st.borrow();
            let g = i.graph.as_ref()?;
            let mut buf = vec![0f32; g.analyser.fft_size() as usize];
            g.analyser.get_float_time_domain_data(&mut buf);
            let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len().max(1) as f32).sqrt();
            Some(super::level_from_rms(rms))
        }
    }

    async fn open(mic_id: &str, gain: f32) -> Result<Graph, ()> {
        let md = web_sys::window()
            .and_then(|w| w.navigator().media_devices().ok())
            .ok_or(())?;
        let c = web_sys::MediaStreamConstraints::new();
        let audio = js_sys::Object::new();
        if !mic_id.is_empty() {
            let exact = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&exact, &"exact".into(), &mic_id.into());
            let _ = js_sys::Reflect::set(&audio, &"deviceId".into(), &exact);
        }
        let _ = js_sys::Reflect::set(&audio, &"echoCancellation".into(), &true.into());
        let _ = js_sys::Reflect::set(&audio, &"noiseSuppression".into(), &true.into());
        let _ = js_sys::Reflect::set(&audio, &"autoGainControl".into(), &false.into());
        c.set_audio(&audio);
        let p = md.get_user_media_with_constraints(&c).map_err(|_| ())?;
        let stream: web_sys::MediaStream = JsFuture::from(p).await.map_err(|_| ())?.unchecked_into();
        let ctx = web_sys::AudioContext::new().map_err(|_| ())?;
        let src = ctx.create_media_stream_source(&stream).map_err(|_| ())?;
        let g = ctx.create_gain().map_err(|_| ())?;
        g.gain().set_value(gain);
        let analyser = ctx.create_analyser().map_err(|_| ())?;
        analyser.set_fft_size(1024);
        src.connect_with_audio_node(&g).map_err(|_| ())?;
        g.connect_with_audio_node(&analyser).map_err(|_| ())?;
        Ok(Graph {
            stream,
            ctx,
            gain: g,
            analyser,
        })
    }

    fn close(g: Graph) {
        for t in g.stream.get_tracks().iter() {
            let t: web_sys::MediaStreamTrack = t.unchecked_into();
            t.stop();
        }
        let _ = g.ctx.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_mapping() {
        assert_eq!(level_from_rms(0.0), 0.0);
        assert!((level_from_rms(10f32.powf(-35.0 / 20.0)) - 0.5).abs() < 1e-4);
        assert_eq!(level_from_rms(1.0), 1.0);
    }

    #[test]
    fn labels() {
        let d = DeviceEntry {
            id: "x".into(),
            label: String::new(),
        };
        assert_eq!(device_label(&d, 2), "Device 3");
    }
}
