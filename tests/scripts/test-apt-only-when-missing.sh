#!/usr/bin/env bash
#
# test-apt-only-when-missing.sh -- A JOB ASKS APT FOR THE C COMPILER ONLY WHEN IT IS NOT THERE.
#
# The self-hosted runner image has build-essential. Refreshing the package
# index to find that out fetches about 34 MB and writes it to the runner's
# disk, in every job. So an apt-get line that installs build-essential comes
# after a `command -v` test, on that line.
#
# One line when every check passes, for test:scripts' output budget.
#
#   bash tests/scripts/test-apt-only-when-missing.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fails=0
work="$(mktemp -d "${TMPDIR:-/tmp}/apt-guard.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# unguarded FILE... -> prints each line that refreshes apt for build-essential
# without testing for the compiler first; succeeds when there is none.
unguarded() {
    ! grep -nE 'apt-get update.*apt-get install -y build-essential( curl jq)?(; })?$' "$@" | grep -v 'command -v c++'
}
check() { # check LABEL accept|refuse LINE
    local got=refuse
    printf '%s\n' "$3" >"$work/w.yml"
    unguarded "$work/w.yml" >/dev/null && got=accept
    [ "$got" = "$2" ] || { echo "not ok $1: wanted $2, got $got" >&2; fails=$(( fails + 1 )); }
}

unguarded "$REPO"/.github/workflows/*.yml >&2 || { echo "not ok apt is refreshed for a compiler that may be there" >&2; fails=$(( fails + 1 )); }
check "no test first" refuse 'run: sudo apt-get update && sudo apt-get install -y build-essential'
check "a test first" accept 'run: command -v c++ >/dev/null || { sudo apt-get update && sudo apt-get install -y build-essential; }'

[ "$fails" -eq 0 ] && echo "test-apt-only-when-missing.sh: all checks passed"
