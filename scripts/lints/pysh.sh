#!/usr/bin/env bash
set -u
REPO="${REPO:-$(git rev-parse --show-toplevel)}"
export REPO
HERE="$(cd "$(dirname "$0")" && pwd)"
export PYTHONDONTWRITEBYTECODE=1
rc=0

python3 "$HERE/no_comments.py" || rc=1
python3 "$HERE/invariants.py" || rc=1

if grep -nE 'declare -A|mapfile|readarray|,,\}|\^\^\}|&>>|\|&|\bcoproc\b|\[\[ .* =~ ' "$REPO/scripts/privacy-guard.sh" >/dev/null; then
  echo "FAIL  scripts/privacy-guard.sh uses a construct missing from bash 3.2 / BSD userland"; rc=1
else
  echo "PASS  scripts/privacy-guard.sh is bash 3.2 compatible (no declare -A, mapfile, readarray, case-mod expansion, &>>, |&, coproc, [[ =~ ]])"
fi

if grep -nE '\[\[|<<<|\bfunction\b|\blocal\b|\bdeclare\b|\bsource\b|BASH_SOURCE|[$][{][^}]*//|,,\}|\^\^\}' "$REPO/scripts/tla-env.sh" >/dev/null; then
  echo "FAIL  scripts/tla-env.sh uses a bashism but is sourced by POSIX sh"; rc=1
elif sh -n "$REPO/scripts/tla-env.sh" && { ! command -v dash >/dev/null || dash -n "$REPO/scripts/tla-env.sh"; }; then
  echo "PASS  scripts/tla-env.sh parses under sh/dash with no bashisms"
else
  echo "FAIL  scripts/tla-env.sh does not parse under sh"; rc=1
fi

stray=$(git -C "$REPO" ls-files '*.tla' | grep '/TeslaMetagraph\.tla$' | grep -vE '^formal/statechart/(TeslaMetagraph\.tla|mutant/(.*/)?TeslaMetagraph\.tla)$')
if [ -n "$stray" ]; then echo "FAIL  TeslaMetagraph.tla copied outside formal/statechart and its mutant tree: $stray"; rc=1
else echo "PASS  TeslaMetagraph.tla exists only at formal/statechart/ and its mutant tree"; fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
env -u GIT_DIR -u GIT_INDEX_FILE -u GIT_WORK_TREE git clone -q "$REPO" "$tmp/clone" && cp "$REPO/scripts/privacy-guard.sh" "$tmp/clone/scripts/privacy-guard.sh"
( cd "$tmp/clone" && env -u PRIVACY_DENYLIST -u CONTACTOR_DATA_DIR HOME="$tmp/home" scripts/privacy-guard.sh --all >/dev/null 2>&1 ); g=$?
if [ "$g" = 2 ]; then echo "PASS  privacy-guard fails closed (exit 2) when no personal denylist exists"
else echo "FAIL  privacy-guard without a denylist exited $g, expected 2"; rc=1; fi

if git -C "$REPO" ls-files | grep -qE '(^|/)\.privacy-denylist'; then echo "FAIL  a personal denylist file is tracked"; rc=1
else echo "PASS  no personal denylist file is tracked"; fi

exit $rc
