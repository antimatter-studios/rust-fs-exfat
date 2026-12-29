#!/usr/bin/env bash
# The workflows are held to what their headers say they do.
#
# rust-fs-ext4 keeps these guards in tests/ci_profile.rs; here they are a
# shell test, as rust-fs-core's ci-gate.sh argues a check that parses YAML
# and compares strings should be: it exercises nothing the crate ships, and
# as a cargo test it would count towards the unit tier's floor.
#
#   1. ci.yml runs on every pull request, whatever its base (every layer of
#      the stack is based on the one below it), in the merge queue and on
#      main.
#   2. ci-ok carries the condition rust-fs-core's ci-gate declares for a
#      superseded pull request run (false only when an ordinary pull
#      request's run is cancelled; test-red-runs-uncancelled.sh evaluates
#      it, #216), needs every other job, and its verdict,
#      scripts/ci-ok.sh, judges exactly those jobs: a job missing from
#      either is a job that gates nothing.
#   3. EVERY JOB RUNS CHORE TASKS: each job runs the tasks its header line
#      names, every `chore <task>` in a workflow names a task chores.yml
#      has, and the unit job proves there are no fixture images before its
#      tier runs.
#   4. Every upload uses rust-fs-core's waiting upload-artifact action (a
#      direct actions/upload-artifact is refused), and a tier-log upload
#      waits for its tier: `if: always() &&
#      steps.tier.outcome != 'skipped'`, after a step with id `tier` that
#      runs a task writing a tier log, named tier-logs-<job>, refusing an
#      empty path (rust-fs-ext4 #306). A job that runs a tier keeps its log.
#   5. fuzz.yml keeps its reproducers on a failed or cancelled run, and its
#      fuzzing budget fits inside its timeout with the builds.
#   6. No `run:` interpolates a workflow input: an expression is
#      substituted before the shell parses it, so an input reaches a script
#      through `env:` only.
#   7. The unit tier's output budget in chores.yml is the one
#      docs/TESTING.md states, and it holds a quiet macOS run with three of
#      libtest's slow-test notices (#252).
#   8. THE RELEASE GATE IS THE BRANCH GATE: release.yml calls ci.yml on the
#      tag's commit and keeps no test job of its own, and ci.yml is
#      callable.
#
#   bash tests/scripts/test-ci-profile.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

fail() { echo "FAIL  $*" >&2; exit 1; }

command -v python3 >/dev/null 2>&1 || fail "python3 is required"
python3 -c 'import yaml' 2>/dev/null ||
    fail "the python3 yaml module is required (pip install PyYAML)"

python3 - "$REPO" <<'PY' || exit 1
import copy, os, re, sys, yaml

root = sys.argv[1]
problems = []

def load(path):
    with open(os.path.join(root, path)) as f:
        return yaml.safe_load(f) or {}

ci = load(".github/workflows/ci.yml")
fuzz = load(".github/workflows/fuzz.yml")
chores_doc = load("chores.yml")
chores = (chores_doc.get("tasks") or {})
# Tasks of an included taskfile (`vm:up` from the harness's vm.chores.yml)
# are named by their include's key; the file is a sibling's, not this tree's.
included = set((chores_doc.get("includes") or {}).keys())
workflows = {"ci.yml": ci, "fuzz.yml": fuzz}

# rust-fs-core's shared upload action waits for the artifact service before
# uploading once (rust-fs-core#680). Every upload goes through it; a direct
# actions/upload-artifact is refused below.
CORE_UPLOAD = "antimatter-studios/rust-fs-core/.github/actions/upload-artifact@"

def upload_step(step):
    return str(step.get("uses", "")).startswith(CORE_UPLOAD)

def triggers(doc):
    t = doc.get("on", doc.get(True)) or {}
    if isinstance(t, str):
        return {t: None}
    if isinstance(t, list):
        return {k: None for k in t}
    return t

def steps(job):
    return job.get("steps") or []

def core_checkout(steps):
    """The index of the step that puts ../rust-fs-core on disk, or -1.

    `chore siblings` checks it out beside this repository, and a job with no
    chore checks it out with actions/checkout; the package guard is core's
    script, run in place, so it needs one of these first.
    """
    for i, step in enumerate(steps):
        if (step.get("run") or "").strip() == "chore siblings":
            return i
        if step.get("name") == "clone rust-fs-core sibling":
            return i
        if (str(step.get("uses", "")).startswith("actions/checkout@")
                and str((step.get("with") or {}).get("repository", "")) == "antimatter-studios/rust-fs-core"):
            return i
    return -1

