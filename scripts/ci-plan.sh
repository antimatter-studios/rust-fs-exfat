#!/usr/bin/env bash
# Which CI profile does this event run? Prints `quick` or `full`.
#
#   ci-plan.sh profile <event> <title> <code>
#
# A ready pull request -- every layer of a stack -- runs the profile its diff
# earns: a diff that touches code (<code> is `true`) runs the full pipeline,
# and one that changes only documentation (<code> is `false`, from
# rust-fs-core's code-changed.sh) runs the quick one: unit, checks and the
# image-safety check. A pull request whose title starts "red:" (the second
# argument) runs the full profile whatever its diff says: it holds a failing
# test, and its run is the red evidence.
#
# The merge queue, a push to main or a tag, a manual dispatch, a workflow_call
# and any event this script does not know run the full profile: what lands on
# main is decided by the merge queue's full run, never by a quick one.
#
# A missing event, a missing or invalid code answer, or anything this script
# does not know exits non-zero, so the plan fails rather than guess.
set -euo pipefail

usage() { echo "usage: ci-plan.sh profile <event> <title> <code>" >&2; exit 2; }

case "${1:-}" in
  profile)
    [ $# -eq 4 ] && [ -n "$2" ] || usage
    event="$2"
    title="$3"
    code="$4"
    case "$code" in true | false) ;; *) echo "invalid code answer: '$code'" >&2; exit 1 ;; esac
    case "$event" in
      pull_request)
        shopt -s nocasematch
        case "$title" in
          red:*) echo full ;;
          *) if [ "$code" = true ]; then echo full; else echo quick; fi ;;
        esac ;;
      *) echo full ;;
    esac ;;
  *) usage ;;
esac
