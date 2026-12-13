#!/usr/bin/env bash
set -u
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="${REPO:-$(git rev-parse --show-toplevel)}"
export REPO
fail=0
bad() { echo "  FAIL $*"; fail=$((fail+1)); }
good() { echo "  ok   $*"; }

echo "[1] TLA+/CFG comments: only the allowlisted external-fact comments may remain"
ALLOW='BMSStateValue enum|^\\\* Note: Open and PrechargeActive@Collapsed|^\\\* contactors only; "HV de-energised"|^\(\* Grounding: formal/statechart/grounding.json|^\(\* Fleet Telemetry quirk modelled on purpose'
n=$(cd "$REPO" && find formal physics \( -name '*.tla' -o -name '*.cfg' \) -print0 | xargs -0 grep -nE '\\\*|\(\*' | sed -E 's/^[^:]*:[0-9]+://; s/^[[:space:]]+//' | grep -vE "$ALLOW" | wc -l)
[ "$n" = 0 ] && good "no unlisted comments" || bad "$n unlisted comment lines"

echo "[2] cfg: deadlock checking stays ON in every cfg"
n=$(cd "$REPO" && grep -rlE 'CHECK_DEADLOCK[[:space:]]+FALSE' formal physics --include=*.cfg | wc -l)
[ "$n" = 0 ] && good "no cfg disables deadlock checking" || bad "$n cfg files set CHECK_DEADLOCK FALSE"

echo "[3] layer cfgs re-check every base invariant + BoundIsTerminal"
base="$REPO/formal/statechart/TeslaMetagraph.cfg"
for c in "$REPO/formal/layers/contactor-precharge/HvContactorPrecharge.cfg" "$REPO/physics/pitot/PitotPhysics.cfg"; do
  miss=""
  for inv in $(grep '^INVARIANT ' "$base" | awk '{print $2}' | grep -v '^TypeOK$'); do grep -qx "INVARIANT $inv" "$c" || miss="$miss $inv"; done
  grep -qx 'PROPERTY BoundIsTerminal' "$c" || miss="$miss BoundIsTerminal"
  [ -z "$miss" ] && good "$(basename "$c") covers all base checks" || bad "$(basename "$c") misses:$miss"
done
grep -qx 'PROPERTY BoundIsTerminal' "$base" && good "TeslaMetagraph.cfg checks BoundIsTerminal" || bad "TeslaMetagraph.cfg missing BoundIsTerminal"

echo "[4] every mutant spec really differs from its base spec"
same=0
for m in "$REPO"/formal/layers/contactor-precharge/mutant/*/HvContactorPrecharge.tla; do cmp -s "$m" "$REPO/formal/layers/contactor-precharge/HvContactorPrecharge.tla" && { bad "identical to base: $m"; same=1; }; done
for m in "$REPO"/physics/pitot/mutant/*/PitotPhysics.tla; do cmp -s "$m" "$REPO/physics/pitot/PitotPhysics.tla" && { bad "identical to base: $m"; same=1; }; done
for m in "$REPO"/formal/statechart/mutant/TeslaMetagraph.tla "$REPO"/formal/statechart/mutant/*/TeslaMetagraph.tla; do cmp -s "$m" "$REPO/formal/statechart/TeslaMetagraph.tla" && { bad "identical to base: $m"; same=1; }; done
for m in "$REPO"/formal/brake-economics/mutant/*/BrakeEconomics.tla; do cmp -s "$m" "$REPO/formal/brake-economics/BrakeEconomics.tla" && { bad "identical to base: $m"; same=1; }; done
[ $same = 0 ] && good "all mutants differ from base"

echo "[5] kept grounding comment still true: grounding.json holds 60.46 V / 359.59 V"
python3 - "$REPO/formal/statechart/grounding.json" <<'PY' && good "grounding.json pack_voltage_v matches" || bad "grounding.json pack_voltage_v changed"
import json,sys
v=json.load(open(sys.argv[1]))["live_readings"]["pack_voltage_v"]
sys.exit(0 if v["open_contactor_on_wake"]==60.46 and v["closed_settled"]==359.59 else 1)
PY

echo "[6] kept telemetry-quirk comment still true: delivery_policy latest in config"
grep -q '"delivery_policy": "latest"' "$REPO/config/vehicle-fields.example.json" && good "delivery_policy latest present" || bad "delivery_policy latest missing"

echo "[7] dashboard <script> JavaScript"
node "$HERE/html-lints.cjs" || fail=$((fail+1))

echo; [ $fail = 0 ] && echo "nc-formal-js lints: ALL PASS" || echo "nc-formal-js lints: $fail FAILED"
exit $((fail>0))
