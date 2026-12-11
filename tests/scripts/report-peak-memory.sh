#!/usr/bin/env bash
# scripts/report-peak-memory.sh runs as the last step of every job, the macOS
# and Windows ones included, where there is no /proc/self/cgroup to read and
# no `du -b`. There it reports the figures as unknown and passes: a report
# that fails would turn a green job red over a number it could not read.
#
# The script is run from a copy whose /proc paths name files that do not
# exist, and with a `du` that refuses `-b` as macOS's does.
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fails=0
fail() { echo "not ok $*" >&2; fails=$(( fails + 1 )); }

mkdir -p "$REPO/tmp"
sandbox="$(mktemp -d "$REPO/tmp/report-peak-memory.XXXXXX")" || { echo "report-peak-memory: no sandbox" >&2; exit 1; }
trap 'rm -rf "$sandbox"' EXIT

sed -e "s#/proc/self/cgroup#$sandbox/absent/cgroup#" \
    -e "s#/proc/self/mountinfo#$sandbox/absent/mountinfo#" \
    "$REPO/scripts/report-peak-memory.sh" >"$sandbox/report.sh"
grep -q '/proc/self/' "$sandbox/report.sh" && fail "the copy still reads /proc/self: the test no longer covers the script"

mkdir "$sandbox/bin" "$sandbox/ws"
printf '#!/bin/sh\necho "du: illegal option -- b" >&2\nexit 1\n' >"$sandbox/bin/du"
chmod +x "$sandbox/bin/du"

run() { # PATH prefix
    GITHUB_JOB=oracle-macos GITHUB_STEP_SUMMARY="$sandbox/summary" GITHUB_WORKSPACE="$sandbox/ws" \
        PATH="$1$PATH" bash "$sandbox/report.sh" 2>&1
}

# No cgroup files at all: the peak and the workspace are unknown, and it passes.
out="$(run "")"; status=$?
[ "$status" -eq 0 ] || fail "no cgroup: status $status, not 0: $out"
case "$out" in
*"oracle-macos: cgroup peak memory unknown; read 0 bytes; wrote 0 bytes; workspace "*) ;;
*) fail "no cgroup: expected an unknown peak, got: $out" ;;
esac

# And a du that has no -b: the workspace is unknown, and it still passes.
out="$(run "$sandbox/bin:")"; status=$?
[ "$status" -eq 0 ] || fail "du without -b: status $status, not 0: $out"
case "$out" in
*"workspace unknown bytes"*) ;;
*) fail "du without -b: expected an unknown workspace, got: $out" ;;
esac

[ "$fails" -eq 0 ] || { echo "$fails failed" >&2; exit 1; }
echo "report-peak-memory: all checks passed"