# The run-pipeline gate's answer, which every job but run-pipeline and ci-ok
# is behind (tests/scripts/test-ci-draft-switch.sh).
RUN = "needs.run-pipeline.outputs.run == 'true'"

def chore_tasks(run):
    return re.findall(r"(?:^|[\s;&|(])chore\s+([a-z][a-z0-9:-]*)", run or "")

def task_cmds(name, seen=()):
    """Every command a chore task runs, through its `task:` items."""
    task = chores.get(name) or {}
    out = []
    for c in task.get("cmds") or []:
        if isinstance(c, dict) and "task" in c:
            if c["task"] not in seen:
                out += task_cmds(c["task"], seen + (name,))
        elif isinstance(c, str):
            out.append(c)
            for sub in chore_tasks(c):
                if sub not in seen:
                    out += task_cmds(sub, seen + (name,))
    return out

def writes_tier_log(name):
    return any("rust-fs-core/scripts/tier.sh" in c for c in task_cmds(name))

# 1. Triggers.
on = triggers(ci)
for event in ("pull_request", "merge_group", "push"):
    if event not in on:
        problems.append(f"ci.yml does not run on {event}")
pr = on.get("pull_request") or {}
if isinstance(pr, dict) and (pr.get("branches") or pr.get("branches-ignore")):
    problems.append("ci.yml filters pull requests by base branch; a stacked layer would run nothing")
push = on.get("push") or {}
if "main" not in ((push or {}).get("branches") or []):
    problems.append("ci.yml does not run on a push to main")

# 2. ci-ok.
jobs = ci.get("jobs") or {}
ok = jobs.get("ci-ok")
if not ok:
    problems.append("ci.yml has no ci-ok job")
else:
    superseded = ("!(cancelled() && github.event_name == 'pull_request' && "
                  "!startsWith(github.event.pull_request.title, 'red:'))")
    # Never behind the run-pipeline gate (tests/scripts/test-ci-draft-switch.sh):
    # on a draft held back it runs and fails. Its runner's gate job is behind it.
    if str(ok.get("if", "")).strip() != "${{ %s }}" % superseded:
        problems.append("ci-ok does not carry ci-gate's superseded-run condition alone, `if: ${{ %s }}`" % superseded)
    behind = "(%s) && (%s)" % (RUN, superseded)
    if str((jobs.get("ci-ok-gate") or {}).get("if", "")).strip() != behind:
        problems.append("ci-ok-gate does not carry `if: %s`" % behind)
    needs = ok.get("needs") or []
    needs = [needs] if isinstance(needs, str) else needs
    others = sorted(j for j in jobs if j != "ci-ok")
    if sorted(needs) != others:
        problems.append(f"ci-ok needs {sorted(needs)}, not every other job {others}")
    non_gating = str((ci.get("env") or {}).get("CI_GATE_NON_GATING", "")).split()
    script = open(os.path.join(root, "scripts/ci-ok.sh")).read()
    m = re.search(r'^all="([^"]*)"$', script, re.M)
    listed = sorted((m.group(1) if m else "").split())
    gated = re.search(r'^full_only="([^"]*)"$', script, re.M)
    gated = set((gated.group(1) if gated else "").split())
    # The shared checker is told the plan-gated jobs are conditional on
    # purpose; ci-ok still judges them, and accepts a skip only where the
    # plan made one.
    if sorted(non_gating) != sorted(gated | {"ci-ok-gate"}):
        problems.append(f"CI_GATE_NON_GATING must be the full-only jobs and ci-ok-gate, "
                        f"not {sorted(non_gating)}")
    judged = sorted(j for j in needs if j != "ci-ok-gate")
    if listed != judged:
        problems.append(f"scripts/ci-ok.sh judges {listed}, but ci-ok needs {judged} (besides {non_gating})")
    text = yaml.safe_dump(steps(ok))
    if not re.search(r"(?i)tojson\(\s*needs\s*\)", text) or "scripts/ci-ok.sh" not in text:
        problems.append("ci-ok does not hand toJSON(needs) to scripts/ci-ok.sh")

# The quick profile is a ready pull request's documentation-only diff. The
# jobs that need the VM, the fixtures, an arm64 or macOS runner or the
# installed tools are skipped there, and their gates with them, so each
# carries `... && needs.changes.outputs.profile == 'full'`. Every other job
# runs in both profiles, and a job that is gated must also need the job that
# computed the plan.
plan_script = open(os.path.join(root, "scripts/ci-ok.sh")).read()
m = re.search(r'^full_only="([^"]*)"$', plan_script, re.M)
if not m:
    problems.append("scripts/ci-ok.sh has no full_only=\"...\" list")
