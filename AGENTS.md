# AGENTS.md

Rules for every agent (and human) working in this repo. `CLAUDE.md` points here. The four permanent rules below are enforced by code, not by trust: each one names the gate that fails when it is broken.

## The four permanent rules

### 1. No comments in `engine/src/`

`engine/src/**` carries zero comments: no `//`, `/* */`, `///` or `//!`, and no exceptions (the old `// EXTERNAL(...)` escape hatch no longer applies to `src`). Put the rule in a type, a name, a test or a lint instead. Background and citations go in `docs/`.

- Enforced by `engine/tests/no_comments.rs` (`src_has_zero_comments_with_no_exceptions`), `scripts/lints/rust.sh` (fails on any output of `scripts/lints/count_comments.py engine/src`) and `scripts/lints/invariants.py` (`engine/src carries zero comments`).
- Tests (`engine/tests/`) may only carry `// EXTERNAL(<url>): <why>` comments.
- `#[allow(...)]` is banned everywhere except inside `no_comments.rs` itself. Keep `unsafe_code = "forbid"`.

### 2. Every commit passes every gate

Run `scripts/gates.sh` (or `make gates`). It runs all of these, and all of them must pass:

| # | Gate | What it proves |
|---|------|----------------|
| 1 | `cd engine && cargo clippy --all-targets --locked -- -D warnings` | no lint warnings, tests included |
| 2 | `cd engine && cargo test --locked` | unit, replay, energy, comment and integration tests |
| 3 | `scripts/verify-kernel.sh` | physics kernel and dashcam, each: tests, release tests, clippy `-D warnings`, and a byte-identical `wasm32` package (wasm-bindgen 0.2.100). Dashcam also gets `wasm32` clippy |
| 4 | `scripts/lint-invariants.sh` | structural invariants: bind and Host guards, energy tagging, pinned ingest guards, privacy as the only path (live server check), zero comments, clippy |
| 5 | `python3 scripts/check-api-schema.py` | replay fixture matches `dashboard/api/schema.json` (gate 4 also checks a live snapshot) |
| 6 | `python3 scripts/check-public-fixtures.py` | public fixtures stay at or under 100 km/h, and replay traces carry no coordinates |
| 7 | `scripts/verify-insights.sh` | VIN decoder self-test and every insights query pack against the real schema |
| 8 | `scripts/verify-tla.sh --full` | TLC: every spec holds, every mutant is caught, every witness is reachable |
| 9 | `physics/pitot/regen-selftest.sh` | pitot `regen.sh` writes 16 summary rows, parallel output matches `JOBS=1`, and a broken mutant plus a vacuous witness fail the script |
| 10 | `scripts/privacy-guard.sh --all --history` | no VIN, GPS, secret or personal string in the tree or in any commit ever |

- `make install-hooks` sets `core.hooksPath=.githooks`. `.githooks/pre-commit` runs `privacy-guard.sh --staged` and then `scripts/gates.sh`. `.githooks/pre-push` re-runs `privacy-guard.sh --all --history`.
- Never bypass a hook with `--no-verify`, and never weaken a gate to get a commit through. Fix the code.
- Gates 8 and 9 need Java and `tla2tools.jar` (`make tools WITH_JDK=1` installs Temurin 21, or set `JAVA` and `TLA2TOOLS_JAR`). A missing toolchain is a failure, not a skip. The jar is sha256-pinned at TLA+ v1.8.0 in `scripts/fetch-tla-tools.sh`.
- `privacy-guard.sh` fails closed (exit 2) until it can see a personal denylist. Any one of these is enough: `PRIVACY_DENYLIST`, `PRIVACY_DENYLIST_FILE` (default `./.privacy-denylist.local`, git-ignored), `${XDG_CONFIG_HOME:-~/.config}/contactor/privacy-denylist`, or `$CONTACTOR_DATA_DIR/privacy-denylist.txt` (default `~/.contactor/privacy-denylist.txt`). `scripts/gates.sh` and `scripts/privacy-guard.sh` both take `--no-personal` and `--public-only` as the same switch, and only when you mean to skip personal terms. Never commit a denylist.

### 3. State machines and protocols ship with a TLC proof

Any new or changed state machine or concurrency protocol (episode lifecycle, contactor and precharge phases, stream handshakes, anything with states and transitions) gets a TLA+ spec under `formal/` before merge:

