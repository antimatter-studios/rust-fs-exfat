#!/usr/bin/env bash
# The harness's CI setup provisions QEMU, the only engine since v0.17.0, and
# FLTH_ENGINE defaults to qemu. Old engine references can bring back
# dependencies, cache steps or settings that its setup no longer supports.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
status=0
git grep -niE 'vagrant|box-cache|FLTH_ENGINE' -- .github README.md chores.yml scripts fs-linux-test-harness.toml || status=$?
case "$status" in
    0) echo "not ok CI and host setup still reference the retired guest engine" >&2; exit 1 ;;
    1) echo "PASS  CI and host setup have no retired guest engine references" ;;
    *) exit "$status" ;;
esac
