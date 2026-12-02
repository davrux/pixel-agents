IETF Opus conformance vectors (RFC 6716 / RFC 8251 `opus_newvectors`): the twelve `testvectorNN.bit`
streams. Each is a sequence of `[u32 BE packet length][u32 BE encoder final range][packet]`.

Source: https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz
(sha256 6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55, fetched 2026-11-27 with
`native/scripts/fetch-opus-vectors.sh`). Only the `.bit` files are kept here (3.5 MB); the reference
decodes (`testvectorNN.dec`, 121 MB) are fetched into `native/target/tools/opus-testvectors` and used
by the test when present.
