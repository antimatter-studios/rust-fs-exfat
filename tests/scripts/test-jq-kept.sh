#!/usr/bin/env bash
#
# test-jq-kept.sh -- the Windows CLI jobs get jq while GitHub's release host is
# down, from a kept copy that is checked again before it is used (#355).
#
# The install step is taken from the action and run as CI runs it, against a
# stand-in curl and a jq.exe whose SHA-256 this test supplies. The pinned
# SHA-256 the action holds is checked separately, against its literal.
#
#   bash tests/scripts/test-jq-kept.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/jq-kept.XXXXXX")" || { echo "FAIL  no sandbox" >&2; exit 1; }
trap 'rm -rf "$work"' EXIT
fails=0
fail() { echo "FAIL  $*" >&2; fails=$(( fails + 1 )); }

# --- The wiring: who downloads jq, and what is kept. -------------------------
python3 - "$REPO" "$work" <<'PY' || fail "the Windows CLI jobs depend on the release host answering"
import os, sys, yaml
root, work = sys.argv[1:]
PIN = "7451fbbf37feffb9bf262bd97c54f0da558c63f0748e64152dd87b0a07b6d6ab"
ACTION = "./rust-fs-exfat/.github/actions/jq-windows"
bad = []
ci = yaml.safe_load(open(f"{root}/.github/workflows/ci.yml"))
for name, job in ci["jobs"].items():
    steps = job.get("steps") or []
    if any("jqlang/jq/releases" in (s.get("run") or "") for s in steps):
        bad.append(f"{name} downloads jq by itself and keeps no copy")
for name in ("cli-windows-x86_64", "cli-windows-arm64"):
    if not any(s.get("uses") == ACTION for s in ci["jobs"][name]["steps"]):
        bad.append(f"{name} does not use {ACTION}")
path = f"{root}/.github/actions/jq-windows/action.yml"
if os.path.exists(path):
    steps = yaml.safe_load(open(path))["runs"]["steps"]
    order = [s.get("id") for s in steps]
    by_id = {s.get("id"): s for s in steps}
    restore, install, save = (by_id[i] for i in ("restore", "install", "save"))
    if not order.index("restore") < order.index("install") < order.index("save"):
        bad.append("the steps are not in the order restore, install, save")
    if not restore["uses"].startswith("actions/cache/restore@"):
        bad.append("the kept copy is not restored from actions/cache")
    if not save["uses"].startswith("actions/cache/save@"):
        bad.append("the download is not kept in actions/cache")
    if restore["with"] != save["with"]:
        bad.append("what is kept and what is restored differ")
    if save["with"]["path"] != ".jq-windows-cache":
        bad.append("the cached path is not the directory the install step uses")
    if "steps.install.outputs.fresh == 'true'" not in save["if"]:
        bad.append("something other than a verified download can be kept")
    for s in (restore, save):
        if s.get("continue-on-error") is not True:
            bad.append(f"an outage of the cache fails the job in {s['id']}")
    if install["env"]["JQ_SHA256"] != PIN:
        bad.append("the pinned SHA-256 of jq 1.7.1 changed")
    if PIN not in restore["with"]["key"]:
        bad.append("the key does not name the SHA-256")
    open(f"{work}/install.sh", "w").write(install["run"])
for b in bad:
    print("FAIL ", b, file=sys.stderr)
sys.exit(bool(bad))
PY

# --- The install step, with the release host up and down. --------------------
if [ -f "$work/install.sh" ]; then
    mkdir "$work/bin"
    cat > "$work/bin/curl" <<'SH'
#!/usr/bin/env bash
out=
while [ $# -gt 0 ]; do
    case "$1" in -o | --output) out="$2"; shift ;; esac
    shift
done
if [ -z "${SERVED:-}" ]; then
    echo "curl: (22) The requested URL returned error: 504" >&2
    exit 22
fi
cp "$SERVED" "$out"
SH
    chmod +x "$work/bin/curl"
    printf '#!/bin/sh\necho jq-1.7.1\n' > "$work/good"
    printf '#!/bin/sh\necho not the jq that was verified\n' > "$work/corrupt"
    sha="$(sha256sum < "$work/good" | cut -d' ' -f1)"

    # install KEPT SERVED -> the step's status. An empty KEPT is no kept copy;
    # an empty SERVED is a release host that answers 504.
    install() {
        rm -rf "$work/ws" "$work/temp"
        mkdir -p "$work/ws" "$work/temp"
        if [ -n "$1" ]; then
            mkdir "$work/ws/.jq-windows-cache"
            cp "$1" "$work/ws/.jq-windows-cache/jq.exe"
        fi
        : > "$work/out"
        : > "$work/path"
        ( cd "$work/ws" && PATH="$work/bin:$PATH" SERVED="$2" JQ_SHA256="$sha" \
            JQ_URL=https://release.invalid/jq.exe \
            GITHUB_WORKSPACE="$work/ws" RUNNER_TEMP="$work/temp" \
            GITHUB_OUTPUT="$work/out" GITHUB_PATH="$work/path" \
            bash --noprofile --norc -eo pipefail "$work/install.sh" ) > "$work/log" 2>&1
    }
    # The jq a later step would find is the verified one.
    installed() { [ -s "$work/path" ] && cmp -s "$(cat "$work/path")/jq.exe" "$work/good"; }
    fresh() { grep -qx 'fresh=true' "$work/out"; }
    kept() { cmp -s "$work/ws/.jq-windows-cache/jq.exe" "$work/good"; }

    install "$work/good" "" || fail "504 with a kept copy fails the job: $(cat "$work/log")"
    installed || fail "504 with a kept copy does not put jq on PATH"
    fresh && fail "a restored copy is reported as a new download"

    install "$work/corrupt" "" && fail "504 with a corrupt kept copy passes"
    [ -s "$work/path" ] && fail "a corrupt kept copy is put on PATH"
    grep -q 'refused' "$work/log" || fail "a corrupt kept copy is not reported as refused"
    fresh && fail "a corrupt kept copy would be kept again"

    install "" "" && fail "504 with no kept copy passes"
    [ -s "$work/path" ] && fail "504 with no kept copy puts something on PATH"

    install "" "$work/good" || fail "a healthy download fails: $(cat "$work/log")"
    installed && fresh && kept || fail "a verified download is not installed and kept"

    install "$work/corrupt" "$work/good" || fail "a corrupt kept copy blocks a healthy download"
    installed && fresh && kept || fail "a healthy download does not replace a corrupt kept copy"

    install "" "$work/corrupt" && fail "a download that fails its checksum passes"
    [ -s "$work/path" ] && fail "a download that fails its checksum is put on PATH"
    fresh && fail "a download that fails its checksum is kept"
fi

[ "$fails" -eq 0 ] && echo "jq is kept once verified, and a corrupt copy is refused"
