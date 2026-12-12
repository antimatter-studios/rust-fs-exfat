#!/usr/bin/env bash
# Every job reports what it held: its cgroup's memory peak and the disk it
# read and wrote (#642, #700).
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
# A GUARD THAT CANNOT FAIL IS NO GUARD. Each rule below runs first on a
# mutated copy of the real ci.yml, which it must refuse -- a job with its
# report step removed, with its report step unguarded, with the report before
# the sampler that measures it, with the sampler before the checkout that
# provides the script -- and then on the real workflows, which must pass. The
# mutation is refused only when the rule it breaks is the one that catches it.
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
cd "$REPO"

fails=0
ok()   { echo "ok $*"; }
fail() { echo "not ok $*" >&2; fails=$(( fails + 1 )); }

command -v python3 >/dev/null 2>&1 || fail "python3 is required"
python3 -c 'import yaml' 2>/dev/null ||
    fail "the python3 yaml module is required (pip install PyYAML)"

# check WORKFLOW_DIR: exit 0 when every job in it reports its resources.
#
# The order is the rule, not only the presence: the sampler reads
# scripts/job-memory.sh, so it comes after the checkout that provides it (a
# sampler before one exits 127 and the job is measured by nothing), and the
# report comes after the sampler, or the sampler is never stopped and the
# reading is lost. The report's `if:` is what keeps it running in the job
# worth measuring -- GitHub's default `success()` skips it after a failed step
# -- so it names `cancelled()` (as every job here writes) or `always()`.
check() {
    python3 - "$1" <<'PY'
import glob, pathlib, sys, yaml
bad=[]
def checkouts(step):
    return str(step.get('uses','')).startswith('actions/checkout')
def dir_of(step):
    return str((step.get('with') or {}).get('path',''))
for path in sorted(glob.glob(sys.argv[1] + '/*.yml')):
    doc=yaml.safe_load(pathlib.Path(path).read_text())
    if not isinstance(doc, dict): continue
    for name, job in (doc.get('jobs') or {}).items():
        if 'uses' in job:
            continue
        steps=job.get('steps') or []
        # The scripts come from the checkout: without one there is nothing to run.
        if not any(checkouts(step) for step in steps):
            continue

        runs=[str(step.get('run','')) for step in steps]
        start=[i for i, r in enumerate(runs) if 'job-memory.sh start' in r]
        report=[i for i, r in enumerate(runs) if 'report-peak-memory.sh' in r]
        # The checkout of this repository, not the sibling's beside it.
        own=[i for i, step in enumerate(steps) if checkouts(step) and dir_of(step) != 'rust-fs-core']
        measured=[]
        if not start:
            bad.append(f'{path} job {name}: no "Sample the memory the job holds" step')
        elif own and start[0] < max(own):
            bad.append(f'{path} job {name}: job-memory.sh start comes before the checkout that provides it')
        else:
            measured.append(start[0])
        if not report:
            bad.append(f'{path} job {name}: no "Report what the job held" step')
        elif start and report[0] < start[0]:
            bad.append(f'{path} job {name}: the report comes before the sampler it stops')
        else:
            kept=str(steps[report[0]].get('if',''))
            if 'false' in kept:
                bad.append(f'{path} job {name}: the report never runs (if: {kept})')
            elif 'cancelled()' not in kept and 'always()' not in kept:
                bad.append(f'{path} job {name}: the report is skipped in a failed job (if: {kept or "success()"})')
if bad:
    print('\n'.join(bad), file=sys.stderr)
sys.exit(bool(bad))
PY
}

# A sandbox tree per mutation, each holding a real ci.yml with one change.
mkdir -p "$REPO/tmp"
sandbox="$(mktemp -d "$REPO/tmp/every-job-reports-its-resources.XXXXXX")" || {
    fail "no sandbox under $REPO/tmp"; exit 1; }
trap 'rm -rf "$sandbox"' EXIT

mutate() { # mutate NAME CHANGE: write ci.yml with one job's steps changed
    mkdir -p "$sandbox/$1"
    python3 - "$REPO/.github/workflows/ci.yml" "$sandbox/$1/ci.yml" "$2" <<'PY'
import pathlib, sys, yaml
source, target, change = sys.argv[1:4]
doc = yaml.safe_load(pathlib.Path(source).read_text())
job = doc['jobs']['changes']          # a job with a checkout and both steps
steps = job['steps']
def find(text):
    return next(i for i, s in enumerate(steps) if text in str(s.get('run', '')))
start = find('job-memory.sh start')
report = find('report-peak-memory.sh')
if change == 'no-report':
    del steps[report]
elif change == 'unguarded-report':
    steps[report].pop('if', None)
elif change == 'report-before-sampler':
    steps.insert(0, steps.pop(report))
elif change == 'sampler-before-checkout':
    steps.insert(0, steps.pop(start))
else:
    raise SystemExit(f'unknown change {change}')
pathlib.Path(target).write_text(yaml.safe_dump(doc, sort_keys=False))
PY
}

# refused NAME CHANGE: the guard must refuse a workflow mutated that way.
refused() {
    mutate "$1" "$2" || { fail "could not write the $1 mutation"; return; }
    if out="$(check "$sandbox/$1" 2>&1)"; then
        fail "accepted a ci.yml with $3: $out"
    else
        ok "refused a ci.yml with $3: $(printf '%s' "$out" | head -n 1)"
    fi
}

refused no-report no-report "no \"Report what the job held\" step"
refused unguarded-report unguarded-report "a report step that a failed job skips"
refused report-before-sampler report-before-sampler "its report before the sampler that measures it"
refused sampler-before-checkout sampler-before-checkout "its sampler before the checkout that provides it"

# The real workflows: every job that checks the repository out reports.
if out="$(check .github/workflows 2>&1)"; then
    ok "every job with a checkout samples and reports what it held"
else
    fail "$out"
fi

if [ "$fails" -eq 0 ]; then
    echo "every-job-reports-its-resources.sh: all checks passed"
fi
exit $(( fails > 0 ))
