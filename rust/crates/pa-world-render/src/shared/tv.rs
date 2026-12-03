//! The frame clock of `client/src/render/tvScreens.ts`; the limits, grid and rects of
//! `shared/src/office/tvScreen.ts` are `pa-sim`'s, re-exported.

pub use pa_sim::tv_screen::*;

/// The frame shown `elapsed_ms` after a picture started (`TvScreenLayer.update`): delays walked
/// in order, wrapped at their sum; a single frame or a zero total never animates.
pub fn tv_frame_at(delays: &[u32], elapsed_ms: f64) -> usize {
    let total: u64 = delays.iter().map(|d| *d as u64).sum();
    if delays.len() < 2 || total == 0 {
        return 0;
    }
    let mut t = elapsed_ms.max(0.0) as u64 % total;
    let mut f = 0;
    while f < delays.len() - 1 && t >= delays[f] as u64 {
        t -= delays[f] as u64;
        f += 1;
    }
    f
}

/// When the frame shown at `elapsed_ms` ends, in ms from `elapsed_ms` — the pace's next wake.
pub fn tv_frame_remaining(delays: &[u32], elapsed_ms: f64) -> Option<f64> {
    let total: u64 = delays.iter().map(|d| *d as u64).sum();
    if delays.len() < 2 || total == 0 {
        return None;
    }
    let mut t = elapsed_ms.max(0.0) as u64 % total;
    for d in delays {
        if t < *d as u64 {
            return Some((*d as u64 - t) as f64);
        }
        t -= *d as u64;
    }
    Some(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_delays() {
        let d = [100, 50, 2000];
        assert_eq!(tv_frame_at(&d, 0.0), 0);
        assert_eq!(tv_frame_at(&d, 99.0), 0);
        assert_eq!(tv_frame_at(&d, 100.0), 1);
        assert_eq!(tv_frame_at(&d, 150.0), 2);
        assert_eq!(tv_frame_at(&d, 2150.0), 0);
        assert_eq!(tv_frame_at(&[100], 5000.0), 0);
        assert_eq!(tv_grid(128, 96, 48), (16, 3, 2048, 288));
        assert_eq!(tv_frame_delay(10.0), 100);
        assert_eq!(tv_frame_delay(10001.0), 10000);
        assert_eq!(tv_frame_remaining(&d, 120.0), Some(30.0));
    }
}
