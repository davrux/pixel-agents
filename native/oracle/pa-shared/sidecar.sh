#!/usr/bin/env bash
# The Node sidecar of pa-shared's differential tests. Reads JSON requests on stdin, answers on stdout.
#   native/oracle/pa-shared/sidecar.sh
# Normally started by `cargo test -p pa-shared --features oracle --test oracle_diff`
# (or native/oracle/pa-shared/diff.sh). Reads the repo, writes nothing.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/sidecar.mts"
