//! Furniture rebuild from layout + `furnitureOn`, and the television targets (SCENE-13, SCENE-14).
//!
//! Furniture does not travel per patch: the map carries it, the client animates it, and only
//! ON/OFF is synced. The scene rebuilds its placement list when the layout, the catalog or
//! `furnitureOn` changes, and only while the catalog is non-empty (the catalog and the layout
//! come over two independent channels with no ordering between them).

use crate::Scene;
use crate::view::TvTarget;
use pa_media::tv::{
    TvScreenRect, parse_tv_screen_rect, parse_tv_screen_rect_nums, tv_screen_key,
    tv_screen_world_rect,
};
use pa_shared::js;
use pa_shared::layout::resolvers::effective_action;
use pa_shared::layout::{Action, PlacedFurniture, entry_for, rebuild_furniture};
use serde_json::Value;

impl Scene {
    /// `rebuildFurniture()`: `false` while there is nothing to rebuild from (no catalog yet), so
    /// the caller keeps its dirty flag and tries again.
    pub(crate) fn rebuild_furniture(&mut self) -> bool {
        let (Some(catalog), Some(layout)) = (&self.view.catalog, &self.view.layout) else {
            return false;
        };
        let Some(build) = rebuild_furniture(layout, catalog, &self.furniture_on) else {
            return false;
        };
        self.view.placements = build.placements;
        self.view.furniture = build.instances;
        true
    }

    /// `hasAnimatedFurniture()`: an animated piece is motion on screen whose clock is local, so
    /// nothing else would keep the loop awake for it.
    pub(crate) fn has_animated_furniture(&self) -> bool {
        let Some(catalog) = &self.view.catalog else {
            return false;
        };
        self.view
            .furniture
            .iter()
            .any(|i| catalog.has_animation(&i.sprite_id))
    }

    /// `tvTargets()`: where each television's glass is in the world, from the map: the same
    /// placements the furniture is drawn from, so the picture moves with the piece when a map is
    /// pushed. A turned television shows nothing; a mirrored one mirrors the RECT but not the
    /// picture.
    pub(crate) fn tv_targets(&self) -> Vec<TvTarget> {
        let Some(catalog) = &self.view.catalog else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for f in &self.view.placements {
            let Some(entry) = entry_for(catalog, f) else {
                continue;
            };
            let action = effective_action(f, catalog.get(&f.id));
            if action.map(|a| a.kind.as_str()) != Some("tvScreen") || turned(f) {
                continue;
            }
            let art = catalog.get(&f.id);
            let art_w = art.map_or(entry.width, |a| a.width);
            let art_h = art.map_or(entry.height, |a| a.height);
            let mut rect = action.and_then(screen_rect);
            if let Some(r) = rect.as_mut() {
                if f.flipped_horizontally == Some(true) {
                    r.x = art_w - r.x - r.w;
                }
                if f.flipped_vertically == Some(true) {
                    r.y = art_h - r.y - r.h;
                }
            }
            let x = f64::from(f.col) * 16.0;
            let y = f64::from(f.row) * 16.0;
            let depth = self
                .view
                .furniture
                .iter()
                .find(|i| i.x == x && i.y == y && i.sprite_id == f.id)
                .map_or(y + entry.height, |i| i.z_y);
            let (gx, gy, gw, gh) =
                tv_screen_world_rect(x, y, entry.width, entry.height, art_w, art_h, rect.as_ref());
            out.push(TvTarget {
                key: tv_screen_key(f.col, f.row),
                x: gx,
                y: gy,
                w: gw,
                h: gh,
                depth,
            });
        }
        out
    }

    /// Recomputes the targets and hands each picture its glass (`tvLayer.set`).
    pub(crate) fn refresh_tvs(&mut self) {
        let targets = self.tv_targets();
        for tv in &mut self.view.tvs {
            tv.target = targets.iter().find(|t| t.key == tv.key).cloned();
        }
        self.view.tv_targets = targets;
    }
}

/// `f.angle` is truthy: a turned piece (any non-zero angle).
fn turned(f: &PlacedFurniture) -> bool {
    f.angle.is_some_and(js::num_truthy)
}

/// The glass of a `tvScreen` action: `screen` as `{x, y, w, h}` (the layout form) or as the
/// `"x,y,w,h"` string of the tile property.
fn screen_rect(a: &Action) -> Option<TvScreenRect> {
    match a.rest.get("screen")? {
        Value::String(s) => parse_tv_screen_rect(s),
        Value::Object(o) => {
            let n = |k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
            parse_tv_screen_rect_nums(n("x"), n("y"), n("w"), n("h"))
        }
        _ => None,
    }
}
