#!/usr/bin/env bash
# The CI profile's plan and verdict, graded as a truth table.
#
# scripts/ci-plan.sh says which profile an event runs: a ready pull request
# runs the full pipeline when its diff touches code and the quick one when it
# changes documentation alone, a "red:" pull request runs the full one
# whatever it touches, and every other event the full one. scripts/ci-ok.sh
# is the ci-ok verdict: it accepts a skipped job only where that plan
# skipped it, and refuses a missing or invalid plan, a missing job, and any
# failure or cancellation. Each row is pinned here so a profile cannot
# quietly drop a leg.
#
# The job lists are read out of ci-ok.sh itself (ALL, FULL_ONLY, VM_ONLY), so
# a job added there is graded here with no edit; tests/scripts/
# test-ci-profile.sh holds ALL equal to ci-ok's `needs:` in ci.yml.
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERDICT="$REPO/scripts/ci-ok.sh"
PLAN="$REPO/scripts/ci-plan.sh"
fails=0
checks=0
ok() { checks=$((checks + 1)); }
fail() {
  checks=$((checks + 1))
  fails=$((fails + 1))
  echo "FAIL: $*" >&2
}

list_of() { sed -n "s/^$1=\"\(.*\)\"$/\1/p" "$VERDICT"; }
read -r -a ALL <<<"$(list_of all)"
read -r -a FULL_ONLY <<<"$(list_of full_only)"
read -r -a VM_ONLY <<<"$(list_of vm_only)"
[ "${#ALL[@]}" -gt 0 ] || { echo "FAIL: no all=\"...\" job list in $VERDICT" >&2; exit 1; }

in_list() {
  local x="$1" y
  shift
  for y in "$@"; do [[ "$x" == "$y" ]] && return 0; done
  return 1
}
QUICK=()
for job in "${ALL[@]}"; do
  in_list "$job" "${FULL_ONLY[@]+"${FULL_ONLY[@]}"}" || QUICK+=("$job")
done

# rows PROFILE CODE [JOB RESULT|JOB --omit]: what each job reports when the
# plan is followed exactly, with JOB's result replaced or JOB left out.
rows() {
  local profile="$1" code="$2" target="${3-}" result="${4-}" job r
  for job in "${ALL[@]}"; do
    if [[ -n "$target" && "$job" == "$target" && "$result" == "--omit" ]]; then continue; fi
    r=success
    if { [[ "$profile" == quick ]] && in_list "$job" "${FULL_ONLY[@]+"${FULL_ONLY[@]}"}"; } ||
      { [[ "$code" == false ]] && in_list "$job" "${VM_ONLY[@]+"${VM_ONLY[@]}"}"; }; then
      r=skipped
    fi
    if [[ -n "$target" && "$job" == "$target" ]]; then r="$result"; fi
    printf '%s %s\n' "$job" "$r"
  done
}

# verdict PROFILE CODE: "<unset>" leaves the variable out of the environment.
verdict() {
  local -a e=(env -u PROFILE -u CODE)
  [[ "$1" != "<unset>" ]] && e+=("PROFILE=$1")
  [[ "$2" != "<unset>" ]] && e+=("CODE=$2")
  "${e[@]}" bash "$VERDICT" >/dev/null 2>&1
}

# expect pass|fail DESCRIPTION VPROFILE VCODE RPROFILE RCODE [JOB RESULT]
expect() {
  local want="$1" desc="$2" vp="$3" vc="$4"
  shift 4
  if rows "$@" | verdict "$vp" "$vc"; then
    [[ "$want" == pass ]] && ok || fail "$desc must fail"
  else
    [[ "$want" == fail ]] && ok || fail "$desc must pass"
  fi
}

# a ready pull request runs the profile its diff earns: full when it touches
# code, quick when it changes documentation alone.
for code in true false; do
  want=full
  [[ "$code" == false ]] && want=quick
  got="$(bash "$PLAN" profile pull_request "" "$code")" && [[ "$got" == "$want" ]] && ok ||
    fail "pull_request with code '$code' planned '$got', want $want"
done
for event in merge_group push workflow_dispatch workflow_call schedule release pull_request_target; do
  for code in true false; do
    got="$(bash "$PLAN" profile "$event" "" "$code")" && [[ "$got" == full ]] && ok ||
      fail "event '$event' with code '$code' planned '$got', must run the full profile"
  done
done

# a red: pull request runs the full profile: its run is the red evidence.
# GitHub's startsWith, which keeps the run uncancelled, ignores case; so does
# the plan.
for title in "red: a kernel test fails" "red:" "Red: a capital" "RED: shouting"; do
  for code in true false; do
    got="$(bash "$PLAN" profile pull_request "$title" "$code")" && [[ "$got" == full ]] && ok ||
      fail "pull_request titled '$title' with code '$code' planned '$got', want full"
  done
done
for title in "" "fix: red: later" " red: a leading space" "redo: not red" "red a missing colon"; do
  for code in true false; do
    want=full
    [[ "$code" == false ]] && want=quick
    got="$(bash "$PLAN" profile pull_request "$title" "$code")" && [[ "$got" == "$want" ]] && ok ||
      fail "pull_request titled '$title' with code '$code' planned '$got', want $want"
  done
done

# a missing or invalid plan fails rather than guess
plan_fails() {
  local desc="$1"
  shift
  if bash "$PLAN" "$@" >/dev/null 2>&1; then fail "$desc must fail"; else ok; fi
}
plan_fails "a missing event" profile
plan_fails "a missing title and code" profile pull_request
plan_fails "a missing code" profile pull_request ""
plan_fails "an invalid code answer" profile pull_request "" maybe
plan_fails "an unknown subcommand" plan pull_request "" true

# every planned outcome is green
for profile in quick full; do
  for code in true false; do
    expect pass "profile $profile, code $code: the planned outcome" "$profile" "$code" "$profile" "$code"
  done
done

# a full run that skips a full-only job fails
for job in "${FULL_ONLY[@]+"${FULL_ONLY[@]}"}"; do
  expect fail "full run with $job skipped" full true full true "$job" skipped
done

# no profile accepts a skipped job the quick profile runs, whatever the change
for job in "${QUICK[@]}"; do
  if in_list "$job" "${VM_ONLY[@]+"${VM_ONLY[@]}"}"; then continue; fi
  for profile in quick full; do
    for code in true false; do
      expect fail "$profile/$code run with $job skipped" "$profile" "$code" "$profile" "$code" "$job" skipped
    done
  done
done

# a failed, cancelled or missing job fails every profile
for profile in quick full; do
  for code in true false; do
    for job in "${ALL[@]}"; do
      for result in failure cancelled "" neutral; do
        expect fail "$profile/$code: $job '$result'" "$profile" "$code" "$profile" "$code" "$job" "$result"
      done
      expect fail "$profile/$code: missing $job" "$profile" "$code" "$profile" "$code" "$job" --omit
    done
  done
done

# a missing or invalid plan fails
expect fail "unset profile" "<unset>" true full true
expect fail "empty profile" "" true full true
expect fail "profile fast" fast true full true
expect fail "unset code" full "<unset>" full true
expect fail "code maybe" full maybe full true

if ((fails > 0)); then
  echo "test-ci-plan.sh: $fails of $checks checks failed" >&2
  exit 1
fi
echo "test-ci-plan: $checks checks, all passed"
