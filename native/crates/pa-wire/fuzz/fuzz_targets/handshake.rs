//! Arbitrary bytes as a reflection handshake; a decoder that comes out of it must take frames.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pa_wire::SchemaDecoder;

fuzz_target!(|data: &[u8]| {
    if let Ok(mut d) = SchemaDecoder::from_handshake(data) {
        let _ = d.apply_full(data);
        let _ = d.apply_patch(data);
        let _ = d.type_table_json();
    }
});
