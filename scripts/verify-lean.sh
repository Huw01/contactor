#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PHYS="$REPO/formal/physics"
export PATH="${HOME}/.elan/bin:${PATH}"
if ! command -v lake >/dev/null 2>&1 || ! command -v lean >/dev/null 2>&1; then
  echo "verify-lean: lake or lean is missing. Fix: install elan and the toolchain in formal/physics/lean-toolchain" >&2
  exit 2
fi
cd "$PHYS" || exit 2
LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT
if ! lake exe cache get >"$LOG" 2>&1; then
  echo "verify-lean: lake exe cache get failed" >&2
  tail -20 "$LOG" >&2
  exit 1
fi
if ! lake env lean ContactorPhysics.lean >"$LOG" 2>&1; then
  echo "verify-lean: build failed" >&2
  cat "$LOG" >&2
  exit 1
fi
if grep -E -q 'warning:|error:|sorry' "$LOG"; then
  echo "verify-lean: build reported a warning, error, or sorry" >&2
  cat "$LOG" >&2
  exit 1
fi
python3 "$REPO/scripts/lean_axioms.py" check || exit 1
DUMP="$(mktemp)"
cp "$PHYS/ContactorPhysics.lean" "$DUMP"
{
  echo
  while IFS= read -r name; do
    printf '#print axioms %s\n' "$name"
  done < <(python3 "$REPO/scripts/lean_axioms.py" names)
} >> "$DUMP"
if ! lake env lean "$DUMP" >"$LOG" 2>&1; then
  echo "verify-lean: axiom print failed" >&2
  tail -40 "$LOG" >&2
  rm -f "$DUMP"
  exit 1
fi
rm -f "$DUMP"
python3 "$REPO/scripts/lean_axioms.py" axioms < "$LOG" || exit 1
echo "verify-lean: PASS"
