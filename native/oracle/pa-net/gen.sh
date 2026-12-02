#!/usr/bin/env bash
# Regenerates the pa-net fixtures that live beside the crate (native/crates/pa-net/tests/fixtures):
#   login_id.json         normalizeLoginId (client signin.ts and server userStore.ts: the same function)
#   server_origin.json    normalizeServerOrigin (connection.ts)
#   join_url.json         serverFetch's path join and room.ts's endpoint()
#   auth_error_class.json isAuthError / isForbiddenError / isZoneLockedError (room.ts)
#   trusted_certs_load.json  loadTrustedCerts (desktop/src/certTrust.ts), through its own text
#   cert_fingerprint.json a PEM and the fingerprint Node's X509Certificate computes for it
# Every function is sliced out of its TypeScript file and executed as written (native/tools/lib/extract.mts),
# so "ported exactly" is testable and regenerating after a change is one command. Needs no server and no
# network; `openssl` only when the fixed certificate is missing. Writes only under native/.
#   native/oracle/pa-net/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen.mts"
