#!/bin/sh
REPO="${REPO:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel)}"
set -u
P=$REPO/physics/pitot
. "$REPO/scripts/tla-env.sh" || exit 2
LIB=$REPO/formal/statechart
tlc() {
  meta=$(mktemp -d)
  (cd "$1" && "$JAVA" -XX:+UseParallelGC -DTLA-Library="$LIB" -cp "$JAR" tlc2.TLC -workers 1 -metadir "$meta" -config "$2" PitotPhysics.tla > "$3" 2>&1)
  rc=$?; rm -rf "$meta"; return $rc
}
summ() {
  v=$(grep -oE 'Invariant [A-Za-z]+ is violated|Deadlock reached|No error has been found' "$2" | head -1)
  g=$(grep -oE '^[0-9]+ states generated, [0-9]+ distinct states found' "$2" | tail -1)
  d=$(grep -oE 'depth of the complete state graph search is [0-9]+' "$2" | grep -oE '[0-9]+$')
  t=$(grep -E '^State [0-9]+:' "$2" | sed -E 's/^State ([0-9]+): <([A-Za-z_]+).*/\2/' | tr '\n' '>' | sed 's/>$//')
  printf '%s\t%s\t%s\tdepth=%s\t%s\n' "$1" "$v" "$g" "$d" "$t"
}
mkdir -p "$P/logs"
fail=0
tlc "$P" PitotPhysics.cfg "$P/logs/tlc-clean.log"; summ clean "$P/logs/tlc-clean.log"
grep -q 'No error has been found' "$P/logs/tlc-clean.log" || { echo "FAIL: clean spec has a violation or error"; fail=1; }
for m in "$P"/mutant/*/; do
  n=$(basename "$m"); tlc "$m" PitotPhysics.cfg "$m/tlc-mutant.log"; summ "mutant:$n" "$m/tlc-mutant.log"
  grep -q 'is violated' "$m/tlc-mutant.log" || { echo "FAIL: mutant $n survived"; fail=1; }
  for c in "$m"/only-*.cfg; do [ -f "$c" ] || continue
    b=$(basename "$c" .cfg); tlc "$m" "$b.cfg" "$m/tlc-$b.log"; summ "mutant:$n:$b" "$m/tlc-$b.log"; done
done
for c in "$P"/witness/*.cfg; do
  w=$(basename "$c" .cfg); tlc "$P" "witness/$w.cfg" "$P/witness/$w.log"; summ "witness:$w" "$P/witness/$w.log"
  grep -q 'is violated' "$P/witness/$w.log" || { echo "FAIL: gate $w never opens (invariants would be vacuous)"; fail=1; }
done
exit $fail
