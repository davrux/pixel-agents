//! Furniture (`PhaserRenderer.syncFurniture`, RENDER-22..24).
//!
//! The scene already holds the instances in stack order with the ON variants applied
//! ([`pa_scene::SceneView::furniture`]); here each becomes one sprite: its size, its angle (a
//! turned piece is drawn at the ART size rotated inside the box it occupies), flips and opacity.
//! The animation frame is presentation timing (invariant 2): it is chosen per build from the
//! wall clock by [`pa_shared::layout::animation_frame_at`], identical for every piece of a group.

use pa_render::{Sprite, SpriteKind};
use pa_shared::layout::{animation_frame_at, animation_next_change_ms};

use crate::geom::Draw;
use crate::statics::{Art, resolve_art};
use crate::{DrawBuilder, Frame, Hints};

impl DrawBuilder {
    /// Appends one sprite per furniture instance to `out`.
    pub(crate) fn build_furniture(&mut self, f: &Frame, out: &mut Vec<Sprite>, hints: &mut Hints) {
        let catalog = f.scene.catalog.as_ref();
        // The world rectangle the camera shows (`worldView`): an animated piece outside it changes
        // no pixel, so its next frame is not a reason to wake the loop (the application's
        // `still world: 0 frames` budget; DEV-APP-6). The frame is still chosen and drawn.
        let z = f.cam.zoom.max(1e-6);
        let (vw, vh) = (f64::from(f.cam.width) / z, f64::from(f.cam.height) / z);
        let (vx, vy) = (
            f.cam.scroll_x + f64::from(f.cam.width) / 2.0 - vw / 2.0,
            f.cam.scroll_y + f64::from(f.cam.height) / 2.0 - vh / 2.0,
        );
        for (i, inst) in f.scene.furniture.iter().enumerate() {
            // RENDER-23: the frame an animated piece shows now.
            let mut shown: &str = &inst.sprite_id;
            if let Some(cat) = catalog
                && let Some(id) = animation_frame_at(cat, &inst.sprite_id, f.wall_ms)
            {
                shown = id;
                let visible = inst.x < vx + vw
                    && inst.x + inst.width > vx
                    && inst.y < vy + vh
                    && inst.y + inst.height > vy;
                if visible
                    && let Some(ms) = animation_next_change_ms(cat, &inst.sprite_id, f.wall_ms)
                {
                    hints.after(ms);
                }
            }
            let frame = match self.furniture_frames.get(shown) {
                Some(fr) => *fr,
                None => match resolve_art(f.art, shown) {
                    Art::Frame(fr) => {
                        self.furniture_frames.insert(shown.to_owned(), fr);
                        fr
                    }
                    // The placeholder is stretched to the piece's box like any other picture.
                    Art::Placeholder(fr) => fr,
                    // Art in flight draws nothing (DEV-07).
                    Art::Nothing => continue,
                },
            };
            let angle = inst.angle.unwrap_or(0.0);
            let turned = angle != 0.0;
            let (w, h) = if turned {
                (
                    inst.art_width.unwrap_or(inst.width),
                    inst.art_height.unwrap_or(inst.height),
                )
            } else {
                (inst.width, inst.height)
            };
            let mut d = Draw::frame(
                &frame,
                (inst.x, inst.y),
                inst.z_y,
                SpriteKind::Furniture,
                i as u64,
            )
            .size(w, h)
            .flips(inst.mirrored, inst.flipped_vertically)
            .alpha(inst.opacity.unwrap_or(1.0));
            if turned {
                d = d.origin(0.5, 0.5).rot(angle);
                d.pos = (inst.x + inst.width / 2.0, inst.y + inst.height / 2.0);
            }
            out.push(d.build());
        }
    }
}
