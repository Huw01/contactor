#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$REPO" || exit 2
export PYTHONDONTWRITEBYTECODE=1
fail=0; ok=0; skip=0
run() {
  local label=$1; shift; local out rc
  out="$("$@" 2>&1)"; rc=$?
  if [ $rc = 0 ]; then printf '  PASS  %-46s %s\n' "$label" "$(printf '%s' "$out" | tail -1 | cut -c1-90)"; ok=$((ok+1))
  else printf '  FAIL  %-46s rc=%s\n' "$label" "$rc"; printf '%s\n' "$out" | tail -5 | sed 's/^/        /'; fail=1; fi
}
needs() {
  local label=$1 f=$2; shift 2
  if [ -f "$f" ]; then run "$label" "$@"; else printf '  SKIP  %-46s needs %s (not in repo)\n' "$label" "$f"; skip=$((skip+1)); fi
}
echo "== vehicles";  run "contactor decode-vin --self-test" cargo run --locked --quiet --manifest-path engine/Cargo.toml -- decode-vin --self-test
echo "== insights"
run   "ops-anomalies/verify.py"              python3 insights/ops-anomalies/verify.py
run   "driving-fsd/verify_sqlite.py"         python3 insights/driving-fsd/verify_sqlite.py
run   "battery-lfp/verify/verify_sql.py"     python3 insights/battery-lfp/verify/verify_sql.py
run   "aero-winter/verify/gen_and_run.py"    python3 insights/aero-winter/verify/gen_and_run.py
run   "aero-winter/verify/check_cypher.py"   python3 insights/aero-winter/verify/check_cypher.py
needs "battery-lfp/verify/lint_cypher.py"    ingest_snapshot.py python3 insights/battery-lfp/verify/lint_cypher.py
needs "driving-fsd/verify/lint_cypher.py"    ingest_snapshot.py python3 insights/driving-fsd/verify/lint_cypher.py
echo; echo "verify-insights: $ok passed, $skip skipped, fail=$fail"
exit $fail
