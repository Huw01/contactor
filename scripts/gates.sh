#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$REPO" || exit 2
export PYTHONDONTWRITEBYTECODE=1

PERSONAL=1
while [ $# -gt 0 ]; do
  case "$1" in
    --no-personal|--public-only) PERSONAL=0 ;;
    -h|--help)
      cat <<'EOF'
usage: gates.sh [--no-personal|--public-only]

Runs every mandatory gate. By default the privacy gate fails closed when no
personal denylist is present.

  --no-personal, --public-only
      Run privacy-guard without personal terms. Weaker. Use it only on purpose
      (a fork CI job, or a machine that has no denylist yet).
EOF
      exit 0 ;;
    *) echo "gates: unknown option $1 (try --help)" >&2; exit 2 ;;
  esac
  shift
done

denylist_present() {
  [ -n "${PRIVACY_DENYLIST:-}" ] && return 0
  [ -f "${PRIVACY_DENYLIST_FILE:-.privacy-denylist.local}" ] && return 0
  [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/contactor/privacy-denylist" ] && return 0
  local dd="${CONTACTOR_DATA_DIR:-$HOME/.contactor}"
  dd="${dd/#\~/$HOME}"
  [ -f "$dd/privacy-denylist.txt" ]
}

LOG="$(mktemp -d)"; trap 'rm -rf "$LOG"' EXIT
fail=0; n=0
gate() {
  local label=$1; shift; n=$((n+1)); local f="$LOG/$n.log" t0=$SECONDS
  if "$@" >"$f" 2>&1; then printf '  PASS  %-44s %3ss\n' "$label" "$((SECONDS-t0))"
  else printf '  FAIL  %-44s rc=%s\n' "$label" "$?"; tail -15 "$f" | sed 's/^/        /'; fail=1; fi
}
echo "== contactor gates (all mandatory, see AGENTS.md)"
gate "cargo clippy --all-targets -- -D warnings" bash -c 'cd engine && cargo clippy --all-targets --locked -- -D warnings'
gate "cargo test --locked"                       bash -c 'cd engine && cargo test --locked'
gate "physics/kernel + dashcam" scripts/verify-kernel.sh
gate "scripts/lint-invariants.sh"                scripts/lint-invariants.sh
gate "scripts/check-statechart-sync.py"          python3 scripts/check-statechart-sync.py
gate "scripts/check-api-schema.py (fixture)"     python3 scripts/check-api-schema.py
gate "scripts/check-public-fixtures.py"         python3 scripts/check-public-fixtures.py
gate "scripts/verify-insights.sh"                scripts/verify-insights.sh
gate "scripts/verify-tla.sh --full"              scripts/verify-tla.sh --full
gate "scripts/verify-lean.sh"                    scripts/verify-lean.sh
gate "physics/pitot/regen-selftest.sh"           physics/pitot/regen-selftest.sh
if [ "$PERSONAL" = 1 ] && ! denylist_present; then
  n=$((n+1))
  printf '  FAIL  %-44s %s\n' "personal privacy denylist" "missing"
  cat <<'EOF'
        A personal denylist is required. privacy-guard.sh fails closed (exit 2)
        until it can see terms that must never enter git (your name, home street,
        real VIN). The file stays git-ignored. Create one of:

          ./.privacy-denylist.local
          ${CONTACTOR_DATA_DIR:-~/.contactor}/privacy-denylist.txt
          ${XDG_CONFIG_HOME:-~/.config}/contactor/privacy-denylist

        or export PRIVACY_DENYLIST, or set PRIVACY_DENYLIST_FILE.
        Each line is "SEVERITY regex" (CRITICAL, HIGH, MEDIUM, or INFO).
        See scripts/privacy-guard.sh and docs/SELF-HOSTING.md.

        To run the public checks only, on purpose:

          scripts/gates.sh --no-personal
EOF
  fail=1
else
  priv_label="scripts/privacy-guard.sh --all --history"
  priv=(scripts/privacy-guard.sh --all --history)
  if [ "$PERSONAL" = 0 ]; then
    priv_label="scripts/privacy-guard.sh --all --history --no-personal"
    priv+=(--no-personal)
  fi
  gate "$priv_label" "${priv[@]}"
fi
if [ "$fail" -eq 0 ]; then echo "gates: ALL PASS ($n/$n)"; else echo "gates: FAILED"; fi
exit "$fail"
