#!/bin/sh
REPO="${REPO:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel)}"
set -u
P=$REPO/physics/pitot
. "$REPO/scripts/tla-env.sh" || exit 2
. "$REPO/scripts/tla-mutants.sh"
LIB=$REPO/formal/statechart
JOBS="${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
TLC_JVM_OPTS="${TLC_JVM_OPTS:--XX:+UseSerialGC -XX:TieredStopAtLevel=1 -Xshare:auto}"
SPEC=PitotPhysics.tla
tlc() {
  meta=$(mktemp -d)
  (cd "$1" && "$JAVA" $TLC_JVM_OPTS -DTLA-Library="$LIB" -cp "$JAR" tlc2.TLC -workers 1 -noGenerateSpecTE -metadir "$meta" -config "$2" "$SPEC" > "$3" 2>&1)
  rc=$?; rm -rf "$meta"; return $rc
}
summ() {
  v=$(grep -oE 'Invariant [A-Za-z][A-Za-z0-9 ]* is violated|Action property [A-Za-z][A-Za-z0-9 ]* is violated|Deadlock reached|No error has been found' "$2" | head -1)
  g=$(grep -oE '^[0-9]+ states generated, [0-9]+ distinct states found' "$2" | tail -1)
  d=$(grep -oE 'depth of the complete state graph search is [0-9]+' "$2" | grep -oE '[0-9]+$')
  t=$(grep -E '^State [0-9]+:' "$2" | sed -E 's/^State ([0-9]+): <([A-Za-z_]+).*/\2/' | tr '\n' '>' | sed 's/>$//')
  printf '%s\t%s\t%s\tdepth=%s\t%s\n' "$1" "$v" "$g" "$d" "$t"
}
running=0
spawn() {
  tlc "$1" "$2" "$3" &
  running=$((running+1))
  if [ "$running" -ge "$JOBS" ]; then wait; running=0; fi
}
mkdir -p "$P/logs"
PLAN=$P/logs/plan.tsv
: > "$PLAN"
spawn "$P" PitotPhysics.cfg "$P/logs/tlc-clean.log"
for m in "$P"/mutant/*/; do
  [ -d "$m" ] || continue
  n=$(basename "$m")
  first=1
  while IFS= read -r line || [ -n "$line" ]; do
    [ -n "$line" ] || continue
    kind=${line%% *}
    ename=${line#* }
    work=$(mktemp -d)
    tla_apply_spec "$work" "$P/$SPEC" "$m/spec.patch" "$SPEC" || { echo "FAIL: mutant $n patch failed"; exit 1; }
    tla_isolated_cfg "$P/PitotPhysics.cfg" "$kind" "$ename" "$work/check.cfg"
    if [ "$first" = 1 ]; then label="mutant:$n"; mode=primary; first=0; else label="mutant:$n:$ename"; mode=extra; fi
    log="$P/logs/tlc-$n-$ename.log"
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$label" "$work" "$log" "$kind" "$ename" "$mode" >> "$PLAN"
    spawn "$work" check.cfg "$log"
  done < "$m/EXPECT"
  for c in "$m"/only-*.cfg; do
    [ -f "$c" ] || continue
    b=$(basename "$c" .cfg)
    work=$(mktemp -d)
    tla_apply_spec "$work" "$P/$SPEC" "$m/spec.patch" "$SPEC" || { echo "FAIL: mutant $n patch failed"; exit 1; }
    cp "$c" "$work/$b.cfg"
    ename=$(awk '/^INVARIANT /{print $2; exit} /^PROPERTY /{print $2; exit}' "$c")
    kind=INVARIANT
    grep -q '^PROPERTY ' "$c" && kind=PROPERTY
    log="$P/logs/tlc-$n-$b.log"
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "mutant:$n:$b" "$work" "$log" "$kind" "$ename" "only" >> "$PLAN"
    spawn "$work" "$b.cfg" "$log"
  done
done
for c in "$P"/witness/*.cfg; do
  w=$(basename "$c" .cfg)
  spawn "$P" "witness/$w.cfg" "$P/witness/$w.log"
done
wait
fail=0
summ clean "$P/logs/tlc-clean.log"
grep -q 'No error has been found' "$P/logs/tlc-clean.log" || { echo "FAIL: clean spec has a violation or error"; fail=1; }
while IFS=$(printf '\t') read -r label work log kind ename mode; do
  [ -n "$label" ] || continue
  summ "$label" "$log"
  if ! tla_hit "$log" "$kind" "$ename"; then
    rest=${label#mutant:}
    n=${rest%%:*}
    tail=${rest#*:}
    case "$mode" in
      only) echo "FAIL: mutant $n survives $tail" ;;
      extra) echo "FAIL: mutant $n survives $ename" ;;
      *) echo "FAIL: mutant $n survived" ;;
    esac
    fail=1
  fi
  rm -rf "$work"
done < "$PLAN"
for c in "$P"/witness/*.cfg; do
  w=$(basename "$c" .cfg)
  ename=$(awk '/^INVARIANT /{print $2; exit} /^PROPERTY /{print $2; exit}' "$c")
  kind=INVARIANT
  grep -q '^PROPERTY ' "$c" && kind=PROPERTY
  summ "witness:$w" "$P/witness/$w.log"
  tla_hit "$P/witness/$w.log" "$kind" "$ename" || { echo "FAIL: gate $w never opens (invariants would be vacuous)"; fail=1; }
done
exit $fail
