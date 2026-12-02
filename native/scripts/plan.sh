#!/usr/bin/env sh
# Check the work-package plan and regenerate native/docs/PLAN.md from ARCHITECTURE.md §11.
#   native/scripts/plan.sh          check, then write PLAN.md, target/plan.json and the §11 table
#   native/scripts/plan.sh --check  check only: every spec feature ID owned exactly once, waves valid
set -eu
exec node "$(dirname "$0")/plan.mjs" "$@"
