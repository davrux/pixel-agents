#!/usr/bin/env bash
# Regenerates the pa-matrix-session fixtures that live beside the crate
# (native/crates/pa-matrix-session/tests/fixtures):
#   homeserver_url.json   normaliseHomeserverUrl (session.ts)
#   describe_error.json   MatrixError.from + describeError (types.ts, session.ts)
#   helpers.json          hostFromInput (MatrixUI.ts), hostFromMxid / formatKb / fmtFingerprint /
#                         buildExportFilename / describeImportResult (EncryptionUI.ts)
#   namespace.json        cryptoNamespace / cryptoDbNames (storage.ts) over a stubbed localStorage
#   notify.json           MatrixNotifier scenarios with an injected scheduler (notify.ts)
#   keyfile.json          encryptKeyFile / decryptKeyFile (keyfile.ts): files and error kinds
#   decrypt_errors.json   decryptErrorFor over every failure code (crypto.ts)
#   wire_login.json       the requests discoverHomeserver / probeLoginFlows / loginWithPassword send,
#                         recorded by a local HTTP server (session.ts runs unmodified)
# Every module is IMPORTED or sliced from the TypeScript original and executed as written. Needs no
# server and no network beyond loopback. Writes only under native/.
#   native/oracle/pa-matrix-session/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen.mts"
