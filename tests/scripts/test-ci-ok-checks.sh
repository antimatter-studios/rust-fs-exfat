#!/usr/bin/env bash
# ci-ok judges the `checks` job (the six short checks in one job) like any other: a failed,
# cancelled, skipped or missing `checks` or `checks-gate` fails the run, and a run in which
# everything succeeded passes. (CI_OK_SCRIPT names the script under test.)
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
script="${CI_OK_SCRIPT:-scripts/ci-ok.sh}"
all=$(sed -n 's/^all="\(.*\)"$/\1/p' scripts/ci-ok.sh)
fail=0
passed=0
verdict() { # PROFILE CODE overrides...  -> exit status of ci-ok.sh on an all-success input with `job=result` overrides
    local profile=$1 code=$2; shift 2
    local input="" j r o
    for j in $all; do
        r=success
        for o in "$@"; do [ "${o%%=*}" = "$j" ] && r="${o#*=}"; done
        [ "$r" = missing ] || input+="$j $r"$'\n'
    done
    printf '%s' "$input" | PROFILE="$profile" CODE="$code" bash "$script" >/dev/null 2>&1
}
expect() { # description, expected (pass|fail), then verdict args
    local what=$1 want=$2; shift 2
    verdict "$@"; local rc=$?
    if { [ "$want" = pass ] && [ "$rc" -eq 0 ]; } || { [ "$want" = fail ] && [ "$rc" -ne 0 ]; }; then passed=$((passed + 1))
    else echo "FAIL  $what (exit $rc)"; fail=1; fi
}
case " $all " in *" checks "*) ;; *) echo "FAIL  scripts/ci-ok.sh does not judge a job called checks"; fail=1 ;; esac
expect "everything succeeded: pass" pass full true
for p in full quick; do for c in true false; do
    for r in failure cancelled skipped missing; do
        expect "checks $r ($p, code $c): fail" fail $p $c checks=$r
    done
    expect "checks-gate failure ($p, code $c): fail" fail $p $c checks-gate=failure
    expect "checks-gate skipped ($p, code $c): fail" fail $p $c checks-gate=skipped
done; done
for j in msrv semver package wasm provenance scripts; do
    case " $all " in *" $j "*) echo "FAIL  ci-ok.sh still judges $j as a job of its own"; fail=1 ;; esac
done
[ "$fail" -eq 0 ] && echo "ci-ok judges the checks job ($passed cases)" || exit 1
