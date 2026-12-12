#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export REPO
export PYTHONDONTWRITEBYTECODE=1
rc=0
for suite in rust pysh formal_js; do
  echo "== lints/$suite"
  if [ "$suite" = pysh ]; then bash "$REPO/scripts/lints/pysh.sh" || rc=1
  else bash "$REPO/scripts/lints/$suite.sh" || rc=1; fi
done
[ "$rc" -eq 0 ] && echo "lint-invariants: ALL PASS" || echo "lint-invariants: FAILED" >&2
exit "$rc"
