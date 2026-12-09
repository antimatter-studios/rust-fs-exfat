#!/usr/bin/env bash
# check-semver.sh -- `chore check:semver`: refuse a public-API break the
# version in Cargo.toml does not declare.
#
# ONCE THIS CRATE IS ON CRATES.IO the baseline is its newest release, and
# this is rust-fs-core's semver-check.sh, run in place.
#
# UNTIL THEN there is no release to compare with, and the family script
# refuses an unpublished crate (it has no former name to fall back on). The
# baseline is then main: a pull request that breaks the API main has must
# move the version in Cargo.toml with it, so the first release's version
# says what changed since the last time anyone could have depended on it.
# That is a real check, not a skip; it needs the history (CI checks out with
# fetch-depth 0).
#
# Whether the crate is published is crates.io's answer, read by
# scripts/crates-io-published.sh: 200 or 404, retried otherwise, and a
# failure when crates.io cannot say, never a guess at the baseline.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$ROOT"
crate="$(sed -n 's/^name *= *"\(.*\)"/\1/p' Cargo.toml | head -n 1)"

answer="$(bash scripts/crates-io-published.sh "$crate")"
case "$answer" in
    published=true) exec bash ../rust-fs-core/scripts/semver-check.sh ;;
    published=false) ;;
    *) echo "check-semver: crates-io-published.sh answered '$answer'" >&2; exit 1 ;;
esac

git fetch --quiet origin main 2>/dev/null || true
base="$(git merge-base HEAD origin/main 2>/dev/null)" ||
    { echo "check-semver: no merge base with origin/main (a shallow clone? fetch the history)" >&2; exit 1; }
cargo semver-checks --version >/dev/null 2>&1 ||
    { echo "check-semver: cargo-semver-checks is not installed: cargo install cargo-semver-checks --locked --version ${CARGO_SEMVER_CHECKS_VERSION:-0.50.0}" >&2; exit 1; }
# The baseline is main's tree, unpacked in a scratch directory: a
# --baseline-rev checkout would land inside target/ and share its lock.
scratch="$(mktemp -d "${TMPDIR:-/tmp}/exfat-semver.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
git archive "$base" | tar -x -C "$scratch"
# THE BASELINE RESOLVES WITH THIS TREE'S DEPENDENCIES. cargo-semver-checks
# builds the baseline in a placeholder that runs `cargo update`, and a pin
# crates.io yanked AFTER main merged cannot resolve there:
#
#   error: failed to select a version for the requirement `serde = "=1.0.229"`
#     version 1.0.229 is yanked
#
# That is the baseline being unbuildable, not its API having changed. Each
# exact pin the index reports as yanked is re-pointed at the version this
# tree's lockfile already resolved; a pin the index reports as live is left
# alone. Only the dependencies move, and the public API this check compares
# is the baseline's own.
python3 - "$scratch" "$ROOT/Cargo.lock" <<'SEMVER_PINS'
import json
import re
import sys
import urllib.request
from pathlib import Path

scratch, lock = Path(sys.argv[1]), Path(sys.argv[2])
versions = {}
for block in lock.read_text().split("[[package]]"):
    name = re.search(r'^name = "([^"]+)"', block, re.M)
    version = re.search(r'^version = "([^"]+)"', block, re.M)
    if name and version:
        versions[name.group(1)] = version.group(1)


def index_path(name):
    n = name.lower()
    if len(n) == 1:
        return f"1/{n}"
    if len(n) == 2:
        return f"2/{n}"
    if len(n) == 3:
        return f"3/{n[0]}/{n}"
    return f"{n[:2]}/{n[2:4]}/{n}"


yanked = {}


def is_yanked(name, version):
    """Whether crates.io has yanked NAME VERSION."""
    key = (name, version)
    if key not in yanked:
        url = "https://index.crates.io/" + index_path(name)
        with urllib.request.urlopen(url, timeout=60) as response:
            found = False
            for line in response:
                line = line.strip()
                if not line:
                    continue
                entry = json.loads(line)
                if entry.get("vers") == version:
                    found = bool(entry.get("yanked"))
                    break
        yanked[key] = found
    return yanked[key]


plain = re.compile(r'^(\s*)([A-Za-z0-9_-]+)(\s*=\s*)"=([^"]+)"', re.M)
table = re.compile(r'^(\s*)([A-Za-z0-9_-]+)(\s*=\s*\{[^}]*?version\s*=\s*)"=([^"]+)"', re.M)


def edit(pattern, text):
    def one(match):
        name, pinned = match.group(2), match.group(4)
        current = versions.get(name)
        if not current or current == pinned or not is_yanked(name, pinned):
            return match.group(0)
        return f'{match.group(1)}{name}{match.group(3)}"={current}"'
    return pattern.sub(one, text)


for manifest in scratch.rglob("Cargo.toml"):
    if "target" in manifest.parts:
        continue
    text = manifest.read_text()
    text = edit(table, text)
    text = edit(plain, text)
    manifest.write_text(text)
SEMVER_PINS
echo "check-semver: $crate is unpublished; against main at ${base:0:12}"
cargo semver-checks check-release --package "$crate" --baseline-root "$scratch"
