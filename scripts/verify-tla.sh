#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${OUT:-$REPO/.tla-out}"
WORKERS="${WORKERS:-1}"
usage() {
  cat <<'USAGE'
usage: verify-tla.sh [--full] [--only statechart|precharge|pitot|brake]...
exit: 0 all held, 1 a check failed, 2 toolchain missing
USAGE
}
FULL=0; ONLY=()
while [ $# -gt 0 ]; do
  case "$1" in
    --full) FULL=1 ;;
    --only) shift; ONLY+=("${1:?--only needs statechart|precharge|pitot|brake}") ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown arg: $1 (try --help)" >&2; exit 2 ;;
  esac; shift
done
want() { [ ${#ONLY[@]} -eq 0 ] && return 0; local x; for x in "${ONLY[@]}"; do [ "$x" = "$1" ] && return 0; done; return 1; }

. "$REPO/scripts/tla-env.sh" || exit 2
. "$REPO/scripts/tla-mutants.sh"
JAVA_BIN="$JAVA"
JV="$("$JAVA_BIN" -version 2>&1 | head -1)"
echo "java: $JAVA_BIN ($JV)"; echo "jar:  $JAR"; mkdir -p "$OUT"

LIB="$REPO/formal/statechart"
fail=0; n_ok=0; n_bad=0
tlc() {
  local d=$1 spec=$2 cfg=$3 log=$4 meta rc
  meta="$(mktemp -d)"
  ( cd "$d" && "$JAVA_BIN" -XX:+UseParallelGC -DTLA-Library="$LIB" -cp "$JAR" tlc2.TLC \
      -workers "$WORKERS" -metadir "$meta" -config "$cfg" "$spec" ) > "$log" 2>&1
  rc=$?; rm -rf "$meta"; rm -f "$d"/*_TTrace_*.tla "$d"/*_TTrace_*.bin
  return $rc
}
clean_ok() { grep -q 'No error has been found' "$1"; }
stats()    { grep -E '^[0-9]+ states generated' "$1" | tail -1; }
report() {
  if [ "$2" = 0 ]; then printf '  PASS  %-58s %s\n' "$1" "$(stats "$3")"; n_ok=$((n_ok+1))
  else printf '  FAIL  %-58s (log: %s)\n' "$1" "$3"; n_bad=$((n_bad+1)); fail=1; fi
}
run_spec() {
  local name=$1 d=$2 spec=$3 cfg=$4 log m b w line kind ename work
  echo "== $name"
  log="$OUT/$name-clean.log"; tlc "$d" "$spec" "$cfg" "$log"; clean_ok "$log"; report "$name clean (expect no error)" $? "$log"
  [ $FULL = 1 ] || return 0
  for m in "$d"/mutant/*/; do
    [ -d "$m" ] || continue
    b=$(basename "$m")
    [ -f "$m/EXPECT" ] && [ -f "$m/spec.patch" ] || { report "$name mutant $b (missing EXPECT or spec.patch)" 1 "$m"; continue; }
    while IFS= read -r line || [ -n "$line" ]; do
      [ -n "$line" ] || continue
      kind=${line%% *}; ename=${line#* }
      work=$(mktemp -d)
      log="$OUT/$name-mutant-$b-$ename.log"
      if ! tla_apply_spec "$work" "$d/$spec" "$m/spec.patch" "$spec"; then
        report "$name mutant $b (patch failed)" 1 "$log"; rm -rf "$work"; continue
      fi
      tla_isolated_cfg "$d/$cfg" "$kind" "$ename" "$work/check.cfg"
      tlc "$work" "$spec" "check.cfg" "$log"
      tla_hit "$log" "$kind" "$ename"; report "$name mutant $b (expect $ename)" $? "$log"
      rm -rf "$work"
    done < "$m/EXPECT"
  done
  for c in "$d"/witness/*.cfg; do
    [ -f "$c" ] || continue
    w=$(basename "$c" .cfg)
    kind=INVARIANT; ename=""
    if grep -q '^PROPERTY ' "$c"; then kind=PROPERTY; ename=$(awk '/^PROPERTY /{print $2; exit}' "$c"); fi
    if grep -q '^INVARIANT ' "$c"; then kind=INVARIANT; ename=$(awk '/^INVARIANT /{print $2; exit}' "$c"); fi
    log="$OUT/$name-witness-$w.log"
    tlc "$d" "$spec" "witness/$w.cfg" "$log"
    tla_hit "$log" "$kind" "$ename"; report "$name witness $w (expect $ename)" $? "$log"
  done
}
want statechart && run_spec statechart  "$REPO/formal/statechart"                  TeslaMetagraph.tla      TeslaMetagraph.cfg
want precharge  && run_spec precharge   "$REPO/formal/layers/contactor-precharge"  HvContactorPrecharge.tla HvContactorPrecharge.cfg
want pitot      && run_spec pitot       "$REPO/physics/pitot"                       PitotPhysics.tla        PitotPhysics.cfg
want brake      && run_spec brake       "$REPO/formal/brake-economics"              BrakeEconomics.tla      BrakeEconomics.cfg
echo; echo "verify-tla: $n_ok passed, $n_bad failed. logs: $OUT"
exit $fail
