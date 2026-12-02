//! Exit codes of `--smoke` (PLAN.md "Headless smoke mode").

/// Success.
pub const OK: u8 = 0;
/// Bad command line.
pub const USAGE: u8 = 1;
/// A decode error or decode report.
pub const DECODE: u8 = 2;
/// Refused join or failed authentication.
pub const JOIN: u8 = 3;
/// Render failure.
pub const RENDER: u8 = 4;
/// The loading phase never finished.
pub const LOADING: u8 = 5;
