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

echo "[4] every mutant is a patch of the clean spec, and EXPECT names that spec's operator"
same=0
check_mutants() {
  local root=$1 spec=$2 d base work
  base="$REPO/$root/$spec"
  for d in "$REPO/$root"/mutant/*/; do
    [ -d "$d" ] || continue
    [ -f "$d/EXPECT" ] && [ -f "$d/spec.patch" ] || { bad "missing EXPECT or spec.patch in $d"; same=1; continue; }
    while IFS= read -r line || [ -n "$line" ]; do
      [ -n "$line" ] || continue
      case "$line" in
        INVARIANT\ [A-Za-z]*|PROPERTY\ [A-Za-z]*) ;;
        *) bad "bad EXPECT line in $d: $line"; same=1; continue ;;
      esac
      name=${line#* }
      grep -qE "^${name}[[:space:]]+==" "$base" || { bad "EXPECT $name is not defined in $spec"; same=1; }
    done < "$d/EXPECT"
    work=$(mktemp -d)
    cp "$base" "$work/$spec"
    if ! ( cd "$work" && patch -p1 --forward --batch --silent < "$d/spec.patch" ) >/dev/null; then
      bad "patch does not apply: $d"; same=1
    elif cmp -s "$work/$spec" "$base"; then
      bad "patch is a no-op: $d"; same=1
    fi
    rm -rf "$work"
  done
}
check_mutants formal/layers/contactor-precharge HvContactorPrecharge.tla
check_mutants physics/pitot PitotPhysics.tla
check_mutants formal/statechart TeslaMetagraph.tla
check_mutants formal/brake-economics BrakeEconomics.tla
copies=$(cd "$REPO" && find formal physics -path '*/mutant/*' -name '*.tla' -print)
[ -z "$copies" ] && good "mutants are patches, not copies" || { bad "mutant still has a full spec copy: $copies"; same=1; }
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