else:
    full_only = set(m.group(1).split())
    want = "(%s) && needs.changes.outputs.profile == 'full'" % RUN
    if not full_only:
        problems.append("scripts/ci-ok.sh lists no full-only job")
    for name in sorted(full_only - set(jobs)):
        problems.append(f"scripts/ci-ok.sh accepts a skipped `{name}`, which is not a job")
    for name, job in jobs.items():
        condition = str(job.get("if", ""))
        if name in full_only:
            if condition.strip() != want:
                problems.append(f"{name} must skip on the quick profile with `if: {want}`")
            needs = job.get("needs") or []
            needs = [needs] if isinstance(needs, str) else needs
            if "changes" not in needs:
                problems.append(f"{name} is gated on the plan but does not need changes")
        elif "needs.changes.outputs.profile" in condition:
            problems.append(f"{name} is not full-only but is gated on the plan")

# Runner routing: every job takes its runner from its own gate job,
# `<job>-gate`, which asks the runner gate for a class. The gate has the job's
# `needs` and `if`, and the job reads needs.<job>-gate.outputs.runner.
classes = {
    "changes": "linux-x64", "unit": "linux-x64", "vm": "linux-x64-kvm",
    "guest-smoke": "linux-x64-kvm", "images": "linux-x64",
    "test-arm64": "linux-arm64", "oracle-macos": "macos-arm64", "checks": "linux-x64",
    "cli": "linux-x64", "image-safety": "linux-x64", "ci-ok": "linux-x64",
}
# Jobs whose runner is a light Linux one that stays apart from the VM jobs.
gated = "unit checks cli images".split()
# The short checks that share the `checks` job, in the order it runs them, and the chore task(s)
# each runs. Each is its own named step with an id, so a failure shows as that step and the later
# ones still run (`if: ${!cancelled()}`).
CHECKS = {"msrv": ["check:msrv"], "semver": ["check:semver"], "package": ["test:package"],
          "wasm": ["tools:wasm", "test:wasm"], "provenance": ["check:provenance"], "scripts": ["test:scripts"]}
for name, cls in classes.items():
    job = jobs.get(name, {})
    gate_name = name + "-gate"
    gate = jobs.get(gate_name)
    if gate is None:
        problems.append(f"{name} has no {gate_name} job")
        continue
    if gate.get("runs-on") != "antimatter-vps-gate" or gate.get("timeout-minutes") != 1:
        problems.append(f"{gate_name} must run on antimatter-vps-gate with timeout-minutes 1")
    gs = steps(gate)
    if len(gs) != 1 or gs[0].get("id") != "pick" or gs[0].get("run") != f"runner-gate pick {cls}":
        problems.append(f"{gate_name} must have one step, id pick, running `runner-gate pick {cls}`")
    if (gate.get("outputs") or {}).get("runner") != "${{ steps.pick.outputs.runner }}":
        problems.append(f"{gate_name} must publish runner from steps.pick")
    if name != "ci-ok" and gate.get("if") != job.get("if"):
        problems.append(f"{gate_name} must carry the same `if` as {name}")
    expr = "needs." + gate_name + ".outputs.runner"
    want = "${{ " + expr + (" || 'ubuntu-latest'" if name == "ci-ok" else "") + " }}"
    if job.get("runs-on") != want:
        problems.append(f"{name} must run on {want}, not {job.get('runs-on')!r}")
    needs = job.get("needs", [])
    needs = [needs] if isinstance(needs, str) else needs
    if gate_name not in needs:
        problems.append(f"{name} must need {gate_name}")
for name in gated:
    job = jobs.get(name, {})
    needs = job.get("needs", [])
    needs = [needs] if isinstance(needs, str) else needs
    if job.get("strategy", {}).get("matrix"):
        problems.append(f"{name}: matrix legs need separate runner picks")
    st = steps(job)
    install = next((i for i, s in enumerate(st) if s.get("name") == "Install chore"), -1)
    tools = next((i for i, s in enumerate(st) if s.get("name") == "Stock runner tools"), -1)
    if not 0 <= tools < install:
        problems.append(f"{name} must install stock runner tools before chore's checksum check")
    else:
        run = st[tools].get("run", "")
        packages = {"perl"}
        packages.add("build-essential")
        if name in ("unit", "checks"):
            packages.update(("python3-venv", "ripgrep"))
            if not any("pip\" install --quiet PyYAML==6.0.3" in s.get("run", "") for s in st):
                problems.append(f"{name} must install PyYAML")
        if name == "unit":
            packages.add("time")
        if name == "checks":
            packages.update(("pkg-config", "libssl-dev"))
            if not any("actions/setup-node@" in s.get("uses", "") for s in st):
                problems.append("wasm must install Node explicitly")
        call = run.split()
        if (call[:4] != ["bash", "../rust-fs-core/scripts/ci-ensure-packages.sh", "--via", '"$CI_APT_WRAPPER"'] or
                set(call[4:]) != packages or "if" in st[tools]):
            problems.append(f"{name} must check {sorted(packages)} before refreshing apt")
        # Core's copy, run in place: the sibling must be on disk first.
        if not 0 <= core_checkout(st) < tools:
            problems.append(f"{name} must check stock runner tools after the core checkout")
    if not any(
        s.get("uses", "") == "./rust-fs-exfat/.github/actions/rust"
        and str(s.get("with", {}).get("toolchain")) == "1.95.0" for s in st
    ):
        problems.append(f"{name} must bootstrap the pinned Rust toolchain explicitly")
