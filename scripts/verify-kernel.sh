#!/usr/bin/env bash
set -u
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2
export PYTHONDONTWRITEBYTECODE=1

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "verify-kernel: wasm-bindgen 0.2.100 is not on PATH." >&2
  echo "  cargo install wasm-bindgen-cli --version 0.2.100 --locked" >&2
  echo "  rustup target add wasm32-unknown-unknown" >&2
  exit 1
fi
ver=$(wasm-bindgen --version 2>&1 | awk '{print $2}')
if [ "$ver" != "0.2.100" ]; then
  echo "verify-kernel: wasm-bindgen must be 0.2.100, found: ${ver:-unknown}" >&2
  exit 1
fi

fail=0
run() {
  local label=$1; shift
  echo "== $label"
  if "$@"; then echo "PASS  $label"
  else echo "FAIL  $label"; fail=1; fi
}

run "cargo test --locked" bash -c 'cd physics/kernel && cargo test --locked'
run "cargo test --release --locked" bash -c 'cd physics/kernel && cargo test --release --locked'
run "cargo clippy --all-targets -- -D warnings" bash -c 'cd physics/kernel && cargo clippy --all-targets --locked -- -D warnings'
run "physics/kernel/parity.py" python3 physics/kernel/parity.py

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
echo "== wasm32 replay package (remap CARGO_HOME and the repo root)"
if make kernel-wasm "KERNEL_OUT=$out"; then
  for f in contactor_physics_bg.wasm contactor_physics.js; do
    if cmp -s "$out/$f" "dashboard/replay/$f"; then
      echo "PASS  dashboard/replay/$f matches the remapped build"
    else
      echo "FAIL  dashboard/replay/$f drifted from the remapped wasm32 build" >&2
      if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$out/$f" "dashboard/replay/$f" >&2 || true
      fi
      echo "  refresh with: make kernel-wasm" >&2
      fail=1
    fi
  done
else
  echo "FAIL  make kernel-wasm" >&2
  fail=1
fi

run "dashcam cargo test --locked" bash -c 'cd dashcam && cargo test --locked'
run "dashcam cargo test --release --locked" bash -c 'cd dashcam && cargo test --release --locked'
run "dashcam cargo clippy" bash -c 'cd dashcam && cargo clippy --all-targets --locked -- -D warnings'
run "dashcam wasm32 clippy" bash -c 'cd dashcam && cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings'

echo "== wasm32 dashcam package (remap CARGO_HOME and the repo root)"
if make dashcam-wasm "DASHCAM_OUT=$out"; then
  for f in contactor_dashcam_bg.wasm contactor_dashcam.js; do
    if cmp -s "$out/$f" "dashboard/dashcam/$f"; then
      echo "PASS  dashboard/dashcam/$f matches the remapped build"
    else
      echo "FAIL  dashboard/dashcam/$f drifted from the remapped wasm32 build" >&2
      if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$out/$f" "dashboard/dashcam/$f" >&2 || true
      fi
      echo "  refresh with: make dashcam-wasm" >&2
      fail=1
    fi
  done
else
  echo "FAIL  make dashcam-wasm" >&2
  fail=1
fi

if [ "$fail" -eq 0 ]; then echo "verify-kernel: PASS"; else echo "verify-kernel: FAILED" >&2; fi
exit "$fail"
