#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$REPO" || exit 2
export PYTHONDONTWRITEBYTECODE=1
LOG="$(mktemp -d)"; trap 'rm -rf "$LOG"' EXIT
fail=0; n=0
gate() {
  local label=$1; shift; n=$((n+1)); local f="$LOG/$n.log" t0=$SECONDS
  if "$@" >"$f" 2>&1; then printf '  PASS  %-44s %3ss\n' "$label" "$((SECONDS-t0))"
  else printf '  FAIL  %-44s rc=%s\n' "$label" "$?"; tail -15 "$f" | sed 's/^/        /'; fail=1; fi
}
echo "== contactor gates (all mandatory, see AGENTS.md)"
gate "cargo clippy --all-targets -- -D warnings" bash -c 'cd engine && cargo clippy --all-targets --locked -- -D warnings'
gate "cargo test --locked"                       bash -c 'cd engine && cargo test --locked'
gate "scripts/lint-invariants.sh"                scripts/lint-invariants.sh
gate "scripts/check-api-schema.py (fixture)"     python3 scripts/check-api-schema.py
gate "scripts/verify-insights.sh"                scripts/verify-insights.sh
gate "scripts/verify-tla.sh --full"              scripts/verify-tla.sh --full
gate "scripts/privacy-guard.sh --all --history"  scripts/privacy-guard.sh --all --history
if [ "$fail" -eq 0 ]; then echo "gates: ALL PASS ($n/$n)"; else echo "gates: FAILED"; fi
exit "$fail"
