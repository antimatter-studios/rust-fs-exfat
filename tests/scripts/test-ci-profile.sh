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
#   4. A tier-log upload waits for its tier: `if: always() &&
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

def triggers(doc):
    t = doc.get("on", doc.get(True)) or {}
    if isinstance(t, str):
        return {t: None}
    if isinstance(t, list):
        return {k: None for k in t}
    return t

def steps(job):
    return job.get("steps") or []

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
    # Behind the draft switch (tests/scripts/test-ci-draft-switch.sh): false
    # on a draft pull request, and the superseded-run condition on every
    # other run.
    ready = "github.event_name != 'pull_request' || !github.event.pull_request.draft"
    if str(ok.get("if", "")).strip() != "(%s) && (%s)" % (ready, superseded):
        problems.append("ci-ok does not carry the draft switch and ci-gate's superseded-run condition `if: (%s) && (%s)`" % (ready, superseded))
    needs = ok.get("needs") or []
    needs = [needs] if isinstance(needs, str) else needs
    others = sorted(j for j in jobs if j != "ci-ok")
    if sorted(needs) != others:
        problems.append(f"ci-ok needs {sorted(needs)}, not every other job {others}")
    non_gating = str((ci.get("env") or {}).get("CI_GATE_NON_GATING", "")).split()
    script = open(os.path.join(root, "scripts/ci-ok.sh")).read()
    m = re.search(r'^all="([^"]*)"$', script, re.M)
    listed = sorted((m.group(1) if m else "").split())
    judged = sorted(j for j in needs if j not in non_gating)
    if non_gating != ["ci-ok-gate"]:
        problems.append(f"CI_GATE_NON_GATING must be exactly ci-ok-gate, not {non_gating}")
    if listed != judged:
        problems.append(f"scripts/ci-ok.sh judges {listed}, but ci-ok needs {judged} (besides {non_gating})")
    text = yaml.safe_dump(steps(ok))
    if not re.search(r"(?i)tojson\(\s*needs\s*\)", text) or "scripts/ci-ok.sh" not in text:
        problems.append("ci-ok does not hand toJSON(needs) to scripts/ci-ok.sh")

# Runner routing: every job takes its runner from its own gate job,
# `<job>-gate`, which asks the runner gate for a class. The gate has the job's
# `needs` and `if`, and the job reads needs.<job>-gate.outputs.runner.
classes = {
    "changes": "linux-x64", "unit": "linux-x64", "vm": "linux-x64-kvm",
    "images": "linux-x64",
    "test-arm64": "linux-arm64", "oracle-macos": "macos-arm64", "package": "linux-x64",
    "semver": "linux-x64", "msrv": "linux-x64", "wasm": "linux-x64", "cli": "linux-x64", "image-safety": "linux-x64",
    "provenance": "linux-x64", "scripts": "linux-x64", "ci-ok": "linux-x64",
}
# Jobs whose runner is a light Linux one that stays apart from the VM jobs.
gated = "unit msrv package provenance scripts semver cli wasm images".split()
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
    if gate.get("if") != job.get("if"):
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
        if name not in ("provenance", "scripts"):
            packages.add("build-essential")
        if name in ("unit", "scripts"):
            packages.update(("python3-venv", "ripgrep"))
            if not any("pip\" install --quiet PyYAML==6.0.3" in s.get("run", "") for s in st):
                problems.append(f"{name} must install PyYAML")
        if name == "provenance":
            packages.add("ripgrep")
        if name == "wasm":
            packages.update(("pkg-config", "libssl-dev"))
            if not any("actions/setup-node@" in s.get("uses", "") for s in st):
                problems.append("wasm must install Node explicitly")
        call = run.split()
        if (call[:2] != ["bash", "scripts/ci-ensure-packages.sh"] or
                set(call[2:]) != packages or "if" in st[tools]):
            problems.append(f"{name} must check {sorted(packages)} before refreshing apt")
    if name not in ("provenance", "scripts") and not any(
        "dtolnay/rust-toolchain@" in s.get("uses", "")
        and str(s.get("with", {}).get("toolchain")) == "1.95.0" for s in st
    ):
        problems.append(f"{name} must bootstrap the pinned Rust toolchain explicitly")
# Check the compiler and lint steps outside the stock-tool checks above.
package_workflows = {**workflows, "release.yml": load(".github/workflows/release.yml")}
compiler_jobs = {
    "ci.yml": ("vm", "test-arm64", "provenance", "scripts"),
    "fuzz.yml": ("fuzz",),
    "release.yml": ("test", "publish"),
}
for filename, doc in package_workflows.items():
    package_jobs = doc.get("jobs") or {}
    expected = [(job, "C toolchain for the gated runner", "build-essential")
                for job in compiler_jobs[filename]]
    if filename == "ci.yml":
        expected.append(("test-arm64", "Host tools for lint", "ripgrep"))
    for job, name, packages in expected:
        matches = [step for step in steps(package_jobs.get(job, {})) if step.get("name") == name]
        call = f"bash scripts/ci-ensure-packages.sh {packages}"
        if len(matches) != 1 or "if" in matches[0] or call not in matches[0].get("run", "").splitlines():
            problems.append(f"{filename} {job}: {name} must run {call} on all its Linux runners")
    for job, spec in package_jobs.items():
        for step in steps(spec):
            if re.search(r"\bapt(?:-get)?\s+(?:install|update)\b", step.get("run") or ""):
                problems.append(f"{filename} {job}: package setup must use ci-ensure-packages.sh")

