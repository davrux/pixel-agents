# IPC fixtures (the pa-arcade ↔ pixel-webhost contract)

One JSON document per message, compact, exactly as `serde_json::to_vec` writes it. Files starting
with `host-` are `HostMsg` (main process → helper), `helper-` are `HelperMsg`. On the wire each is
framed as `[u32 little-endian length][JSON bytes]`, at most 16 MiB.

Both crates decode every file and re-encode it byte-identically in their tests
(`pa-webhost/src/ipc.rs`, `pa-arcade/src/lib.rs`). There is no Cargo dependency between them
(ARCHITECTURE.md A2): changing a message means changing both copies and these files together.
Object keys inside `launch` are sorted, which is how `serde_json::Value` (BTreeMap) re-encodes them.
