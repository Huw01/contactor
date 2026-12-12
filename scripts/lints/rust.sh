#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="${REPO:-$(git rev-parse --show-toplevel)}"
engine="${1:-$REPO/engine}"

fail=0
offenders="$(python3 "$here/count_comments.py" "$engine/src" "$engine/tests" 2>/dev/null | grep -vE ':[0-9]+:// EXTERNAL\(https?://[^)]+\): .+' || true)"
if [ -n "$offenders" ]; then
  echo "FAIL: comments that are not cited external constraints:" >&2
  echo "$offenders" >&2
  fail=1
fi

if grep -rnE '#!?\[allow\(' "$engine/src" "$engine/tests" --include='*.rs' | grep -v 'tests/no_comments.rs'; then
  echo "FAIL: lint attributes silenced; fix the code instead" >&2
  fail=1
fi

grep -qE '^unsafe_code = "forbid"' "$engine/Cargo.toml" || { echo "FAIL: [lints.rust] unsafe_code must be forbid" >&2; fail=1; }
grep -qE '^unused = \{ level = "deny"' "$engine/Cargo.toml" || { echo "FAIL: [lints.rust] unused must be deny" >&2; fail=1; }

[ "$fail" -eq 0 ] || exit 1
( cd "$engine" && cargo test --locked --test no_comments -q )
echo "engine lints OK"
