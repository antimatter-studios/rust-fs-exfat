#!/usr/bin/env bash
#
# test-ci-cache-no-target.sh -- NO WORKFLOW CACHES A BUILD DIRECTORY.
#
# A cached target/ holds every test program of the run that saved it. A job
# that restores one unpacks all of it before building its own beside it, so
# the job holds two builds on a self-hosted runner's work volume, which has a
# 10 GiB limit. The caches keep Cargo's downloads (~/.cargo/registry and
# ~/.cargo/git) and nothing built.
#
# This repository's workflows run from a checkout under rust-fs-exfat/, and
# oracle-macos builds into CARGO_TARGET_DIR=.../tmp/target-worktree, so a
# build directory here is any cached path with a component named `target` or
# starting `target-`, or the job's or workflow's CARGO_TARGET_DIR.
#
# The check is proven to refuse before it is trusted: each spelling this
# repository has used, and a CARGO_TARGET_DIR of another name, must be refused.
#
#   bash tests/scripts/test-ci-cache-no-target.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fails=0
fail() { echo "not ok $*" >&2; fails=$(( fails + 1 )); }

command -v python3 >/dev/null \
    || { echo "not ok python3 is required" >&2; exit 1; }
python3 -c 'import yaml' 2>/dev/null \
    || { echo "not ok python3's yaml module is required (pip install pyyaml)" >&2; exit 1; }

work="$(mktemp -d "${TMPDIR:-/tmp}/cache-target-check.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# check WORKFLOW... -> prints `file: job: path` for each cached build
# directory, exits 1 if there is any, or if the files hold no cache at all.
check() {
    python3 - "$@" <<'PY'
import re, sys, yaml

def norm(p):
    p = re.sub(r"^\$\{\{\s*github\.workspace\s*\}\}/", "", p.strip()).rstrip("/")
    return p[2:] if p.startswith("./") else p

found = []
caches = 0
for path in sys.argv[1:]:
    doc = yaml.safe_load(open(path)) or {}
    top = (doc.get("env") or {}).get("CARGO_TARGET_DIR")
    for name, job in (doc.get("jobs") or {}).items():
        job = job or {}
        tdir = (job.get("env") or {}).get("CARGO_TARGET_DIR") or top
        for step in job.get("steps") or []:
            if not str(step.get("uses", "")).startswith("actions/cache"):
                continue
            caches += 1
            for p in str((step.get("with") or {}).get("path", "")).split():
                p = norm(p)
                parts = p.split("/")
                if (any(c == "target" or c.startswith("target-") for c in parts)
                        or (tdir and p == norm(str(tdir)))):
                    found.append(f"{path}: {name}: {p}")
for line in found:
    print(line)
sys.exit(1 if found or not caches else 0)
PY
}

# --- The real workflows. -----------------------------------------------------
if ! out="$(check "$REPO"/.github/workflows/*.yml)"; then
    fail "a workflow caches a build directory: $out"
fi

# --- The check refuses what it is there to refuse. ---------------------------
bad() { # bad PATH [CARGO_TARGET_DIR]
    {
        echo "jobs:"
        echo "  build:"
        [ -n "${2:-}" ] && printf '    env:\n      CARGO_TARGET_DIR: %s\n' "$2"
        cat <<EOF
    steps:
      - uses: actions/cache@v4
        with:
          path: |
            ~/.cargo/registry
            $1
          key: k
EOF
    } >"$work/bad.yml"
    if check "$work/bad.yml" >/dev/null; then
        fail "a cache of $1 was accepted"
    fi
}
for path in target ./target target/ target/debug rust-fs-exfat/target \
    rust-fs-exfat/target/msrv rust-fs-exfat/tmp/target-worktree \
    '${{ github.workspace }}/rust-fs-exfat/tmp/target-worktree'; do
    bad "$path"
done
bad rust-fs-exfat/build/out '${{ github.workspace }}/rust-fs-exfat/build/out'

# --- And accepts what the caches are meant to hold. --------------------------
cat >"$work/good.yml" <<'EOF'
jobs:
  build:
    env:
      CARGO_TARGET_DIR: ${{ github.workspace }}/rust-fs-exfat/tmp/target-worktree
    steps:
      - uses: actions/cache@v4
        with:
          path: |
            ~/.cargo/registry
            ~/.cargo/git
          key: k
EOF
check "$work/good.yml" >/dev/null || fail "a cache of Cargo's downloads was refused"

[ "$fails" -eq 0 ] || exit 1
echo "PASS  no workflow caches a build directory; target, target/msrv, tmp/target-worktree and CARGO_TARGET_DIR are refused"
