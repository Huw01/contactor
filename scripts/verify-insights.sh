#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$REPO" || exit 2
export PYTHONDONTWRITEBYTECODE=1
fail=0; ok=0
run() {
  local label=$1; shift; local out rc
  out="$("$@" 2>&1)"; rc=$?
  if [ $rc = 0 ]; then printf '  PASS  %-46s %s\n' "$label" "$(printf '%s' "$out" | tail -1 | cut -c1-90)"; ok=$((ok+1))
  else printf '  FAIL  %-46s rc=%s\n' "$label" "$rc"; printf '%s\n' "$out" | tail -5 | sed 's/^/        /'; fail=1; fi
}
echo "== vehicles";  run "contactor decode-vin --self-test" cargo run --locked --quiet --manifest-path engine/Cargo.toml -- decode-vin --self-test
echo "== insights"
run "aero-winter/verify.py"    python3 insights/aero-winter/verify.py
run "battery-lfp/verify.py"    python3 insights/battery-lfp/verify.py
run "driving-fsd/verify.py"    python3 insights/driving-fsd/verify.py
run "ops-anomalies/verify.py"  python3 insights/ops-anomalies/verify.py
echo; echo "verify-insights: $ok passed, fail=$fail"
exit $fail
