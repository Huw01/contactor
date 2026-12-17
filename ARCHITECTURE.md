# Architecture

Contactor is one read-only product for any Tesla. It listens to Fleet Telemetry. It never sends a vehicle command and never wakes the car.

## Data flow

Fleet Telemetry (mTLS) writes `logs/server.log`. The engine follows that log and stores every sample in one SQLite file. The schema is `SCHEMA_SQL` in `engine/src/store.rs` (WAL). `contactor serve` opens that file read-only and serves the dashboard.

```
Fleet Telemetry -> engine ingest -> SQLite (one schema) -> contactor serve -> pages
```

Pages: `/` Lab, `/drives`, `/cockpit`, `/consumer`, `/wiki`, `/replay`, `/dashcam`.

## Store

`raw_telemetry.db` is the only store (`SCHEMA_SQL` in `engine/src/store.rs`, WAL). Five tables: `samples`, `events`, `state`, `meta`, `weather_cache`. `samples` is one row per vehicle, timestamp, and signal. `VehicleSpeed` and `Odometer` stay in miles until a reader converts them (`engine/src/engine.rs` `MI` is 1.609344). `events` holds records whose kind is not `V`. `state` is the open episode machine as JSON. `meta` holds the log follow offset and `vehicle_key_salt`. `weather_cache` holds Open-Meteo observations. `contactor serve` opens the file `SQLITE_OPEN_READ_ONLY` with `PRAGMA query_only=1`. The ingest open (`--init`, `--follow`, `--stdin`, `--replay-db`) drops a legacy `outbox` table. `PackVoltage` under 200 V stays in `samples` and is not a closed-bus reading (`PackVoltageReading` in `engine/src/domain.rs`). The cockpit graph is the `metagraph` `live.rs` builds from these rows. Column notes and the CLI usage string are in [engine/README.md](engine/README.md).

`physics/kernel` is the longitudinal model. The same crate builds the native tests and the `wasm32` package embedded for `/replay`. `dashcam/` is the MP4 SEI parser. The same crate builds the native CLI and the `wasm32` package for `/dashcam`. `formal/` holds the TLA+ specs (statechart, precharge, brake economics). `physics/pitot/` holds the aero, thermal, and power admission specs. Full TLC is `scripts/verify-tla.sh --full`. Open-Meteo fills `weather_cache`.

Private runtime data (the database, tokens, certs, `.env`) lives outside the git checkout. The directory is `--data-dir`, else `CONTACTOR_DATA_DIR`, else `~/.tesla/telemetry` when that directory already contains `raw_telemetry.db`, else `~/.contactor`, else `./data` when `HOME` is unset.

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

`make gates` runs `scripts/gates.sh`. The ten commands, in order, are the table in [AGENTS.md](AGENTS.md). `make verify-tla` runs `scripts/verify-tla.sh --full` on its own. Gates 8 and 9 need Java and the sha256-pinned TLA+ tools jar (`make tools WITH_JDK=1` installs Temurin 21).

## Privacy

Snapshot redaction is always on. `/api/health` reports `"privacy": true`. Rule 4 in [AGENTS.md](AGENTS.md) is the enforced version: salted `vk` plus 12 hex digits, VIN masked to 13 asterisks and at most the last 4 characters, coordinates jittered 1 to 2 km and rounded to 3 decimals, points within 500 m of home dropped. [SECURITY.md](SECURITY.md) is the operator view.

`--privacy`, or `PRIVACY_MODE` set to `1`, `true`, `yes`, or `on`, omits lab-map locations on `/api/car`, `/api/charges`, and `/api/timeline`. `/api/drives/{id}/track` then returns 404 `{"error":"location_omitted","reason":"privacy"}`. With the flag off, the lab map on localhost can show the newest fix. Snapshot redaction stays on either way. Home for the 500 m geofence is `contactor serve --home lat,lon`, or the most visited place when that flag is absent. `--vin` selects the car. The civil clock defaults to the host zone: the `TZ` environment variable, otherwise the `/etc/localtime` symlink target, otherwise `UTC`. `--tz` or `CONTACTOR_TZ` overrides that. `America/Toronto` is that city (standard offset -05:00, `north_america` daylight saving). Any other explicit zone is `NAME,±HH:MM,north_america|europe|none`.
