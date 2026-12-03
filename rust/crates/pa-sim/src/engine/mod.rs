//! `shared/src/office/engine`: the simulation. (`gameLoop.ts` is the browser's
//! requestAnimationFrame driver and has no server counterpart: the server ticks `update`.)

pub mod characters;
pub mod entity;
pub mod matrix_effect;
pub mod office_state;
pub mod pets;
pub mod talking_objects;
