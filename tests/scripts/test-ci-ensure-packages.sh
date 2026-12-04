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
    build-essential) [[ "${METAPACKAGE_MISSING:-}" != yes ]] || exit 1; printf installed ;;
    libc6-dev) [[ "${LIBC_DEV_MISSING:-}" != yes ]] || exit 1; printf installed ;;
    absent) exit 1 ;;
    partial) printf unpacked ;;
    *) printf installed ;;
esac
STUB
cat > "$work/sudo" <<'STUB'
#!/usr/bin/env bash
set -eu
echo "$*" >> "$CALLS"
[[ "$2 $3" == '-o Acquire::Retries=3' ]] || exit 99
case "$4" in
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
    bash "$repo/scripts/ci-ensure-packages.sh" "$@" 2>"$work/stderr" || actual_status=$?
    if [[ "$actual_status" != "$expected_status" || "$(cat "$CALLS")" != "$expected_calls" ]]; then
        printf 'FAIL  package setup for %s returned %s and ran:\n' "$*" "$actual_status" >&2
        cat "$CALLS" "$work/stderr" >&2
        exit 1
    fi
}

export RUNNER_OS=Linux
for runner in github-hosted self-hosted; do
    RUNNER_ENVIRONMENT="$runner" check 0 $'query perl\nquery build-essential' perl build-essential
    RUNNER_ENVIRONMENT="$runner" check 0 \
        $'query perl\nquery absent\nquery ripgrep\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' \
        perl absent ripgrep
done
toolchain_queries=$'query build-essential\nquery gcc\nquery g++\nquery make\nquery libc6-dev'
RUNNER_ENVIRONMENT=github-hosted METAPACKAGE_MISSING=yes check 0 "$toolchain_queries" build-essential
RUNNER_ENVIRONMENT=self-hosted METAPACKAGE_MISSING=yes LIBC_DEV_MISSING=yes check 0 \
    "$toolchain_queries"$'\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends build-essential' build-essential
check 0 $'query absent\nquery partial\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent partial' \
    absent partial
# A source that cannot be reached fails the update, not the job.
UPDATE_RESULT=100 check 0 $'query absent\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' absent
UPDATE_RESULT=100 INSTALL_RESULT=43 check 43 $'query absent\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' absent
INSTALL_RESULT=43 check 43 $'query partial\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends partial' partial
echo "ci packages: 10 cases passed"