# Check the compiler and lint steps outside the stock-tool checks above.
package_workflows = {**workflows, "release.yml": load(".github/workflows/release.yml")}
compiler_jobs = {
    "ci.yml": ("vm", "test-arm64"),
    "fuzz.yml": ("fuzz",),
    "release.yml": ("publish",),
}
for filename, doc in package_workflows.items():
    package_jobs = doc.get("jobs") or {}
    expected = [(job, "C toolchain for the gated runner", "build-essential")
                for job in compiler_jobs[filename]]
    if filename == "ci.yml":
        expected.append(("test-arm64", "Host tools for lint", "ripgrep"))
    for job, name, packages in expected:
        st = steps(package_jobs.get(job, {}))
        matches = [step for step in st if step.get("name") == name]
        call = f'bash ../rust-fs-core/scripts/ci-ensure-packages.sh --via "$CI_APT_WRAPPER" {packages}'
        if len(matches) != 1 or "if" in matches[0] or call not in matches[0].get("run", "").splitlines():
            problems.append(f"{filename} {job}: {name} must run {call} on all its Linux runners")
        # Core's copy, run in place: the sibling must be on disk first.
        at = next((i for i, step in enumerate(st) if step.get("name") == name), -1)
        if not 0 <= core_checkout(st) < at:
            problems.append(f"{filename} {job}: {name} must run after the core checkout")
    for job, spec in package_jobs.items():
        for step in steps(spec):
            if re.search(r"\bapt(?:-get)?\s+(?:install|update)\b", step.get("run") or ""):
                problems.append(f"{filename} {job}: package setup must use ci-ensure-packages.sh")
    # The script installs as the caller it was given and never elevates on
    # its own, so the workflow around it has to name the escalation: a
    # missing CI_APT_WRAPPER makes `--via` an empty prefix.
    wrapper = str((doc.get("env") or {}).get("CI_APT_WRAPPER", ""))
    if wrapper != "sudo":
        problems.append(f"{filename} must set CI_APT_WRAPPER to sudo, not {wrapper!r}")

# 8. THE RELEASE GATE IS THE BRANCH GATE: release.yml calls ci.yml on the
# tag's commit and keeps no test job of its own, and ci.yml is callable. A
# release gate copied beside the branch gate drifts, and checks less while
# still reporting green.
release = package_workflows["release.yml"]
release_jobs = release.get("jobs") or {}
gate = release_jobs.get("ci") or {}
if gate.get("uses") != "./.github/workflows/ci.yml":
    problems.append("release.yml's gate must call ./.github/workflows/ci.yml")
if "workflow_call" not in triggers(ci):
    problems.append("ci.yml is not callable, so release.yml cannot run it")
for name in ("test", "test-macos"):
    if name in release_jobs:
        problems.append(f"release.yml keeps its own {name} job beside the call to ci.yml")

for wf_name, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        for s in steps(job):
            if "runner-gate.antimatter-studios.com" in str(s.get("run", "")):
                problems.append(f"{wf_name} {jname} still picks a runner by hand")
def is_resource_step(step):
    """The sampler and the report every job runs (every-job-reports-its-resources.sh
    guards them). They time and measure the job, so they are not part of what it checks."""
    run = str(step.get("run", ""))
    return (run.endswith("job-memory.sh start") or run.endswith("job-memory.sh report 4096")
            or run.endswith("report-peak-memory.sh"))
def without_run_gate(condition):
    """The job's condition, less the run-pipeline gate in front of it. The gate
    decides whether a runner is allocated, not whether the job runs for a
    change: a draft pull request is not a CI plan anything is judged on."""
    if condition == RUN:
        return None
    prefix = "(%s) && (" % RUN
    if str(condition).startswith(prefix) and str(condition).endswith(")"):
        return str(condition)[len(prefix):-1]
    return condition
