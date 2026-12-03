//! The session tests of `native/crates/pa-matrix-session/tests`, one binary (each test file of
//! the native crate is a module here; `views.rs` tested the egui views and is not ported).
#![allow(missing_docs)]
#![recursion_limit = "256"]

mod common;
mod e2ee;
mod fakehs;
mod keyfile_interop;
mod live;
mod lock_process;
mod outbound;
mod pure;
mod s5_gate;
mod service;
mod session;
mod store_config;
mod wire;
