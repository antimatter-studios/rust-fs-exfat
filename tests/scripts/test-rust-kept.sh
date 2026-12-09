#!/usr/bin/env bash
#
# test-rust-kept.sh -- a kept Rust is used only when it works, and only main keeps one.
#
#   bash tests/scripts/test-rust-kept.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/rust-kept.XXXXXX")"
trap 'rm -rf "$work"' EXIT
fails=0
fail() { echo "FAIL  $*" >&2; fails=$(( fails + 1 )); }

python3 - "$REPO" "$work/check.sh" <<'PY' || fails=1
import sys, yaml
root, out = sys.argv[1:]
action = yaml.safe_load(open(f"{root}/.github/actions/rust/action.yml"))
steps = {s["name"]: s for s in action["runs"]["steps"]}
bad = []
keep = steps["Keep Rust for later jobs"]
for need in ("github.event_name == 'push'", "github.ref == 'refs/heads/main'", "works != 'yes'"):
    if need not in keep["if"]:
        bad.append(f"Rust is kept without the condition {need}")
if steps["Install Rust"].get("if") != "steps.check.outputs.works != 'yes'":
    bad.append("Rust is not installed whenever the restored one does not work")
if keep["with"]["path"] != steps["Restore Rust"]["with"]["path"]:
    bad.append("what is kept and what is restored differ")
if "hashFiles(" not in steps["Restore Rust"]["with"]["key"]:
    bad.append("the key does not follow the action's own content")
ci = yaml.safe_load(open(f"{root}/.github/workflows/ci.yml"))
for name, job in ci["jobs"].items():
    for s in job.get("steps") or []:
        if s.get("uses", "").startswith("dtolnay/rust-toolchain@"):
            bad.append(f"{name} installs Rust by itself")
for b in bad:
    print("FAIL ", b, file=sys.stderr)
open(out, "w").write(steps["Check the restored Rust"]["run"])
sys.exit(bool(bad))
PY

# The check step itself, against a stand-in Rust.
run_check() { # run_check RELEASE CARGO-STATUS -> prints what it told GitHub
    mkdir -p "$work/home/.cargo/bin"
    printf '#!/bin/sh\necho "release: %s"\n' "$1" >"$work/home/.cargo/bin/rustc"
    printf '#!/bin/sh\nexit %s\n' "$2" >"$work/home/.cargo/bin/cargo"
    chmod +x "$work/home/.cargo/bin/"*
    : >"$work/out"
    HOME="$work/home" TOOLCHAIN=1.95.0 GITHUB_OUTPUT="$work/out" GITHUB_PATH="$work/path" \
        GITHUB_ENV="$work/env" bash -e "$work/check.sh" >/dev/null 2>&1 || fail "the check step itself failed"
    cat "$work/out"
}
[ "$(run_check 1.95.0 0)" = "works=yes" ] || fail "a Rust that works is not used"
[ -z "$(run_check 1.94.0 0)" ] || fail "another version is used"
[ -z "$(run_check 1.95.0 1)" ] || fail "a cargo that does not run is used"
printf '#!/bin/sh\nexit 127\n' >"$work/home/.cargo/bin/rustc"
: >"$work/out"
HOME="$work/home" TOOLCHAIN=1.95.0 GITHUB_OUTPUT="$work/out" GITHUB_PATH="$work/path" GITHUB_ENV="$work/env" \
    bash -e "$work/check.sh" >/dev/null 2>&1 || fail "a broken restore fails the job instead of installing"
[ -s "$work/out" ] && fail "a broken rustc is used"

[ "$fails" -eq 0 ] && echo "a kept Rust is used only when it works, and only main keeps one"