def image_safety_problem(job):
    condition = without_run_gate(job["if"]) if "if" in job else None
    if condition is not None:
        return "image-safety must run on every CI plan"
    if "continue-on-error" in job:
        return "image-safety job must not set continue-on-error"
    for step in steps(job):
        if "continue-on-error" in step:
            return "image-safety step must not set continue-on-error"
        if "if" in step and not is_resource_step(step):
            return "image-safety step condition can skip a required check"
    if not any(step.get("run") == "bash scripts/test-image-safety.sh" for step in steps(job)):
        return "ci.yml must run the image-safety test in its required image-safety job"
    return None

image_safety = jobs.get("image-safety", {})
if problem := image_safety_problem(image_safety):
    problems.append(problem)
else:
    for scope, key, value in (("job", "continue-on-error", True),
                              ("test step", "continue-on-error", True),
                              ("test step", "if", False)):
        changed = copy.deepcopy(image_safety)
        target = changed if scope == "job" else next(
            step for step in steps(changed) if step.get("run") == "bash scripts/test-image-safety.sh"
        )
        target[key] = value
        if image_safety_problem(changed) is None:
            problems.append(f"image-safety contract accepts {key} on the {scope}")

# 3. Every job runs chore tasks: the ones its header line names.
required = {
    "unit": ["build", "test:unit", "lint"],
    "images": ["test:images"],
    "test-arm64": ["lint", "build", "test:unit", "test:images"],
    "oracle-macos": ["build", "test:unit", "test:images", "test:oracle-macos"],
    "vm": ["siblings", "tools", "fixtures", "test:oracle", "test:kernel", "test:third"],
    "guest-smoke": ["siblings"],
    "checks": [t for ts in CHECKS.values() for t in ts],
    "cli": ["cli:install", "test:cli"],
}
# The vm job hands its fixtures on before its oracles run, and makes the
# runner's exfatprogs unusable before any of them, as the fixtures and test
# jobs did when they were two.
vm_steps = steps(jobs.get("vm", {}))
vm_tasks = [chore_tasks(s.get("run")) for s in vm_steps]
built = next((i for i, ts in enumerate(vm_tasks) if "fixtures" in ts), None)
handed = next((i for i, s in enumerate(vm_steps) if upload_step(s)
               and (s.get("with") or {}).get("name") == "fixtures"), None)
poisoned = next((i for i, s in enumerate(vm_steps) if "exfatprogs unusable" in str(s.get("name", ""))), None)
first_oracle = next((i for i, ts in enumerate(vm_tasks) if "test:oracle" in ts), None)
if None in (built, handed, poisoned, first_oracle) or not built < handed < first_oracle or not poisoned < first_oracle:
    problems.append("the vm job must build the fixtures, upload them, and poison the runner's exfatprogs before its oracles")
for name in ("images", "test-arm64", "oracle-macos"):
    for job_name in (name, name + "-gate"):
        needs = jobs.get(job_name, {}).get("needs", [])
        needs = [needs] if isinstance(needs, str) else needs
        if "vm" not in needs:
            problems.append(f"{job_name} must need vm, which builds the fixtures artifact")

for name, tasks in required.items():
    job = jobs.get(name)
    if job is None:
        problems.append(f"ci.yml has no `{name}` job")
        continue
    ran = [t for s in steps(job) for t in chore_tasks(s.get("run"))]
    if ran != tasks:
        problems.append(f"job `{name}` runs chore {ran}, not {tasks}")
    if "timeout-minutes" not in job:
        problems.append(f"job `{name}` has no timeout-minutes")
if (jobs.get("oracle-macos-gate", {}).get("steps") or [{}])[0].get("run") != "runner-gate pick macos-arm64":
    problems.append("oracle-macos does not run on macOS, where newfs_exfat and fsck_exfat are")
if (jobs.get("test-arm64-gate", {}).get("steps") or [{}])[0].get("run") != "runner-gate pick linux-arm64":
    problems.append("test-arm64 does not run on an aarch64 runner")

unit_runs = [s.get("run") or "" for s in steps(jobs.get("unit", {}))]
guard = next((i for i, r in enumerate(unit_runs) if "test-disks/*.img" in r and "exit 1" in r), None)
tier = next((i for i, r in enumerate(unit_runs) if "test:unit" in chore_tasks(r)), None)
if guard is None or tier is None or guard > tier:
    problems.append("the unit job does not refuse fixture images before its tier runs")

wasm_runs = [s.get("run") or "" for s in steps(jobs.get("checks", {}))]
build = next((i for i, r in enumerate(wasm_runs) if r.strip() ==
              "cargo test --locked --target wasm32-unknown-unknown --test wasm --no-run"), None)
