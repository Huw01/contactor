#!/bin/sh
REPO="${REPO:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel)}"
set -u
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/physics" "$T/formal" "$T/scripts"
cp -R "$REPO/physics/pitot" "$T/physics/pitot"
cp -R "$REPO/formal/statechart" "$T/formal/statechart"
cp "$REPO/scripts/tla-env.sh" "$T/scripts/tla-env.sh"
cp "$REPO/scripts/tla-mutants.sh" "$T/scripts/tla-mutants.sh"
[ -d "$REPO/tools" ] && ln -s "$REPO/tools" "$T/tools"
find "$T/physics/pitot" -name '*.log' -delete
REPO=$T sh "$T/physics/pitot/regen.sh" > "$T/ok.tsv"; rc=$?
[ $rc = 0 ] || { echo "selftest FAIL: clean tree exited $rc"; cat "$T/ok.tsv"; exit 1; }
[ "$(grep -c '' "$T/ok.tsv")" = 16 ] || { echo "selftest FAIL: expected 16 summary rows"; exit 1; }
cut -f1 "$T/ok.tsv" | head -1 | grep -qx clean || { echo "selftest FAIL: rows out of order"; exit 1; }
REPO=$T JOBS=1 sh "$T/physics/pitot/regen.sh" > "$T/serial.tsv"
cmp -s "$T/ok.tsv" "$T/serial.tsv" || { echo "selftest FAIL: parallel output differs from JOBS=1"; diff "$T/serial.tsv" "$T/ok.tsv"; exit 1; }
printf 'INVARIANT TypeOK\n' > "$T/physics/pitot/mutant/aero-stationary/EXPECT"
printf "SPECIFICATION PSpec\nINVARIANT TypeOK\n" > "$T/physics/pitot/witness/NeverSoak.cfg"
printf "SPECIFICATION PSpec\nINVARIANT TypeOK\n" > "$T/physics/pitot/mutant/therm-charge-as-soak/only-ThermalRegimeTruthful.cfg"
REPO=$T sh "$T/physics/pitot/regen.sh" > "$T/bad.tsv"; rc=$?
[ $rc = 1 ] || { echo "selftest FAIL: broken tree exited $rc, want 1"; exit 1; }
grep -qx 'FAIL: mutant aero-stationary survived' "$T/bad.tsv" || { echo "selftest FAIL: surviving mutant not reported"; exit 1; }
grep -qx 'FAIL: gate NeverSoak never opens (invariants would be vacuous)' "$T/bad.tsv" || { echo "selftest FAIL: vacuous witness not reported"; exit 1; }
grep -qx 'FAIL: mutant therm-charge-as-soak survives only-ThermalRegimeTruthful' "$T/bad.tsv" || { echo "selftest FAIL: vacuous only-cfg not reported"; exit 1; }
echo "regen selftest: PASS"
