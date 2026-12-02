//! Any bytes as a server frame, then as a ROOM_DATA message, then through the msgpack codec.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pa_wire::{Frame, ServerMsg};

fuzz_target!(|data: &[u8]| {
    if let Ok(Frame::RoomData { ty, payload }) = Frame::parse(data) {
        let _ = ServerMsg::decode(&ty, payload.as_ref());
        if let Some(p) = payload {
            let _ = pa_wire::to_json(&p);
            let _ = pa_wire::unpack(&pa_wire::pack(&p));
        }
    }
    let _ = pa_wire::unpack(data);
});
