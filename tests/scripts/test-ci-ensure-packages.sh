#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FAILED=""

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Keep workflow installs on the same path as script callers.
reaches_apt_directly() {
    grep -nE 'apt-get .*\b(update|install)\b' "$1"/*.yml
}
# The script installs as the caller it was given and never elevates on its
# own, so a workflow that calls it without `--via` would run apt-get as the
# runner's user. CI here has no root step, so every call site names one.
calls_without_via() {
    grep -hE 'run: .*\bbash scripts/ci-ensure-packages\.sh' "$1"/*.yml |
        grep -vE 'ci-ensure-packages\.sh --via ' || :
}

if reaches_apt_directly "$repo/.github/workflows"; then
    echo "FAIL  workflow package setup must use scripts/ci-ensure-packages.sh" >&2
    exit 1
fi
if [[ -n "$(calls_without_via "$repo/.github/workflows")" ]]; then
    echo "FAIL  a workflow calls scripts/ci-ensure-packages.sh without --via" \
         "$(calls_without_via "$repo/.github/workflows")" >&2
    exit 1
fi

# A guard that cannot fail is indistinguishable from no guard: the same
# checks, driven against a copy of the workflows this test breaks.
mkdir -p "$work/workflows"
cp "$repo"/.github/workflows/*.yml "$work/workflows/"
sed -i 's/ --via [^ ]*//' "$work/workflows/ci.yml"
if [[ -z "$(calls_without_via "$work/workflows")" ]]; then
    echo "FAIL  the call-site guard passes a copy that calls the script without --via" >&2
    exit 1
fi
sed -i 's/ci-ensure-packages\.sh/apt-get install/' "$work/workflows/ci.yml"
if ! reaches_apt_directly "$work/workflows" >/dev/null; then
    echo "FAIL  the apt-get guard passes a copy that installs by itself" >&2
    exit 1
fi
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
# The prefix a caller supplies, and a `sudo` that must never be reached on
# its own: the evidence that escalation comes from the caller and nowhere else.
cat > "$work/wrap" <<'STUB'
#!/usr/bin/env bash
echo "wrap" >> "$CALLS"
exec "$@"
STUB
cat > "$work/sudo" <<'STUB'
#!/usr/bin/env bash
echo "sudo $*" >> "$CALLS"
exit 99
STUB
cat > "$work/apt-get" <<'STUB'
#!/usr/bin/env bash
set -eu
echo "apt-get $*" >> "$CALLS"
[[ "$1 $2" == '-o Acquire::Retries=3' ]] || exit 99
case "$3" in
    update) exit "${UPDATE_RESULT:-0}" ;;
    install)
        [[ "${DEBIAN_FRONTEND:-}" == noninteractive ]] || exit 99
        exit "${INSTALL_RESULT:-0}"
        ;;
    *) exit 99 ;;
esac
STUB
chmod +x "$work/dpkg-query" "$work/wrap" "$work/sudo" "$work/apt-get"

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
# `--via` is a prefix before the package list, and the caller that supplies
# it is the only thing that escalates: `sudo` in the sandbox exits 99, so a
# call that elevated on its own would fail every case below.
for runner in github-hosted self-hosted; do
    RUNNER_ENVIRONMENT="$runner" check 0 $'query perl\nquery build-essential' --via wrap perl build-essential
    RUNNER_ENVIRONMENT="$runner" check 0 \
        $'query perl\nquery absent\nquery ripgrep\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' \
        --via wrap perl absent ripgrep
done
toolchain_queries=$'query build-essential\nquery gcc\nquery g++\nquery make\nquery libc6-dev'
RUNNER_ENVIRONMENT=github-hosted METAPACKAGE_MISSING=yes check 0 "$toolchain_queries" --via wrap build-essential
RUNNER_ENVIRONMENT=self-hosted METAPACKAGE_MISSING=yes LIBC_DEV_MISSING=yes check 0 \
    "$toolchain_queries"$'\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends build-essential' \
    --via wrap build-essential
check 0 $'query absent\nquery partial\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent partial' \
    --via wrap absent partial
# A caller that is already root supplies no prefix, and nothing here
# invents one: apt-get runs as the caller.
check 0 $'query absent\napt-get -o Acquire::Retries=3 update\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' absent
# `--via` names one program and is not split on spaces, so a wrapper that
# needs its own arguments is a script of its own rather than `--via "sudo -n"`.
check 0 $'query absent\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' \
    --via wrap absent
# A source that cannot be reached fails the update, not the job.
UPDATE_RESULT=100 check 0 $'query absent\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' \
    --via wrap absent
grep -q "^::warning::apt-get update failed" "$work/stderr"
UPDATE_RESULT=100 INSTALL_RESULT=43 check 43 \
    $'query absent\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends absent' \
    --via wrap absent
INSTALL_RESULT=43 check 43 $'query partial\nwrap\napt-get -o Acquire::Retries=3 update\nwrap\napt-get -o Acquire::Retries=3 install -y --no-install-recommends partial' \
    --via wrap partial
echo "ci packages: 13 cases passed"