for wf_name, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        for s in steps(job):
            if "runner-gate.antimatter-studios.com" in str(s.get("run", "")):
                problems.append(f"{wf_name} {jname} still picks a runner by hand")
def image_safety_problem(job):
    if "if" in job:
        return "image-safety must run on every CI plan"
    if "continue-on-error" in job:
        return "image-safety job must not set continue-on-error"
    for step in steps(job):
        if "continue-on-error" in step:
            return "image-safety step must not set continue-on-error"
        if "if" in step:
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
    # One guest for every VM tier: its setup is paid once, not three times.
    "vm": ["siblings", "tools", "fixtures", "test:oracle", "test:kernel", "test:third", "test:vm"],
    "package": ["test:package"],
    "semver": ["check:semver"],
    "msrv": ["check:msrv"],
    "wasm": ["tools:wasm", "test:wasm"],
    "cli": ["cli:install", "test:cli"],
    "provenance": ["check:provenance"],
    "scripts": ["test:scripts"],
}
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

# The vm job hands its fixtures on before its oracles run, and makes the
# runner's exfatprogs unusable before any of them, as the fixtures and test
# jobs did when they were two.
vm_steps = steps(jobs.get("vm", {}))
vm_tasks = [chore_tasks(s.get("run")) for s in vm_steps]
built = next((i for i, ts in enumerate(vm_tasks) if "fixtures" in ts), None)
handed = next((i for i, s in enumerate(vm_steps) if "upload-artifact" in str(s.get("uses", ""))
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

unit_runs = [s.get("run") or "" for s in steps(jobs.get("unit", {}))]
guard = next((i for i, r in enumerate(unit_runs) if "test-disks/*.img" in r and "exit 1" in r), None)
tier = next((i for i, r in enumerate(unit_runs) if "test:unit" in chore_tasks(r)), None)
if guard is None or tier is None or guard > tier:
    problems.append("the unit job does not refuse fixture images before its tier runs")

wasm_runs = [s.get("run") or "" for s in steps(jobs.get("wasm", {}))]
build = next((i for i, r in enumerate(wasm_runs) if r.strip() ==
              "cargo test --locked --target wasm32-unknown-unknown --test wasm --no-run"), None)
tools = next((i for i, r in enumerate(wasm_runs) if "tools:wasm" in chore_tasks(r)), None)
tier = next((i for i, r in enumerate(wasm_runs) if "test:wasm" in chore_tasks(r)), None)
if build is None or tools is None or tier is None or not tools < build < tier:
    problems.append("the wasm job must build its test after tools and before the tier")

for wf, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        for s in steps(job):
            for t in chore_tasks(s.get("run")):
                if t not in chores and t.split(":")[0] not in included:
                    problems.append(f"{wf} {jname} runs `chore {t}`, which chores.yml does not have")

# 4. Tier-log uploads wait for their tier.
for wf, doc in workflows.items():
    for jname, job in (doc.get("jobs") or {}).items():
        st = steps(job)
        ids = [s.get("id") for s in st]
        uploads = [i for i, s in enumerate(st)
                   if "upload-artifact" in str(s.get("uses", ""))
                   and "tmp/logs" in str((s.get("with") or {}).get("path", ""))]
        tier_at = ids.index("tier") if "tier" in ids else None
        if tier_at is not None:
            tasks = chore_tasks(st[tier_at].get("run"))
            if not tasks or not writes_tier_log(tasks[0]):
                problems.append(f"{wf} {jname}: the step with id `tier` runs no task that writes a tier log")
            if not uploads:
                problems.append(f"{wf} {jname} runs a tier and keeps no tier log")
        for i in uploads:
            s = st[i]
            cond = re.sub(r"\s+", "", str(s.get("if", "")).replace("${{", "").replace("}}", ""))
            if cond != "always()&&steps.tier.outcome!='skipped'":
                problems.append(f"{wf} {jname}: a tier-log upload runs on `{s.get('if')}`, "
                                "not `always() && steps.tier.outcome != 'skipped'`")
            if tier_at is None or tier_at > i:
                problems.append(f"{wf} {jname}: a tier-log upload comes before any step with id `tier`")
            w = s.get("with") or {}
            if w.get("if-no-files-found") != "error":
                problems.append(f"{wf} {jname}: a tier-log upload does not refuse an empty path")
            want = "tier-logs-fuzz" if wf == "fuzz.yml" else f"tier-logs-{jname}"
            if w.get("name") != want:
                problems.append(f"{wf} {jname}: the tier logs are uploaded as {w.get('name')!r}, not {want!r}")

# 5. fuzz.yml.
fjob = (fuzz.get("jobs") or {}).get("fuzz") or {}
repro = [s for s in steps(fjob) if "upload-artifact" in str(s.get("uses", ""))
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
