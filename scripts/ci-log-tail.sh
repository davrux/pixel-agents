#!/usr/bin/env bash
# Turn the important part of a build log into GitHub Actions error annotations.
#
# Usage: scripts/ci-log-tail.sh <log> <title> [tail-lines]
#
#   scripts/ci-log-tail.sh rust/target/package/build.log "package (linux)"
#   scripts/ci-log-tail.sh build.log "clippy" 120
#
# Why: this repository's CI logs cannot be read from outside (no token); what IS public is a run's
# jobs/steps and each check run's annotations. So a failing step's log is re-emitted as
# `::error title=<title>::…` lines, which GitHub turns into annotations. What goes in, in order:
#
#   1. the FIRST error with context — the first line matching `error[E…]`, `error:`, a linker
#      failure (`undefined reference`, `ld: `, `LINK : fatal`, `collect2`), `panicked at`, `FAIL`,
#      `fatal:` — from 3 lines before it to 40 after;
#   2. the last <tail-lines> lines (default 80) — where cargo summarises and a script says what
#      it was doing when it stopped.
#
# GitHub keeps at most 10 annotations per step and truncates long ones, so the text is cut into
# chunks under 4 KB and at most 10 are printed (the first error first; the tail fills the rest,
# keeping its END when it must drop something). Newlines are encoded as %0A, `%` as %25 and CR
# as %0D, which is the workflow-command escaping. Prints nothing and exits 0 if the log is missing.
set -euo pipefail
log="${1:?usage: ci-log-tail.sh <log> <title> [tail-lines]}"
title="${2:?usage: ci-log-tail.sh <log> <title> [tail-lines]}"
tail_n="${3:-80}"
[ -f "$log" ] || { echo "ci-log-tail: no log at $log" >&2; exit 0; }

MAX_CHUNK=3800   # bytes of payload per annotation, before escaping grows it a little
MAX_ANN=10

# A title is a property: `,` `:` and newlines end it, so they are replaced.
title="$(printf '%s' "$title" | tr ',:\r\n' ';;  ')"

pattern='error\[E[0-9]+\]|^error(:| )|[^a-z]error: |undefined reference|undefined symbol|ld: |ld\.lld: |LINK : fatal|collect2|fatal error|panicked at|^FAIL|fatal: |Error: '
first="$(grep -n -m1 -E "$pattern" "$log" | cut -d: -f1 || true)"
total="$(wc -l < "$log" | tr -d ' ')"

section() { # <from> <to> : lines of the log, inclusive, control characters other than tab dropped
  sed -n "${1},${2}p" "$log" | sed 's/\x1b\[[0-9;]*[A-Za-z]//g' | tr -d '\000-\010\013\014\016-\037'
}

chunks=()
add_chunks() { # <label> <text> : append the text in MAX_CHUNK pieces cut at line ends
  local label="$1" text="$2" cur="" line
  while IFS= read -r line || [ -n "$line" ]; do
    line="${line:0:600}"
    if [ $(( ${#cur} + ${#line} + 1 )) -gt "$MAX_CHUNK" ] && [ -n "$cur" ]; then
      chunks+=("$label"$'\n'"$cur"); cur=""
    fi
    cur+="$line"$'\n'
  done <<< "$text"
  [ -n "$cur" ] && chunks+=("$label"$'\n'"$cur")
  return 0
}

tail_from=$(( total > tail_n ? total - tail_n + 1 : 1 ))
if [ -n "$first" ]; then
  from=$(( first > 3 ? first - 3 : 1 )); to=$(( first + 40 ))
  # Overlapping with the tail: one section from the error to the end is enough.
  if [ "$to" -ge "$tail_from" ]; then
    add_chunks "[$title] from the first error (line $first of $total):" "$(section "$from" "$total")"
    first_done=1
  else
    add_chunks "[$title] first error (line $first of $total):" "$(section "$from" "$to")"
    first_done=0
  fi
else
  first_done=0
fi
n_first=${#chunks[@]}
if [ "${first_done:-0}" = 0 ]; then
  tail_chunks_start=${#chunks[@]}
  add_chunks "[$title] end of the log (lines $tail_from-$total):" "$(section "$tail_from" "$total")"
  # Over the limit: keep the first error's chunks and the END of the tail.
  if [ "${#chunks[@]}" -gt "$MAX_ANN" ]; then
    keep_first=$(( n_first < MAX_ANN - 1 ? n_first : MAX_ANN - 1 ))
    room=$(( MAX_ANN - keep_first ))
    tail_part=("${chunks[@]:$tail_chunks_start}")
    chunks=("${chunks[@]:0:$keep_first}" "${tail_part[@]: -$room}")
  fi
elif [ "${#chunks[@]}" -gt "$MAX_ANN" ]; then
  # One long section: its beginning (the error) and its end (where it stopped).
  chunks=("${chunks[@]:0:5}" "${chunks[@]: -5}")
fi

[ "${#chunks[@]}" -gt 0 ] || exit 0
for c in "${chunks[@]}"; do
  esc="${c//'%'/%25}"
  esc="${esc//$'\r'/%0D}"
  esc="${esc//$'\n'/%0A}"
  printf '::error title=%s::%s\n' "$title" "$esc"
done
