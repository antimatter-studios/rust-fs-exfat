#!/usr/bin/env bash
# The run-pipeline gate (#357; rust-fs-core#640, the owner's decision of
# 2026-12-17): one job, run-pipeline, decides whether a run does the work, and
# every other job reads its answer.
#
# A draft pull request without the label `run-pipeline:true` runs only that
# decision and ci-ok, and ci-ok FAILS, naming why: GitHub counts a skipped
# required check as passing. The label runs a draft's whole pipeline, so its
# red commit can be shown red. A ready pull request, a push, a merge group and
# a manual dispatch run what they always ran.
#
# GitHub's default pull_request types are opened, synchronize and reopened.
# ready_for_review starts a draft turned ready, converted_to_draft decides
# again for one turned back (and cancels the run it supersedes), and labeled
# and unlabeled decide again when the label comes or goes. A workflow that
# runs only when a pull request closes is left alone.
#
# The decide step and ci-ok's verdict step are run here under bash for each
# event, so they are judged by what they do. Then each rule is shown to refuse
# a workflow that breaks it.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
command -v jq >/dev/null || { echo "FAIL  jq is required: ci-ok's verdict step uses it" >&2; exit 1; }
python3 - "$ROOT" <<'PY'
import copy
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import yaml

ROOT = Path(sys.argv[1])
GATE = "run-pipeline"
ANSWER = "needs.run-pipeline.outputs.run"
RUN = ANSWER + " == 'true'"
LABEL = "run-pipeline:true"
TYPES = ("opened", "synchronize", "reopened", "ready_for_review", "converted_to_draft",
         "labeled", "unlabeled")
DECIDE_ENV = {
    "EVENT": "${{ github.event_name }}",
    "DRAFT": "${{ github.event.pull_request.draft }}",
    "LABELLED": "${{ contains(github.event.pull_request.labels.*.name, '%s') }}" % LABEL,
}
# event, draft, labelled -> does the pipeline run?
DECISIONS = (
    ("pull_request", "true", "false", "false"),
    ("pull_request", "true", "true", "true"),
    ("pull_request", "false", "false", "true"),
    ("pull_request", "false", "true", "true"),
    ("push", "", "false", "true"),
    ("merge_group", "", "false", "true"),
    ("workflow_dispatch", "", "false", "true"),
)


def pull_request_types(workflow):
    """The pull_request types, or None when the workflow does not run on one."""
    on = workflow.get("on", {})
    if on == "pull_request" or (isinstance(on, list) and "pull_request" in on):
        return []
    if not isinstance(on, dict) or "pull_request" not in on:
        return None
    pr = on["pull_request"]
    types = pr.get("types", []) if isinstance(pr, dict) else []
    return [types] if isinstance(types, str) else types


def needs_of(job):
    needs = job.get("needs") or []
    return [needs] if isinstance(needs, str) else needs


def bash(script, env):
    with tempfile.TemporaryDirectory() as scratch:
        out = Path(scratch, "output")
        out.touch()
        ran = subprocess.run(
            ["bash", "-e", "-c", script], cwd=ROOT, text=True, capture_output=True,
            env=dict(os.environ, GITHUB_OUTPUT=str(out),
                     GITHUB_STEP_SUMMARY=str(Path(scratch, "summary")), **env))
        return ran.returncode, ran.stdout + ran.stderr, out.read_text()


def decision_failures(gate):
    bad = []
    if "if" in gate or needs_of(gate):
        bad.append(f"jobs.{GATE} must run on every event, with no if: and no needs:")
    if (gate.get("outputs") or {}).get("run") != "${{ steps.decide.outputs.run }}":
        bad.append(f"jobs.{GATE} must publish outputs.run from its decide step")
    decide = [s for s in gate.get("steps") or [] if s.get("id") == "decide"]
    if len(decide) != 1:
        return bad + [f"jobs.{GATE} must have one step with id decide"]
    if decide[0].get("env") != DECIDE_ENV:
        bad.append(f"jobs.{GATE} must read the event, the draft state and the label {LABEL}")
    for event, draft, labelled, want in DECISIONS:
        status, _, out = bash(decide[0].get("run", ""),
                              {"EVENT": event, "DRAFT": draft, "LABELLED": labelled})
        if status or out.splitlines() != [f"run={want}"]:
            bad.append(f"{GATE} says {out.strip()!r} (status {status}) for event={event} "
                       f"draft={draft} label={labelled}, not run={want}")
    return bad