tools = next((i for i, r in enumerate(wasm_runs) if "tools:wasm" in chore_tasks(r)), None)
tier = next((i for i, r in enumerate(wasm_runs) if "test:wasm" in chore_tasks(r)), None)
if build is None or tools is None or tier is None or not tools < build < tier:
    problems.append("the wasm check must build its test after tools and before the tier")

for wf, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        for s in steps(job):
            for t in chore_tasks(s.get("run")):
                if t not in chores and t.split(":")[0] not in included:
                    problems.append(f"{wf} {jname} runs `chore {t}`, which chores.yml does not have")

# 3b. THE SHORT CHECKS SHARE ONE JOB, AND NONE HIDES ANOTHER. Each is a named step with its own id,
# running its task(s); a later check runs after an earlier one failed (`if: ${{ !cancelled() }}`,
# no continue-on-error), and a last step fails the job unless every check's outcome is `success`
# (a skipped step is not one). The merged jobs are not also left behind as jobs of their own.
checks_job = jobs.get("checks") or {}
cst = steps(checks_job)
installs = [s for s in cst if "install-chore" in str(s.get("uses", ""))]
if len(installs) != 1:
    problems.append(f"the checks job installs chore {len(installs)} times, not once, through core's action")
for cid, tasks in CHECKS.items():
    hit = [s for s in cst if s.get("id") == cid]
    if len(hit) != 1:
        problems.append(f"checks has {len(hit)} steps with id `{cid}`, not one")
        continue
    if [t for t in chore_tasks(hit[0].get("run")) if t in tasks][-1:] != tasks[-1:]:
        problems.append(f"checks step `{cid}` does not run `chore {tasks[-1]}`")
    cond = re.sub(r"\s+", "", str(hit[0].get("if", "")).replace("${{", "").replace("}}", ""))
    if cond != "!cancelled()":
        problems.append(f"checks step `{cid}` runs on `{hit[0].get('if')}`, not `${{{{ !cancelled() }}}}`: a failed earlier check would hide it")
    if "continue-on-error" in hit[0] or "continue-on-error" in checks_job:
        problems.append(f"checks `{cid}` sets continue-on-error: a failed check would not fail the job")
verdict = [s for s in cst if "outcome" in str(s.get("env", "")) and "success" in str(s.get("run", ""))]
if len(verdict) != 1 or str(verdict[0].get("if", "")).replace("${{", "").replace("}}", "").strip() != "!cancelled()":
    problems.append("checks has no last step that fails the job unless every check's outcome is success")
elif any(f"steps.{cid}.outcome" not in str(verdict[0].get("env", "")) for cid in CHECKS):
    problems.append("the checks verdict step does not read every check's outcome")
elif [s for s in cst if not is_resource_step(s)][-1] is not verdict[0]:
    problems.append("the checks verdict step is not the last step")
# Every command the six old jobs ran is still run, and exactly once, in the checks job.
runs_text = "\n".join(str(s.get("run", "")) for s in cst)
for what, count in (
    ("cargo test --locked --target wasm32-unknown-unknown --test wasm --no-run", 1),
    ('pip" install --quiet PyYAML==6.0.3', 1),
):
    n = runs_text.count(what)
    if n != count:
        problems.append(f"the checks job runs `{what}` {n} times, not {count}")
for cid, tasks in CHECKS.items():
    for t in tasks:
        n = sum(chore_tasks(s.get("run")).count(t) for s in cst)
        if n != 1:
            problems.append(f"the checks job runs `chore {t}` {n} times, not once")
for gone in CHECKS:
    if gone in jobs or gone + "-gate" in jobs:
        problems.append(f"`{gone}` is still a job of its own beside the checks job")

