//! OfficeScene without drawing and without chrome (wave 3): room-message dispatch, identity and
//! settings adoption, zone selection and restart intents, state mirrors (characters, pets, karts,
//! furniture, televisions, slicks), the input model and click resolution, kiosks, hit tests, the
//! race model and chime triggers. It emits [`SceneIntent`]s and exposes a read-only [`SceneView`].
//!
//! The scene decides nothing about gameplay: it mirrors server state and forwards input. It is
//! pure: no I/O, no window, no clock of its own (the host sets one), no GPU. Everything it wants
//! done comes back as an intent for pa-app to execute.
//!
//! ## Using it
//!
//! ```text
//! let mut scene = Scene::new(&zone);
//! // events from pa-net, in arrival order; the host also wakes pa_motion::frame::Loop for each:
//! scene.set_now_ms(now);
//! let intents = scene.on_state(decoder.state(), &events);   // also on_message(msg), on_input(ev)
//! // frames: the Scene is pa_motion's `Hooks`, so Loop::run(wall_ms, &mut scene) runs the update
//! // order and the idle gate; intents raised inside a frame are drained with take_intents().
//! ```
//!
//! The scene OWNS the camera ([`SceneView::camera`]): the wheel and a drag move it in
//! [`Scene::on_input`], the frame update follows with it, and the renderer reads it.
//!
//! Chimes match an agent to the viewer by ACCOUNT id (DEV-26); a sprint's Stage percentage is
//! the real one (DEV-25); a horizontal-only wheel event does not zoom (DEV-24); silencing the
//! race forgets the previous kart position (DEV-SCENE-1).

mod calls;
mod dispatch;
mod frame;
mod furniture;
mod input;
mod intent;
mod ordered;
mod overlay;
mod race;
mod scene;
mod view;
mod zone;

pub use calls::{CallState, ConfRecord, Member};
pub use input::{CLICK_DRIFT_PX, DOUBLE_CLICK_MS, InputState, KART_BOARD_REACH_TILES};
pub use intent::{
    CallIntent, CallKind, ChatEvent, DialogRequest, FocusState, InputEvent, Mods, SceneIntent,
    SoundCue,
};
pub use ordered::Ordered;
pub use overlay::{KART_PROMPT_TEXT, character_label};
pub use race::{KART_TOP_SPEED, RaceAction, RaceSoundState};
pub use scene::{Scene, SceneConfig};
pub use view::{
    BubbleAnchor, BubblePlaced, BubbleView, CharacterView, KartPrompt, KartView, LoadFlags,
    NameLabel, Overlays, PetView, PortalPicker, RaceModel, RaceOwn, RaceSetupModel, SceneView,
    Tooltip, TvTarget, TvView,
};
pub use zone::{JoinFailure, ZoneChoice, select_zone};
