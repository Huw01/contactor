#!/bin/sh
REPO="${REPO:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel)}"
set -u
P=$REPO/formal/layers/contactor-precharge
. "$REPO/scripts/tla-env.sh" || exit 2
. "$REPO/scripts/tla-mutants.sh"
LIB=$REPO/formal/statechart
SPEC=HvContactorPrecharge.tla
tlc() {
  d=$1; c=$2; l=$3; shift 3
  meta=$(mktemp -d)
  (cd "$d" && "$JAVA" -XX:+UseParallelGC -DTLA-Library="$LIB" -cp "$JAR" tlc2.TLC -workers 1 -metadir "$meta" "$@" -config "$c" "$SPEC" > "$l" 2>&1)
  rc=$?; rm -rf "$meta"; rm -f "$d"/*_TTrace_*.tla "$d"/*_TTrace_*.bin; return $rc
}
summ() {
  v=$(grep -oE 'Invariant [A-Za-z0-9]+ is violated|Deadlock reached|No error has been found' "$2" | head -1)
  g=$(grep -oE '^[0-9]+ states generated, [0-9]+ distinct states found' "$2" | tail -1)
  d=$(grep -oE 'depth of the complete state graph search is [0-9]+' "$2" | grep -oE '[0-9]+$')
  t=$(grep -E '^State [0-9]+:' "$2" | sed -E 's/^State ([0-9]+): <([A-Za-z_]+).*/\2/' | tr '\n' '>' | sed 's/>$//')
  printf '%s\t%s\t%s\tdepth=%s\t%s\n' "$1" "$v" "$g" "$d" "$t" | tee -a "$P/logs/summary.tsv"
}
mkdir -p "$P/logs" "$P/out"
printf 'run\tresult\tstates\tdepth\ttrace\n' > "$P/logs/summary.tsv"
fail=0
tlc "$P" HvContactorPrecharge.cfg "$P/logs/tlc-clean.log" -dump dot,actionlabels "$P/out/states.dot"
summ clean "$P/logs/tlc-clean.log"
grep -q 'No error has been found' "$P/logs/tlc-clean.log" || { echo "FAIL: clean spec has a violation or error"; fail=1; }
for m in "$P"/mutant/*/; do
  [ -d "$m" ] || continue
  n=$(basename "$m")
  first=1
  while IFS= read -r line || [ -n "$line" ]; do
    [ -n "$line" ] || continue
    kind=${line%% *}
    ename=${line#* }
    work=$(mktemp -d)
    tla_apply_spec "$work" "$P/$SPEC" "$m/spec.patch" "$SPEC" || { echo "FAIL: mutant $n patch failed"; fail=1; continue; }
    tla_isolated_cfg "$P/HvContactorPrecharge.cfg" "$kind" "$ename" "$work/check.cfg"
    if [ "$first" = 1 ]; then label="mutant:$n"; first=0; else label="mutant:$n:$ename"; fi
    log="$P/logs/tlc-$n-$ename.log"
    tlc "$work" check.cfg "$log"
    summ "$label" "$log"
    tla_hit "$log" "$kind" "$ename" || { echo "FAIL: mutant $n survived"; fail=1; }
    rm -rf "$work"
  done < "$m/EXPECT"
done
for c in "$P"/witness/*.cfg; do
  w=$(basename "$c" .cfg); tlc "$P" "witness/$w.cfg" "$P/witness/$w.log"; summ "witness:$w" "$P/witness/$w.log"
  grep -q 'is violated' "$P/witness/$w.log" || { echo "FAIL: branch $w never opens (invariants would be vacuous)"; fail=1; }
done
python3 "$P/project_chart.py" "$P/out/states.dot" "$P/out/chart.mmd" "$P/out/chart.json" || fail=1
rm -f "$P/out/states.dot"
cs=$(python3 -c "import json;print(json.load(open('$P/out/chart.json'))['chart_states'])")
[ "$cs" -le 20 ] || { echo "FAIL: projected chart has $cs states (> 20)"; fail=1; }
python3 - "$P" "$fail" <<'PY'
import json, sys, re, datetime
P, fail = sys.argv[1], int(sys.argv[2])
rows = [l.rstrip("\n").split("\t") for l in open(P + "/logs/summary.tsv")][1:]
def nums(r):
    m = re.match(r"(\d+) states generated, (\d+) distinct", r[2] or "")
    return (int(m.group(1)), int(m.group(2))) if m else (None, None)
clean = rows[0]; g, d = nums(clean)
cfg = [l.split()[1] for l in open(P + "/HvContactorPrecharge.cfg") if l.startswith("INVARIANT")]
mut = [r for r in rows if r[0].startswith("mutant:")]
wit = [r for r in rows if r[0].startswith("witness:")]
out = {
  "generated_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
  "spec": "HvContactorPrecharge.tla (EXTENDS TeslaMetagraph via -DTLA-Library $REPO/formal/statechart)",
  "tlc": {"result": clean[1], "states_generated": g, "distinct_states": d, "depth": int(clean[3].split("=")[1] or 0),
          "invariants": cfg + ["NoDeadlock"], "invariant_count": len(cfg) + 1},
  "mutants": {r[0][7:]: {"caught_by": r[1], "depth": r[3].split("=")[1], "trace": r[4]} for r in mut},
  "mutants_caught": sum("is violated" in r[1] for r in mut), "mutant_runs": len(mut),
  "witnesses": {r[0][8:]: {"result": r[1], "depth": r[3].split("=")[1], "trace": r[4]} for r in wit},
  "witnesses_opened": sum("is violated" in r[1] for r in wit), "witness_runs": len(wit),
  "chart": json.load(open(P + "/out/chart.json")),
  "pack_voltage_v": {"open_contactor_v": 60.46, "band": "Collapsed",
                     "closed_settled_v": 359.59, "band_later": "Nominal",
                     "reading": "Open/PrechargeActive@Collapsed -> (precharge, BusRamp x2) -> HContactorsClose -> MainClosed@Nominal"},
  "exit": fail,
}
json.dump(out, open(P + "/out/grounding.json", "w"), indent=2)
PY
echo "exit=$fail"
exit $fail
