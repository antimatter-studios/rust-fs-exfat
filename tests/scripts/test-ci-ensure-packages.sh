#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export PATH="$work:$PATH" CALLS="$work/calls"

cat > "$work/dpkg-query" <<'STUB'
#!/usr/bin/env bash
set -eu
[[ "$1" == -W && "$2" == '-f=${db:Status-Status}' ]] || exit 99
echo "query $3" >> "$CALLS"
case "$3" in
    absent) exit 1 ;;
    partial) printf unpacked ;;
    *) printf installed ;;
esac
STUB
cat > "$work/sudo" <<'STUB'
#!/usr/bin/env bash
set -eu
echo "$*" >> "$CALLS"
case "$2" in
    update) exit "${UPDATE_RESULT:-0}" ;;
    install) exit "${INSTALL_RESULT:-0}" ;;
    *) exit 99 ;;
esac
STUB
chmod +x "$work/dpkg-query" "$work/sudo"

check() {
    local expected_status="$1" expected_calls="$2" actual_status=0
    shift 2
    : > "$CALLS"
    bash "$repo/scripts/ci-ensure-packages.sh" "$@" || actual_status=$?
    if [[ "$actual_status" != "$expected_status" || "$(cat "$CALLS")" != "$expected_calls" ]]; then
        printf 'FAIL  package setup for %s returned %s and ran:\n' "$*" "$actual_status" >&2
        cat "$CALLS" >&2
        exit 1
    fi
}

export RUNNER_OS=Linux
for runner in github-hosted self-hosted; do
    RUNNER_ENVIRONMENT="$runner" check 0 $'query perl\nquery build-essential' perl build-essential
    RUNNER_ENVIRONMENT="$runner" check 0 \
        $'query perl\nquery absent\nquery ripgrep\napt-get update\napt-get install -y --no-install-recommends absent' \
        perl absent ripgrep
done
check 0 $'query absent\nquery partial\napt-get update\napt-get install -y --no-install-recommends absent partial' \
    absent partial
UPDATE_RESULT=42 check 42 $'query absent\napt-get update' absent
INSTALL_RESULT=43 check 43 $'query partial\napt-get update\napt-get install -y --no-install-recommends partial' partial
echo "ci packages: 7 cases passed"
