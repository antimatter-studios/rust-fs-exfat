#!/usr/bin/env bash
# The guards on the `checks` job are themselves checked: each mutant below is a way the merged
# job could stop doing its work, and the named guard must fail it. A guard that passes a mutant
# guards nothing. The unmutated tree must pass both guards first.
#
#   bash tests/scripts/test-ci-mutants.sh
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
command -v python3 >/dev/null || { echo "FAIL  python3 is required"; exit 1; }
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
git ls-files -z | xargs -0 cp --parents -t "$T" 2>/dev/null
fail=0
guards() { # prints the names of the guards that FAIL on the tree in $T
    local out=""
    (cd "$T" && bash tests/scripts/test-ci-profile.sh >/dev/null 2>&1) || out+=" profile"
    (cd "$T" && bash tests/scripts/test-ci-ok-checks.sh >/dev/null 2>&1) || out+=" ok-checks"
    echo "$out"
}
base=$(guards)
if [ -n "$base" ]; then echo "FAIL  the unmutated tree fails its own guards:$base"; exit 1; fi
caught=0
mutant() { # name, expected guard, file, python expression body that edits `s` (a string) and sets nothing else
    local name=$1 want=$2 file=$3 edit=$4
    cp "$file" "$T/$file.orig"
    python3 - "$T/$file" "$edit" <<'PY' || { echo "FAIL  mutant '$name' could not be applied"; fail=1; cp "$T/$file.orig" "$T/$file"; return; }
import sys, re
path, edit = sys.argv[1], sys.argv[2]
s = open(path).read(); before = s
exec(edit)
if s == before: sys.exit(1)
open(path, "w").write(s)
PY
    local got; got=$(guards)
    case "$got" in
        *"$want"*) caught=$((caught + 1)) ;;
        *) echo "FAIL  mutant '$name' passes the $want guard (failing: ${got:- none})"; fail=1 ;;
    esac
    cp "$T/$file.orig" "$T/$file"
}
CI=.github/workflows/ci.yml; OK=scripts/ci-ok.sh
mutant "a check dropped from the outcome step" profile $CI 's = s.replace(" scripts=${{ steps.scripts.outcome }}", "")'
mutant "checks dropped from ci-ok's needs" profile $CI 'i = s.index("\n  ci-ok:\n"); s = s[:i] + s[i:].replace(" checks-gate, checks,", "", 1)'
mutant "continue-on-error added to a check" profile $CI 's = s.replace("        id: semver\n", "        id: semver\n        continue-on-error: true\n")'
mutant "a check no longer runs after an earlier failure" profile $CI 's = s.replace("        id: msrv\n        if: ${{ !cancelled() }}\n", "        id: msrv\n")'
mutant "a check step made conditional on success()" profile $CI 's = s.replace("        id: provenance\n        if: ${{ !cancelled() }}\n", "        id: provenance\n        if: success()\n")'
mutant "the verdict step removed" profile $CI 'i = s.index("      - name: Every check ran and succeeded"); k = s.index("\n\n", i); s = s[:i] + s[k+1:]'
mutant "the verdict step skipped on failure" profile $CI 's = s.replace("      - name: Every check ran and succeeded\n        if: ${{ !cancelled() }}", "      - name: Every check ran and succeeded\n        if: success()")'
mutant "the wasm build step dropped" profile $CI 'i = s.index("      - name: Build the wasm test"); k = s.index("      - name: chore test:wasm", i); s = s[:i] + s[k:]'
mutant "a check run twice" profile $CI 's = s.replace("        run: chore check:msrv\n", "        run: |\n          chore check:msrv\n          chore check:msrv\n")'
mutant "PyYAML install dropped" profile $CI 'i = s.index("      - name: PyYAML"); k = s.index("      # --- msrv", i); s = s[:i] + s[k:]'
mutant "a short check back as a job of its own" profile $CI 's = s.replace("\n  cli-gate:\n", "\n  msrv:\n    runs-on: ubuntu-latest\n    steps:\n      - run: chore check:msrv\n\n  cli-gate:\n", 1)'
mutant "ci-ok no longer judges checks" ok-checks $OK 's = s.replace(" checks-gate checks ", " ")'
mutant "ci-ok no longer judges checks-gate" ok-checks $OK 's = s.replace(" checks-gate checks ", " checks ")'
mutant "ci-ok accepts any skipped job" ok-checks $OK 'm = re.search(r"    skipped\)\n.*?;;\n", s, re.S); s = s.replace(m.group(0), "    skipped) ;;\n")'
mutant "ci-ok accepts a cancelled job" ok-checks $OK 's = s.replace("    *) bad+=(\"$job\") ;;", "    cancelled) ;;\n    *) bad+=(\"$job\") ;;")'
mutant "ci-ok accepts a failed job" ok-checks $OK 's = s.replace("    *) bad+=(\"$job\") ;;", "    failure) ;;\n    *) bad+=(\"$job\") ;;")'
mutant "ci-ok treats a missing job as success" ok-checks $OK 's = s.replace("r=\"${r:-missing}\"", "r=\"${r:-success}\"")'
[ "$fail" -eq 0 ] && echo "every mutant of the checks job is caught ($caught)" || exit 1
