//! `race/kartArt.ts`: which car a kart looks like. Presentation, but a shared DECISION — every
//! viewer must agree, so the index is synced.

/// `VehicleArt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleArt {
    /// Served as `/art/vehicle/<id>` and the sheet-store key.
    pub id: &'static str,
    /// Game-scale size in pixels.
    pub w: u32,
    pub h: u32,
}

const W: u32 = 40;
const H: u32 = 32;

/// `VEHICLE_ART`.
pub const VEHICLE_ART: [VehicleArt; 8] = [
    VehicleArt {
        id: "car-red",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-blue",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-yellow",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-green",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-orange",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-violet",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-cyan",
        w: W,
        h: H,
    },
    VehicleArt {
        id: "car-pink",
        w: W,
        h: H,
    },
];

/// `vehicleArt`: anything this build does not know is the first car, never nothing.
pub fn vehicle_art(index: i64) -> &'static VehicleArt {
    usize::try_from(index)
        .ok()
        .and_then(|i| VEHICLE_ART.get(i))
        .unwrap_or(&VEHICLE_ART[0])
}
