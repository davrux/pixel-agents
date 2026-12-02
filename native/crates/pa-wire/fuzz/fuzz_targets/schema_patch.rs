//! Arbitrary bytes as full states and patches against the real handshake. A frame the decoder
//! drops must leave the state exactly as it was.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pa_wire::SchemaDecoder;
use std::sync::OnceLock;

const HANDSHAKE: &[u8] = include_bytes!("../handshake.bin");
const FIRST_FULL: &[u8] = include_bytes!("../first_full.bin");

/// The decoder after the handshake and the first full state, built once.
fn base() -> &'static SchemaDecoder {
    static BASE: OnceLock<SchemaDecoder> = OnceLock::new();
    BASE.get_or_init(|| {
        let mut d = SchemaDecoder::from_handshake(HANDSHAKE).expect("the recorded handshake decodes");
        d.apply_full(FIRST_FULL).expect("the recorded first state decodes");
        d
    })
}

fuzz_target!(|data: &[u8]| {
    let mut d = base().clone();
    // The first input byte splits the data into a sequence of frames; the low bit says full or patch.
    let mut rest = data;
    while let Some((&head, tail)) = rest.split_first() {
        let n = usize::from(head >> 1).min(tail.len());
        let (frame, next) = tail.split_at(n);
        // (compared as text: a NaN the server sent is never equal to itself)
        let before = format!("{:?}", d.state());
        let dropped = d.dropped_frames();
        let _ = if head & 1 == 1 { d.apply_full(frame) } else { d.apply_patch(frame) };
        if d.dropped_frames() > dropped {
            assert_eq!(format!("{:?}", d.state()), before, "a dropped frame changed the state");
        }
        let _ = d.take_reports();
        rest = next;
    }
});