- TLC reports zero counterexamples (deadlock checking stays on).
- Every new invariant has a mutant under `mutant/` that TLC catches, and a witness that proves the guarded state is reachable.
- The cockpit's JavaScript mirror and the cfg INVARIANT list stay in sync (`scripts/lints/formal_js.sh` checks this).
- Pure filters and data guards (for example `engine/src/dash/ingest.rs`) are not state machines. They are covered by unit tests and the pinned constants in `invariants.py`.

### 4. Privacy is the only path

There is no unredacted snapshot. VIN, home location and personal data never appear in IDs, logs, the snapshot, or telemetry outputs.

- IDs use the salted vehicle key `vk<12 hex>` from `engine/src/vehicle_key.rs`, never the VIN. The salt lives in the DB `meta` table or `$CONTACTOR_DATA_DIR/vehicle-key.salt`, never in the repo.
- Every VIN shown anywhere is masked to 13 asterisks plus at most the last 4 characters (`*************XXXX`). `schema.json` pins `^\*{13}[A-Za-z0-9]{0,4}$`. Vehicle keys are `vk` plus 12 hex digits (`^vk[0-9a-f]{12}$`).
- Snapshot coordinates are always jittered 1 to 2 km and rounded to 3 decimals. Every point within 500 m of home is dropped, home `Location` nodes are removed from the metagraph, and the response is re-checked for leaks before it leaves the server (500 `PrivacyLeak` if anything survives).
- `source.privacy` and `share_card.privacy.redacted` are `const true` in the schema. `/api/health` always reports `"privacy": true`. No `privacy_on` field, no `--no-privacy` or `--raw` flag.
- `--privacy`, or `PRIVACY_MODE` set to `1`, `true`, `yes`, or `on`, omits lab-map locations on `/api/car`, `/api/charges`, and `/api/timeline`. `/api/drives/{id}/track` then returns 404 `{"error":"location_omitted","reason":"privacy"}`. Snapshot redaction stays on when that flag is off. Home for the 500 m geofence is `serve --home lat,lon`, or the most visited place. `--vin` selects the car.
- Enforced by `invariants.py` (`privacy_is_the_only_path`: no toggle, no VIN-formatted strings, and a live server on a synthetic DB returns no VIN fragment in body or logs, home null, nothing within 500 m of home, schema valid), `privacy.rs` unit tests, and `privacy-guard.sh`.

## Structural guard blocks

| Block | Where | Rule |
|-------|-------|------|
| WAKE-01 | `engine/src/dash/ingest.rs` (`wake_snapshots`, `parked_drain_spikes`) | A sample is quarantined if it lags ingest by 5 s or more, opens a burst after 300 s of silence and is superseded within 15 s (resends excluded). Parked drain above 15 kW flags the stale sample. The count is in `wake_frames_quarantined`. |
| RANGE-01 | `ingest::BOUNDS`, `per_km`, `energy_cap_kwh` | 22 signals are bounds-checked at ingest. Trip energy is capped at 1.1 times pack energy (130 kWh fallback). `per_km` is null when distance is under 1 km. |
| ENERGY-02 | `engine/src/energy.rs` | Counter divergence is compared only over a common window of 60 s or more. `energy_incomplete` is set when no EnergyRemaining sample lands within 600 s after Park. Confidence is high, low or none, with 1.0 kWh as the threshold. |
| PRIV-01 | `vehicle_key.rs`, `dash/privacy.rs` | See rule 4. |
| TIME-01 | `ingest::is_future`, `age_s`, `odometer_rollbacks` | Rows more than 120 s in the future, or before 2010, are excluded and counted. Age is clamped. An odometer rollback raises an anomaly chip. A missing or broken DB returns 503 on `/api/health` and `/api/snapshot`. |

The snapshot reports data-quality counters in `source.data_quality`.

## Working rules

- Read-only telemetry: no vehicle commands, no wakes.
- Synthetic data only in the repo (VINs like `XP7...`, made-up coordinates).
- Commits use the pseudonymous Huw01 GitHub noreply identity that `scripts/install-hooks.sh` sets.
- Pushing is a separate, explicit decision by the owner. An agent never pushes or creates a remote on its own.
