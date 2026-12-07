#!/usr/bin/env bash
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 - "$REPO" <<'PY'
import pathlib
import re
import sys

import yaml

root = pathlib.Path(sys.argv[1])
chores = yaml.safe_load((root / "chores.yml").read_text())
config = (root / "fs-linux-test-harness.toml").read_text()
assert chores["vars"]["LINUX_HARNESS_REF"] == "latest", "follow the harness release tag"
assert not re.search(r"^\s*\[vm\]\s*(?:#.*)?$", config, re.MULTILINE), \
    "consumer VM settings do not configure the shared guest"
for task in ("fixtures", "test:vm"):
    timeout = chores["tasks"][task]["on_timeout"]
    assert timeout == [{"cmd": "../fs-linux-test-harness/scripts/vm.sh reap"}], \
        f"a {task} timeout must not stop another consumer's guest"
assert "session cargo test" in (root / "scripts/test.sh").read_text(), \
    "each test tier must retain its own harness session"
# A Ryzen runner stops a job above 4 GiB, guest included, and the harness's
# default profile boots 8 GiB there. Only the branch gate boots the guest:
# the release calls ci.yml rather than booting one of its own.
for name in ("ci.yml",):
    workflow = yaml.safe_load((root / ".github/workflows" / name).read_text())
    assert workflow["env"].get("FLTH_SHARED_MEMORY") == "2G", \
        f"{name} must size the shared guest at 2G"
PY
echo "shared guest: config and lifecycle agree"
