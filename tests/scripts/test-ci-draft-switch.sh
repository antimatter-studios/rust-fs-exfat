#!/usr/bin/env bash
# The draft switch (the rollout of rust-fs-ext4#723): a draft pull request
# takes no runner, and marking it ready for review starts its pipeline (the
# full one when the diff touches code, the quick one for documentation).
#
# GitHub's default pull_request types are opened, synchronize and reopened, so
# without ready_for_review a draft turned ready starts nothing. And GitHub
# starts a draft's run like any other, so every job that could take a runner
# on its own -- one with no needs:, or one whose condition overrides the
# implicit success() so a skipped dependency does not stop it -- must be false
# for a draft. The guard is true on every other event, so push, merge_group
# and workflow_dispatch runs, and the ci-ok they report, are unchanged. A
# workflow that runs only when a pull request closes takes no runner while it
# is a draft, so it is left alone.
#
# The switch back is converted_to_draft, which the default types leave out
# too: without it, turning a pull request back into a draft starts nothing
# and the run before it keeps its runners until it ends. Listed, it starts a
# run the same guard skips, holding the same concurrency group -- the action
# does not enter the group -- so the skipped run cancels the one it
# supersedes, and a red: pull request, whose group never cancels, keeps its
# run as its evidence.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 - "$ROOT" <<'PY'
import sys
from pathlib import Path

import yaml

READY_PR = "github.event_name != 'pull_request' || !github.event.pull_request.draft"
TYPES = ("opened", "synchronize", "reopened", "ready_for_review", "converted_to_draft")
OVERRIDES = ("always()", "cancelled()", "failure()", "success()")

failures = []
checked = 0
for path in sorted((Path(sys.argv[1]) / ".github/workflows").glob("*.y*ml")):
    workflow = yaml.load(path.read_text(), Loader=yaml.BaseLoader) or {}
    on = workflow.get("on", {})
    if on == "pull_request" or (isinstance(on, list) and "pull_request" in on):
        types = []
    elif isinstance(on, dict) and "pull_request" in on:
        types = (on["pull_request"] or {}).get("types", []) if isinstance(on["pull_request"], dict) else []
        types = [types] if isinstance(types, str) else types
    else:
        continue
    if types and set(types) <= {"closed"}:
        continue
    checked += 1
    for event in TYPES:
        if event not in types:
            failures.append(f"{path.name}: missing pull_request.types entry {event}")
    for name, job in (workflow.get("jobs") or {}).items():
        needs = job.get("needs") or []
        condition = str(job.get("if", "")).strip()
        compact = "".join(condition.split())
        if (not needs or any(f in compact for f in OVERRIDES)) \
                and condition != READY_PR and not condition.startswith(f"({READY_PR}) && "):
            failures.append(f"{path.name}: jobs.{name} needs a draft guard")
if failures:
    sys.exit("ci-draft-switch:\n  " + "\n  ".join(failures))
print(f"ci-draft-switch: {checked} pull request workflows skip drafts and start when one is ready")
PY