# 4. Every upload uses the shared action, and tier-log uploads wait for their tier.
def tier_log_upload_problems(docs):
    bad = []
    for wf, doc in docs.items():
        for jname, job in (doc.get("jobs") or {}).items():
            st = steps(job)
            ids = [s.get("id") for s in st]
            for s in st:
                uses = str(s.get("uses", ""))
                if "upload-artifact" in uses and not upload_step(s):
                    bad.append(f"{wf} {jname}: uploads directly with {uses!r}; use {CORE_UPLOAD}")
                if upload_step(s) and "continue-on-error" in s:
                    bad.append(f"{wf} {jname}: an upload step sets continue-on-error")
            uploads = [i for i, s in enumerate(st)
                       if upload_step(s)
                       and "tmp/logs" in str((s.get("with") or {}).get("path", ""))]
            # The guest smoke writes its log from a script, not from a chore
            # tier: its upload still has to wait for that step and keep the log.
            smoke_at = next((i for i, s in enumerate(st)
                             if s.get("run", "").strip() == "bash scripts/guest-smoke.sh"), None)
            if jname == "guest-smoke":
                if smoke_at is None:
                    bad.append(f"{wf} {jname}: no step runs scripts/guest-smoke.sh")
                    continue
                if not uploads:
                    bad.append(f"{wf} {jname} runs the guest smoke and keeps no log")
                for i in uploads:
                    s = st[i]
                    cond = re.sub(r"\s+", "", str(s.get("if", "")).replace("${{", "").replace("}}", ""))
                    if cond != "always()":
                        bad.append(f"{wf} {jname}: the smoke's log upload runs on `{s.get('if')}`, not `always()`")
                    if smoke_at > i:
                        bad.append(f"{wf} {jname}: the smoke's log upload comes before the smoke")
                    w = s.get("with") or {}
                    if w.get("if-no-files-found") != "error" or w.get("name") != f"tier-logs-{jname}":
                        bad.append(f"{wf} {jname}: the smoke's log is not uploaded as tier-logs-{jname} "
                                   "refusing an empty path")
                continue
            # A job runs one tier, id `tier`; the `checks` job runs several, each under its own id.
            tier_ids = ["package", "semver", "wasm", "scripts"] if jname == "checks" else ["tier"]
            tier_at = ids.index("tier") if "tier" in ids else None
            for tid in (tier_ids if jname == "checks" else ([] if tier_at is None else ["tier"])):
                at = ids.index(tid) if tid in ids else None
                if at is None:
                    bad.append(f"{wf} {jname}: no step with id `{tid}`")
                    continue
                tasks = chore_tasks(st[at].get("run"))
                if not tasks or not writes_tier_log(tasks[-1]):
                    bad.append(f"{wf} {jname}: the step with id `{tid}` runs no task that writes a tier log")
            if (tier_at is not None or jname == "checks") and not uploads:
                bad.append(f"{wf} {jname} runs a tier and keeps no tier log")
            for i in uploads:
                s = st[i]
                cond = re.sub(r"\s+", "", str(s.get("if", "")).replace("${{", "").replace("}}", ""))
                m = re.fullmatch(r"always\(\)&&steps\.([a-z0-9-]+)\.outcome!='skipped'", cond)
                tid = m.group(1) if m else None
                if tid is None or (jname != "checks" and tid != "tier") or (jname == "checks" and tid not in tier_ids):
                    bad.append(f"{wf} {jname}: a tier-log upload runs on `{s.get('if')}`, "
                               "not `always() && steps.<tier id>.outcome != 'skipped'`")
                    tid = tid or "tier"
                if tid not in ids or ids.index(tid) > i:
                    bad.append(f"{wf} {jname}: a tier-log upload comes before its step with id `{tid}`")
                w = s.get("with") or {}
                if w.get("if-no-files-found") != "error":
                    bad.append(f"{wf} {jname}: a tier-log upload does not refuse an empty path")
                want = "tier-logs-fuzz" if wf == "fuzz.yml" else (f"tier-logs-{tid}" if jname == "checks" else f"tier-logs-{jname}")
                if w.get("name") != want:
                    bad.append(f"{wf} {jname}: the tier logs are uploaded as {w.get('name')!r}, not {want!r}")
    return bad

problems += tier_log_upload_problems(workflows)
# The guard refuses both a direct upload and a tier job that keeps no log.
def is_any_upload(step):
    return "upload-artifact" in str(step.get("uses", ""))

direct = copy.deepcopy(ci)
unit_upload = next(s for s in steps(direct["jobs"]["unit"]) if is_any_upload(s))
unit_upload["uses"] = "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02"
if not any("uploads directly" in p
           for p in tier_log_upload_problems({"ci.yml": direct, "fuzz.yml": fuzz})):
    problems.append("the upload guard accepts a direct actions/upload-artifact")
missing = copy.deepcopy(ci)
missing["jobs"]["unit"]["steps"] = [s for s in steps(missing["jobs"]["unit"]) if not is_any_upload(s)]
if not any("keeps no tier log" in p
           for p in tier_log_upload_problems({"ci.yml": missing, "fuzz.yml": fuzz})):
    problems.append("the upload guard accepts a tier job that keeps no tier log")

# 5. fuzz.yml.
fjob = (fuzz.get("jobs") or {}).get("fuzz") or {}
repro = [s for s in steps(fjob) if upload_step(s)
         and (s.get("with") or {}).get("name") == "fuzz-artifacts"]
if not repro:
    problems.append("fuzz.yml uploads no fuzz-artifacts")
