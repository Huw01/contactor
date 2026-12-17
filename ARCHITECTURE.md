# Architecture

Contactor is one read-only product for any Tesla. It listens to Fleet Telemetry. It never sends a vehicle command and never wakes the car.

## Data flow

Fleet Telemetry (mTLS) writes `logs/server.log`. The engine follows that log and stores every sample in one SQLite file. The schema is `SCHEMA_SQL` in `engine/src/store.rs` (WAL). `contactor serve` opens that file read-only and serves the dashboard.

```
Fleet Telemetry -> engine ingest -> SQLite (one schema) -> contactor serve -> pages
```

Pages: `/` Lab, `/drives`, `/cockpit`, `/consumer`, `/wiki`, `/replay`, `/dashcam`.

`physics/kernel` is the longitudinal model. The same crate builds the native tests and the `wasm32` package embedded for `/replay`. `dashcam/` is the MP4 SEI parser. The same crate builds the native CLI and the `wasm32` package for `/dashcam`. `formal/` holds the TLA+ specs (statechart, precharge, brake economics). `physics/pitot/` holds the aero, thermal, and power admission specs. Full TLC is `scripts/verify-tla.sh --full`. Open-Meteo fills `weather_cache`.

Private runtime data (the database, tokens, certs, `.env`) lives under `CONTACTOR_DATA_DIR` (default `~/.contactor`), outside the git checkout.

## Homes

| Path | Purpose |
|---|---|
| `engine/` | The one binary: ingest, SQLite store, dashboard server, VIN decode, tiles, CLI. |
| `physics/` | `kernel/`: champion longitudinal physics, native and wasm. `pitot/`: TLA+ admission specs. |
| `dashcam/` | MP4 SEI parser crate, native CLI and wasm for `/dashcam`. |
| `formal/` | TLA+ statechart, precharge, and brake-economics specs, plus mutants and witnesses. |
| `dashboard/` | Static pages embedded in the binary, the vendored map stack, and Ride Replay. |
| `insights/` | SQL query packs and verifiers against the generated schema. |
| `scripts/` | Gates, privacy guard, lints, schema and fixture checks, TLA tooling. |
| `vehicles/` | `registry.json` (5 families, 27 trims) and `vin-decoder.json` (embedded by `decode-vin`). |
| `config/` | `.env` and Fleet Telemetry field templates. Templates only. |
| `deploy/` | Docker Compose, the image, and macOS launchd templates. |
| `docs/` | Self-hosting, ADR-0001, dashcam notes, and screenshots. |
| `.github/` | CI. It runs the same gates as `scripts/gates.sh`. |
| `.githooks/` | Pre-commit runs the privacy guard and every gate. Pre-push re-runs the guard. |

`README.md`, `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, `SECURITY.md`, `LICENSE`, and this page are the public front door. `CLAUDE.md` only points at `AGENTS.md`. `Makefile` is the command index. `.privacy-allowlist` is the reviewed privacy-guard exception list. `.gitignore` keeps private data, meshes, tiles, and clips out of git.

New code belongs in one of these homes. A new state machine or concurrency protocol ships with a TLA+ spec under `formal/` before merge.

## Gates

`scripts/gates.sh` (`make gates`) runs nine gates. All of them must pass. `make verify-tla` runs gate 8.

| # | Gate | What it proves |
|---|---|---|
| 1 | `cargo clippy --all-targets --locked -- -D warnings` | No lint warnings. |
| 2 | `cargo test --locked` | Engine unit, replay, energy, and integration tests. |
| 3 | `scripts/verify-kernel.sh` | Kernel and dashcam tests, clippy, and byte-identical wasm packages. |
| 4 | `scripts/lint-invariants.sh` | Structural invariants, including privacy as the only path. |
| 5 | `scripts/check-api-schema.py` | The replay fixture matches `dashboard/api/schema.json`. |
| 6 | `scripts/check-public-fixtures.py` | Public fixtures stay at or under 100 km/h. Replay traces carry no coordinates. |
| 7 | `scripts/verify-insights.sh` | VIN decoder self-test and every insights pack against the schema. |
| 8 | `scripts/verify-tla.sh --full` | Every spec holds, every mutant is caught, every witness is reachable. |
| 9 | `scripts/privacy-guard.sh --all --history` | No VIN, GPS, secret, or personal string in the tree or in any commit. |

Gate 8 needs Java and the sha256-pinned TLA+ tools jar (`make tools WITH_JDK=1`).

## Privacy

Snapshot redaction is always on. `/api/health` reports `"privacy": true`.

- IDs use the salted vehicle key `vk<12 hex>` from `engine/src/vehicle_key.rs`. A VIN on screen is masked to its last 4 characters.
- Snapshot coordinates are jittered 1 to 2 km and rounded to 3 decimals. Points within 500 m of home are dropped, and home `Location` nodes are removed. The server checks the body again before it leaves.
- `source.privacy` and `share_card.privacy.redacted` stay true. The schema pins both.
- `--privacy` or `PRIVACY_MODE=true` omits lab-map locations on `/api/car`, `/api/charges`, `/api/timeline`, and `/api/drives/{id}/track`. Without the flag, the lab map on localhost can show the newest fix. Snapshot redaction stays on either way.
- Home for the 500 m geofence is `contactor serve --home lat,lon`. When that flag is absent, home is the most visited place. `--vin` selects the car.

Rule 4 in [AGENTS.md](AGENTS.md) is the enforced version of this model. [SECURITY.md](SECURITY.md) is the operator view.
