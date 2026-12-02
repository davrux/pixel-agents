//! Work-status time formatting (SHAREDLOGIC-05). TS: `timetracking.ts`.

use crate::js;

/// `formatWorkedTime(ms)`: `mins = max(0, floor(ms / 60000))` then `"{floor(mins/60)}:{pad2(mins % 60)}"`.
/// Hours are neither padded nor capped (`125:00` is legal). Non-finite input prints as the TS
/// does (`NaN:NaN`, `Infinity:NaN`).
pub fn format_worked_time(ms: f64) -> String {
    let mins = js::max(0.0, (ms / 60_000.0).floor());
    format!(
        "{}:{}",
        js::number_to_string((mins / 60.0).floor()),
        js::pad2(mins % 60.0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worked_time() {
        assert_eq!(format_worked_time(0.0), "0:00");
        assert_eq!(format_worked_time(60_000.0), "0:01");
        assert_eq!(format_worked_time(3_600_000.0), "1:00");
        assert_eq!(format_worked_time(1_000_000_000_000.0), "277777:46");
        assert_eq!(format_worked_time(-1.0), "0:00");
        assert_eq!(format_worked_time(f64::NAN), "NaN:NaN");
        assert_eq!(format_worked_time(f64::INFINITY), "Infinity:NaN");
        assert_eq!(format_worked_time(f64::NEG_INFINITY), "0:00");
    }
}