else:
    cond = re.sub(r"\s+", "", str(repro[0].get("if", "")))
    if "failure()" not in cond or "cancelled()" not in cond:
        problems.append("fuzz.yml keeps its reproducers on "
                        f"`{repro[0].get('if')}`, not `failure() || cancelled()`")
fuzz_all = open(os.path.join(root, "scripts/fuzz-all.sh")).read()
m = re.search(r"^total_budget=(\d+)$", fuzz_all, re.M)
timeout = fjob.get("timeout-minutes")
if not m or not isinstance(timeout, int):
    problems.append("scripts/fuzz-all.sh sets no total_budget, or fuzz.yml's job no timeout-minutes")
elif int(m.group(1)) + 30 * 60 > timeout * 60:
    problems.append(f"fuzz-all.sh may fuzz {m.group(1)}s, which with 1800s for the builds "
                    f"does not fit fuzz.yml's {timeout} minutes")
# CI already runs these tests in the individual tiers.
if "suite-in-vm" in jobs or os.path.exists(".github/workflows/guest-suite.yml"):
    problems.append("CI must not run the duplicate guest suite")
for workflow in workflows.values():
    for job in workflow.get("jobs", {}).values():
        if any("test:vm" in chore_tasks(step.get("run")) for step in steps(job)):
            problems.append("chore test:vm is reserved for local runs")
# THE IN-GUEST PATH IS STILL CHECKED, WITHOUT THE SUITE. The guest suite left
# CI because its tests repeat the jobs above; `guest-smoke` is what is left: one
# boot and the repository's guest tooling answering.
smoke_steps = steps(jobs.get("guest-smoke", {}))
if not any(s.get("run", "").strip() == "bash scripts/guest-smoke.sh" for s in smoke_steps):
    problems.append("the guest-smoke job must run scripts/guest-smoke.sh, which boots the guest "
                    "and fails naming the check that stopped answering")
if not os.access(os.path.join(root, "scripts/guest-smoke.sh"), os.X_OK):
    problems.append("scripts/guest-smoke.sh must exist and be executable")
if jobs.get("guest-smoke", {}).get("name", "") != "guest smoke (the guest boots and the guest tooling answers)":
    problems.append("the guest-smoke job must name what it checks")
for task in ("test:vm",):
    if any(task in chore_tasks(step.get("run")) for step in smoke_steps):
        problems.append("the guest-smoke job must not run `chore test:vm`: the suite in the guest "
                        "repeats every test the jobs above run")
if set(triggers(fuzz)) - {"schedule", "workflow_dispatch"}:
    problems.append("fuzz.yml runs on more than its schedule and dispatch: a fresh finding "
                    "would fail an unrelated pull request")

# 6. No run: interpolates an input.
for wf, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        for s in steps(job):
            if re.search(r"\$\{\{[^}]*\b(inputs|github\.event\.inputs)\.", s.get("run") or ""):
                problems.append(f"{wf} {jname}: step {s.get('name')!r} interpolates an input into run:")

# 7. The unit budget. A slow runner adds a "has been running for over 60
# seconds" notice to a run that passes. macOS prints the most: 576 lines /
# 34,374 bytes quiet (CI run 45587465362) and 577 / 34,491 with one 117-byte
# notice (CI run 45364114462). Three notices have been recorded in one run,
# and timing digits get 40 bytes.
quiet_lines, quiet_bytes, notices, notice_bytes, digit_bytes = 576, 34374, 3, 117, 40
unit_cmds = "\n".join(c for c in (chores.get("test:unit") or {}).get("cmds", []) if isinstance(c, str))
row = re.search(r"tier\.sh\b.*? unit unit (\d+) (\d+) -- ", unit_cmds)
with open(os.path.join(root, "docs/TESTING.md")) as f:
    stated = re.search(r"^\| unit \|[^|]*\| (\d+) lines, (\d+) bytes\b", f.read(), re.M)
if not row:
    problems.append("chores.yml test:unit runs no `tier.sh ... unit unit LINES BYTES` row")
else:
    lines, size = map(int, row.groups())
    if not stated or stated.groups() != row.groups():
        problems.append(f"docs/TESTING.md states the unit budget as {stated and stated.groups()}, "
                        f"chores.yml sets {row.groups()}")
    if lines < quiet_lines + notices or size < quiet_bytes + notices * notice_bytes + digit_bytes:
        problems.append(f"the unit budget {lines} lines / {size} bytes does not hold a quiet macOS run "
                        f"({quiet_lines} / {quiet_bytes}) with {notices} slow-test notices")

if problems:
    sys.exit("\n".join("FAIL  " + p for p in problems))
PY

echo "ci profile: every job runs its chore tasks, ci-ok judges every job, and tier logs wait for their tier"
