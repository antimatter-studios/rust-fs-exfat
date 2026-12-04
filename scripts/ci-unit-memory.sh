#!/usr/bin/env bash
# Report the phase's largest process and cgroup high-water mark (#269).
set -euo pipefail

status=0
/usr/bin/time -f 'Maximum resident set size (KiB): %M' "$@" || status=$?
if [ -r /sys/fs/cgroup/memory.peak ]; then
    echo "cgroup memory.peak after $* (bytes, cumulative): $(cat /sys/fs/cgroup/memory.peak)"
fi
exit "$status"
