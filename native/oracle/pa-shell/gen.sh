#!/usr/bin/env bash
# Regenerates the pa-shell fixtures that live beside the crate (native/crates/pa-shell/tests/fixtures):
#   statuses.json      F-01 statusFromEntry, F-02 bookingForAction (desktop/src/timetracking/protocol.ts)
#   dates.json         F-04 offsetTimestamp / zonedTimestamp / localDay in several zones and across DST, and
#                      Date.parse of the strings the API sends (client.ts, run under TZ=<zone>)
#   requests.json      F-05/F-06/F-07 every client.ts function against a stubbed fetch: the exact request
#                      (method, URL with its query, headers, body) and what the parser makes of the answer
#   snapshots.json     F-08 refreshStatus's derivation, from the real service.ts, in several zones
#   scenarios.json     T-01 request transcripts and results of the real service.ts (login, refresh, 401 retry,
#                      403, empty, malformed, every booking, setSettings, disconnect, getStatus cache)
#   config_merge.json  F-12 readConfig / writeConfig / mergeConfig of desktop/src/main.ts, as bytes
# service.ts and settings.ts import `electron`; a Node ESM hook (electron-loader.mjs) gives them a stub, so the
# bytes that run are the original's. Every function not exported is sliced out of its file and executed as
# written (native/tools/lib/extract.mts). Needs no server and no network. Writes only under native/.
#   native/oracle/pa-shell/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx --import "$HERE/preload.mjs" "$HERE/gen.mts"