def aggregate_failures(job, jobs):
    bad = []
    needs = needs_of(job)
    if GATE not in needs:
        bad.append(f"jobs.ci-ok must need {GATE}")
    condition = str(job.get("if", ""))
    if "draft" in condition or "needs." in condition \
            or not any(f in condition for f in ("always()", "cancelled()")):
        bad.append("jobs.ci-ok can be skipped on a draft, and a skipped required check passes")
    verdict = [s for s in job.get("steps") or [] if "toJSON(needs)" in str(s.get("env", ""))]
    if len(verdict) != 1:
        return bad + ["jobs.ci-ok must have one step that judges toJSON(needs)"]
    if ANSWER not in str(verdict[0]["env"]):
        return bad + [f"jobs.ci-ok's verdict must read {ANSWER}"]

    def judge(run, result, profile, code):
        results = {n: {"result": "success" if n == GATE else result} for n in needs}
        values = {"${{ toJSON(needs) }}": json.dumps(results), "${{ %s }}" % ANSWER: run,
                  "${{ needs.changes.outputs.profile }}": profile,
                  "${{ needs.changes.outputs.code }}": code}
        env = {k: values.get(v, v) for k, v in verdict[0]["env"].items()}
        return bash(verdict[0].get("run", ""), env)[:2]

    status, said = judge("false", "skipped", "", "")
    if status == 0 or LABEL not in said:
        bad.append(f"ci-ok must fail on a draft whose jobs were skipped, naming {LABEL}")
    # Whatever the jobs report: the decision alone is enough to fail it.
    for run in ("false", ""):
        if judge(run, "success", "full", "true")[0] == 0:
            bad.append(f"ci-ok passes when {GATE} answered {run!r}")
    if judge("true", "skipped", "full", "true")[0] == 0:
        bad.append("ci-ok passes a full run whose jobs were skipped")
    status, said = judge("true", "success", "full", "true")
    if status:
        bad.append(f"ci-ok fails a run in which every job succeeded: {said.strip()}")
    return bad


def failures_of(workflow):
    types = pull_request_types(workflow)
    bad = [f"missing pull_request.types entry {t}" for t in TYPES if t not in types]
    jobs = workflow.get("jobs") or {}
    if GATE not in jobs:
        return bad + [f"no {GATE} job decides whether the run does the work"]
    bad += decision_failures(jobs[GATE])
    for name, job in jobs.items():
        if name == GATE:
            continue
        if name == "ci-ok":
            bad += aggregate_failures(job, jobs)
            continue
        condition = str(job.get("if", "")).strip()
        if GATE not in needs_of(job) \
                or (condition != RUN and not condition.startswith(f"({RUN}) && ")):
            bad.append(f"jobs.{name} must need {GATE} and carry `if: {RUN}` (or `({RUN}) && ...`)")
        if "pull_request.draft" in condition:
            bad.append(f"jobs.{name} decides about drafts itself")
    return bad


failures, checked = [], {}
for path in sorted((ROOT / ".github/workflows").glob("*.y*ml")):
    workflow = yaml.load(path.read_text(), Loader=yaml.BaseLoader) or {}
    types = pull_request_types(workflow)
    if types is None or (types and set(types) <= {"closed"}):
        continue
    checked[path.name] = workflow
    failures += [f"{path.name}: {f}" for f in failures_of(workflow)]
if "ci.yml" not in checked:
    failures.append("ci.yml does not run on pull requests")
if failures:
    sys.exit("ci-draft-switch:\n  " + "\n  ".join(failures))


# Each of these breaks one rule, and must be refused.
def decide_step(w):
    return next(s for s in w["jobs"][GATE]["steps"] if s.get("id") == "decide")


def verdict_step(w):
    return next(s for s in w["jobs"]["ci-ok"]["steps"] if "toJSON(needs)" in str(s.get("env", "")))


def rewrite(step, old, new):
    step["run"] = step["run"].replace(old, new)


OLD_GUARD = "github.event_name != 'pull_request' || !github.event.pull_request.draft"
mutants = {
    "labeled not listened for": lambda w: w["on"]["pull_request"]["types"].remove("labeled"),
    "synchronize not listened for": lambda w: w["on"]["pull_request"]["types"].remove("synchronize"),
    "another label read": lambda w: decide_step(w)["env"].update(LABELLED="false"),
    "every draft run": lambda w: rewrite(decide_step(w), "run=false", "run=true"),
    "every pull request held back": lambda w: rewrite(decide_step(w), "run=true", "run=false"),
    "a job that does not ask": lambda w: w["jobs"]["unit-gate"].pop("if"),
    "the old draft guard on a job": lambda w: w["jobs"]["unit"].update({"if": OLD_GUARD}),
    "ci-ok skipped on a draft": lambda w: w["jobs"]["ci-ok"].update({"if": f"({OLD_GUARD}) && always()"}),
    "ci-ok skipped by the decision": lambda w: w["jobs"]["ci-ok"].update({"if": f"({RUN}) && always()"}),
    "ci-ok passing a held-back run": lambda w: rewrite(verdict_step(w), "exit 1", "exit 0"),
}
for name, mutate in mutants.items():
    broken = copy.deepcopy(checked["ci.yml"])
    mutate(broken)
    if broken == checked["ci.yml"]:
        failures.append(f"mutant changed nothing: {name}")
    elif not failures_of(broken):
        failures.append(f"mutant accepted: {name}")
if failures:
    sys.exit("ci-draft-switch:\n  " + "\n  ".join(failures))
print(f"ci-draft-switch: only labelled drafts run, or ci-ok fails ({len(mutants)} mutants refused)")
PY
