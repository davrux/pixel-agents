#!/usr/bin/env bash
# Differential property tests of pa-shared against the TypeScript original (10 000 random cases per
# function). Starts one Node sidecar per test binary; needs no server.
#   native/oracle/pa-shared/diff.sh            # 10 000 cases each
#   PROPTEST_CASES=500 native/oracle/pa-shared/diff.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$HERE/../.."
exec cargo test -p pa-shared --features oracle --test oracle_diff -- --nocapture
