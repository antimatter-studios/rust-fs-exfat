#!/usr/bin/env bash
# Every job reports what it held: its cgroup's memory peak and the disk it
# read and wrote (#642, #700), and every guest boot waits for the host's
# memory instead of failing at once (#340).
#
# The sampler is a step of its own so it outlives every other step, and the
# report is guarded by !cancelled() so the reading survives a failed job --
# which is the run worth measuring.
#
# EVERY JOB THAT CHECKS THE REPOSITORY OUT, not only the ones that run tests.
# A job's cost is not predicted by its name: `fixtures` writes a 3 GiB image
# and runs no test, and a guest job is not the only one that can hold 4 GiB.
# A job that calls another workflow has no steps of its own, and a gate job
# that only picks a runner has no checkout either, so neither can run the
# scripts -- both are measured once where the work actually runs.
#
# Each such job carries the job-memory pair: `scripts/job-memory.sh start`
# after the checkout that provides it, and `scripts/job-memory.sh report`
# after it, which stops the sampler and fails a job over 4 GiB. A start with
# no report leaves the job unjudged, so the pair is checked as a pair, in
# order, and the report's limit must not be raised past 4096 MiB.
#
# A workflow that sizes the shared guest (FLTH_SHARED_MEMORY) boots one, and
# sets FLTH_HOST_MEMORY_WAIT_SECONDS to a positive whole number, as the
# family's other workflows do (rust-fs-xfs #736, ext4 #762, harness #393).
#
# The checks run first on mutated copies of the real workflows, each of
# which must be refused, and then on the real ones.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
cd "$REPO"

check() { # check WORKFLOW_DIR: exit 0 when every rule holds
    python3 - "$1" <<'PY'
import glob, os, pathlib, re, sys, yaml
bad=[]
for path in sorted(glob.glob(os.path.join(sys.argv[1], '*.yml'))):
    doc=yaml.safe_load(pathlib.Path(path).read_text())
    if not isinstance(doc, dict): continue
    env=doc.get('env') or {}
    if 'FLTH_SHARED_MEMORY' in env:
        wait=str(env.get('FLTH_HOST_MEMORY_WAIT_SECONDS', ''))
        if not re.fullmatch(r'[0-9]+', wait) or int(wait) == 0:
            bad.append(f'{path}: boots a guest but sets no FLTH_HOST_MEMORY_WAIT_SECONDS')
    for name, job in (doc.get('jobs') or {}).items():
        if 'uses' in job:
            continue
        steps=job.get('steps') or []
        # The scripts come from the checkout: without one there is nothing to run.
        if not any(str(step.get('uses','')).startswith('actions/checkout') for step in steps):
            continue
        runs=[str(step.get('run','')) for step in steps]
        start=[i for i, r in enumerate(runs) if 'job-memory.sh start' in r]
        report=[i for i, r in enumerate(runs) if 'job-memory.sh report' in r]
        if not start:
            bad.append(f'{path} job {name}: no "Sample the memory the job holds" step')
        if not report:
            bad.append(f'{path} job {name}: no "Memory the job held" step (job-memory.sh report)')
        elif start and report[-1] < start[0]:
            bad.append(f'{path} job {name}: job-memory.sh report comes before its start')
        for i in report:
            m=re.search(r'job-memory\.sh report\s+([0-9]+)', runs[i])
            if m and int(m.group(1)) > 4096:
                bad.append(f'{path} job {name}: job-memory.sh report allows {m.group(1)} MiB, over 4096')
        if not any('report-peak-memory.sh' in r for r in runs):
            bad.append(f'{path} job {name}: no "Report what the job held" step')
if bad:
    print('\n'.join(bad), file=sys.stderr)
sys.exit(bool(bad))
PY
}

scratch="$(mktemp -d "${TMPDIR:-/tmp}/every-job-reports.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

# One line for every refusal, not one per refusal: the tier prints each
# test's `== name` line and its verdict, so four extra lines here are what
# took this tier from 68 to 73 lines against a 64-line budget. The names
# are still all named, and a mutation the checks accept fails loudly with
# the rule it broke.
refused=()

# mutate NAME PYTHON: a copy of the workflows with one change, which the
# checks must refuse. PYTHON edits `t`, the text of ci.yml.
mutate() {
    local name="$1" edit="$2" dir="$scratch/$1"
    mkdir -p "$dir"
    cp .github/workflows/*.yml "$dir/"
    python3 - "$dir/ci.yml" "$edit" <<'PY'
import pathlib, sys
p=pathlib.Path(sys.argv[1]); t=p.read_text()
before=t
exec(sys.argv[2])
if t == before: sys.exit(f'mutation left ci.yml unchanged')
p.write_text(t)
PY
    if check "$dir" 2>"$dir.err"; then
        echo "not ok: the checks accepted ci.yml with $name" >&2
        exit 1
    fi
    refused+=("$name")
}

mutate "a job's report step removed" \
    "t=t.replace('        run: scripts/job-memory.sh report 4096\n', '        run: \"true\"\n', 1)"
mutate "a job's report limit raised" \
    "t=t.replace('job-memory.sh report 4096', 'job-memory.sh report 8192', 1)"
mutate "a job's start step removed" \
    "t=t.replace('        run: scripts/job-memory.sh start\n', '        run: \"true\"\n', 1)"
mutate "the host-memory wait removed" \
    "import re; t=re.sub(r'(?m)^  FLTH_HOST_MEMORY_WAIT_SECONDS:.*\n', '', t)"
mutate "the host-memory wait set to 0" \
    "import re; t=re.sub(r'(?m)^(  FLTH_HOST_MEMORY_WAIT_SECONDS:).*$', r'\1 \"0\"', t)"

echo "ok: refused ${#refused[@]} mutated workflows: ${refused[*]}"
check .github/workflows
echo "every-job-reports-its-resources: all checks passed"
