#!/usr/bin/env bash
# The ci-ok verdict. Reads `<job> <result>` lines on stdin (one per job ci-ok
# needs) and the plan from PROFILE (quick|full) and CODE (true|false).
#
# Fails on a missing or invalid plan, on a needed job that is absent, and on
# any job that failed, was cancelled, or was skipped where the plan did not
# skip it. A skip is accepted only for a FULL_ONLY job under the quick
# profile, which is the profile a ready pull request gets when its diff
# changes only documentation.
#
# ALL names every job in ci.yml but ci-ok itself and ci-ok-gate (which only
# picks ci-ok's runner, and is CI_GATE_NON_GATING in ci.yml). Each job's -gate
# job is judged with it, so a gate that failed or was skipped fails the run; tests/scripts/
# test-ci-profile.sh fails when it and ci-ok's `needs:` differ. FULL_ONLY is
# the jobs that need the VM, the fixtures, an arm64 or macOS runner, or the
# installed tools; their gates carry the same `if`, so both are skipped on the
# quick profile.
set -uo pipefail

case "${CANCELLED-false}" in
  false) ;;
  true) echo "::error::workflow cancelled"; exit 1 ;;
  *) echo "::error::invalid workflow cancellation state"; exit 1 ;;
esac

all="run-pipeline changes-gate changes unit-gate unit vm-gate vm guest-smoke-gate guest-smoke images-gate images test-arm64-gate test-arm64 oracle-macos-gate oracle-macos cli-windows-x86_64-gate cli-windows-x86_64 cli-windows-arm64-gate cli-windows-arm64 cli-gate cli checks-gate checks image-safety-gate image-safety"
full_only="vm-gate vm guest-smoke-gate guest-smoke images-gate images test-arm64-gate test-arm64 oracle-macos-gate oracle-macos cli-windows-x86_64-gate cli-windows-x86_64 cli-windows-arm64-gate cli-windows-arm64 cli-gate cli"
vm_only=" "

profile="${PROFILE:-}"
code="${CODE:-}"
case "$profile" in quick | full) ;; *) echo "::error::invalid or missing plan: profile='$profile'"; exit 1 ;; esac
case "$code" in true | false) ;; *) echo "::error::invalid or missing plan: code='$code'"; exit 1 ;; esac

input="$(cat)"

bad=()
for job in $all; do
  r="$(printf '%s\n' "$input" | awk -v j="$job" '$1 == j { print $2; exit }')"
  r="${r:-missing}"
  echo "$job: $r"
  case "$r" in
    success) ;;
    skipped)
      if [ "$job" != changes ] && [ "$profile" = quick ] && [[ " $full_only " == *" $job "* ]]; then :
      elif [ "$code" = false ] && [[ " $vm_only " == *" $job "* ]]; then :
      else bad+=("$job"); fi ;;
    *) bad+=("$job") ;;
  esac
done
echo "profile: $profile, code changed: $code"
if [ "${#bad[@]}" -gt 0 ]; then
  echo "::error::not green: ${bad[*]} (failed, cancelled, skipped or missing)"
  exit 1
fi
echo "all required jobs succeeded"
