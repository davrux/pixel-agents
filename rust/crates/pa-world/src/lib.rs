//! The world's data model, shared by server and client and free of any engine.
//!
//! This is the Rust counterpart of `shared/src/office`: the zone map as the Node server stores it
//! (`OfficeLayout`, version 3, read unchanged from `pixel.db`), the art catalog built from the Tiled
//! tilesets and the list of pictures a map draws. The grid rules a pawn walks by are the
//! simulation's (`pa-sim`); the client only uses this crate to draw what the server sent.

pub mod catalog;
pub mod commands;
pub mod draw;
pub mod layout;

/// One map cell in world pixels.
pub const TILE: i32 = 16;
/// A ground cell with nothing in it: neither drawn nor walkable.
pub const VOID: i32 = -1;

/// Facing, numbered as the TypeScript engine numbers it (`Direction` in `office/types.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Dir {
    #[default]
    Down = 0,
    Left = 1,
    Right = 2,
    Up = 3,
}

impl Dir {
    pub fn from_u8(v: u8) -> Dir {
        match v {
            1 => Dir::Left,
            2 => Dir::Right,
            3 => Dir::Up,
            _ => Dir::Down,
        }
    }

    /// The direction of one 4-connected step.
    pub fn of_step(dc: i32, dr: i32) -> Dir {
        match (dc, dr) {
            (1, _) => Dir::Right,
            (-1, _) => Dir::Left,
            (_, -1) => Dir::Up,
            _ => Dir::Down,
        }
    }

    /// The row of a character sheet that draws this facing (`sheetRowForDir`): the sheet's rows
    /// are down, up, right, left — not the order of the enum.
    pub fn sheet_row(self) -> u32 {
        match self {
            Dir::Down => 0,
            Dir::Up => 1,
            Dir::Right => 2,
            Dir::Left => 3,
        }
    }
}

/// The pixel centre of a cell (`tileCenter`).
pub fn tile_center(col: i32, row: i32) -> (f32, f32) {
    ((col * TILE + TILE / 2) as f32, (row * TILE + TILE / 2) as f32)
}

/// Deflate a payload for the wire (layout and catalog are a few hundred KB of repetitive JSON).
pub fn pack(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(bytes, 6)
}

/// The inverse of [`pack`], bounded so a hostile peer cannot make us inflate a bomb.
pub fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    const LIMIT: usize = 64 * 1024 * 1024;
    miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, LIMIT).map_err(|e| format!("{e:?}"))
}
