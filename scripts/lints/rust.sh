#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="${REPO:-$(git rev-parse --show-toplevel)}"
engine="${1:-$REPO/engine}"

fail=0
src_comments="$(python3 "$here/count_comments.py" "$engine/src" 2>/dev/null || true)"
if [ -n "$src_comments" ]; then
  echo "FAIL: engine/src must carry zero comments (no //, /* */, ///, //!; no exceptions):" >&2
  echo "$src_comments" >&2
  fail=1
fi
offenders="$(python3 "$here/count_comments.py" "$engine/tests" 2>/dev/null | grep -vE ':[0-9]+:// EXTERNAL\(https?://[^)]+\): .+' || true)"
if [ -n "$offenders" ]; then
  echo "FAIL: test comments that are not cited external constraints:" >&2
  echo "$offenders" >&2
  fail=1
fi

if grep -rnE '#!?\[allow\(' "$engine/src" "$engine/tests" --include='*.rs' | grep -v 'tests/no_comments.rs'; then
  echo "FAIL: lint attributes silenced; fix the code instead" >&2
  fail=1
fi

grep -qE '^unsafe_code = "forbid"' "$engine/Cargo.toml" || { echo "FAIL: [lints.rust] unsafe_code must be forbid" >&2; fail=1; }
grep -qE '^unused = \{ level = "deny"' "$engine/Cargo.toml" || { echo "FAIL: [lints.rust] unused must be deny" >&2; fail=1; }

if ! ( cd "$engine" && cargo clippy --version >/dev/null 2>&1 ); then
  echo "FAIL: cargo clippy is not installed (rustup component add clippy, or apt install rust-clippy)" >&2
  fail=1
elif ! ( cd "$engine" && cargo clippy --all-targets --locked --quiet -- -D warnings ); then
  echo "FAIL: cargo clippy --all-targets -- -D warnings" >&2
  fail=1
fi

[ "$fail" -eq 0 ] || exit 1
( cd "$engine" && cargo test --locked --test no_comments -q )
echo "engine lints OK"
