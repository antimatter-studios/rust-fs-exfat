#!/usr/bin/env bash
#
# test-jq-kept.sh -- the Windows CLI jobs use rust-fs-core's shared install-jq
# action and download no jq of their own (#359).
#
# The shared action resolves the newest jq release at run time, checks it
# against that release's sha256sum.txt, and falls back to a verified kept copy
# when the release storage is down. Its own test,
# tests/scripts/test-install-jq.sh in rust-fs-core, holds that behaviour; this
# guard holds the consumer side:
#
#   - both Windows CLI jobs use the shared install-jq action;
#   - no job in ci.yml downloads jq by itself.
#
# The check is proven on samples before it is trusted.
#
#   bash tests/scripts/test-jq-kept.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 -c 'import yaml' \
    || { echo "FAIL  python3 with its yaml module is required (scripts/tools.sh)" >&2; exit 1; }

python3 - "$REPO" <<'PY'
import pathlib, re, sys, yaml

root = pathlib.Path(sys.argv[1])
ACTION = "antimatter-studios/rust-fs-core/.github/actions/install-jq@"
JOBS = ("cli-windows-x86_64", "cli-windows-arm64")
DOWNLOAD = re.compile(
    r"(?i)(?:jqlang/jq|"
    r"(?:curl|wget|invoke-webrequest|start-bitstransfer|choco(?:latey)?\s+install)[^\n]*\bjq\b)")

def strings(node):
    if isinstance(node, str):
        yield node
    elif isinstance(node, dict):
        for value in node.values():
            yield from strings(value)
    elif isinstance(node, list):
        for value in node:
            yield from strings(value)

def downloads_jq(step):
    return bool(DOWNLOAD.search("\n".join(strings(step))))

def problems(ci):
    bad = []
    jobs = ci.get("jobs") or {}
    for name in JOBS:
        job = jobs.get(name)
        if not job:
            bad.append(f"{name} is missing")
            continue
        uses = [str(s.get("uses", "")) for s in job.get("steps") or []
                if isinstance(s, dict)]
        if not any(u.startswith(ACTION) and len(u) > len(ACTION) for u in uses):
            bad.append(f"{name} does not use the shared install-jq action")
    for name, job in jobs.items():
        for i, step in enumerate(job.get("steps") or [], 1):
            if isinstance(step, dict) and downloads_jq(step):
                bad.append(f"{name} step {i} downloads jq by itself")
    return bad

# Controls: the check accepts the shared action, and refuses each way a job
# can still install jq itself or use a local copy.
def sample(step=lambda name: {"uses": ACTION + "latest"}):
    return {"jobs": {name: {"steps": [step(name), {"run": "jq --version"}]}
                     for name in JOBS}}

def refused(ci, word):
    got = problems(ci)
    if not got or not any(word in p for p in got):
        raise SystemExit(f"FAIL  control: expected {word!r}, got {got}")

if problems(sample()):
    raise SystemExit(f"FAIL  control: the shared action was refused: {problems(sample())}")
refused(sample(lambda name: {"run": "true"} if name.endswith("arm64")
               else {"uses": ACTION + "latest"}),
        "cli-windows-arm64 does not use the shared install-jq action")
refused(sample(lambda name: {"uses": "./rust-fs-exfat/.github/actions/jq-windows"}),
        "does not use the shared install-jq action")
refused({"jobs": {**sample()["jobs"], "other": {"steps": [
    {"run": "curl -fLO https://github.com/jqlang/jq/releases/latest/download/jq-windows-amd64.exe"}]}}},
        "other step 1 downloads jq by itself")
refused({"jobs": {**sample()["jobs"], "other": {"steps": [
    {"run": "Invoke-WebRequest -Uri $url -OutFile jq.exe"}]}}},
        "other step 1 downloads jq by itself")

ci = yaml.safe_load((root / ".github/workflows/ci.yml").read_text())
bad = problems(ci)
if bad:
    for b in bad:
        print("FAIL  " + b, file=sys.stderr)
    sys.exit(1)
PY
rc=$?
[ "$rc" -eq 0 ] && echo "the Windows CLI jobs use the shared install-jq action, and download none of it themselves"
exit "$rc"
