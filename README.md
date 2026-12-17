# Contactor

**Zero-wake, formally verified Tesla telemetry.** Contactor listens to your car's own Fleet Telemetry stream, so it never wakes the car (**$0.00** in wake fees). It stores every signal in SQLite and turns those rows into winter physics and episodes: parked, charging, driving. The state machine behind it is model-checked with TLA+.

Self-hosted, read-only, MIT. This repo is **framework code only**: your VIN, location, tokens and database live in a separate private folder and never touch git.

| | |
|---|---|
| **Zero-wake** | Streams from the car. No polling, no `wake_up` calls ($0.02 each). |
| **Verified** | 157-state TLA+/TLC model, 0 violations, 3/3 mutants caught. |
| **Winter-aware** | Battery-heater watts are gated out of the rolling-resistance fit. The fit reports the `Crr` bias those watts would have added. |
| **Every Tesla** | 5 model families, 27 trims, plus a VIN decoder. |
| **Read-only** | Contactor never sends a command to the car. |
| **Public-safe** | Two-Directory Rule + privacy guard: the repo cannot hold your data. |

## Try it in one command

```bash
git clone https://github.com/Huw01/contactor.git && cd contactor
make demo        # synthetic cold-climate winter replay on http://127.0.0.1:8767. No Tesla account and no database.
```

Needs Rust 1.85+ and the committed `Cargo.lock` (CI builds with Rust 1.100.1). Everything runs from one binary, `engine/target/release/contactor`. `make help` lists the rest.

## Seven views, one API

**Lab**: the home screen. Live car state, chapters, charge detail and a self-hosted map. (`/`)

<p>
  <img src="docs/assets/lab-home-1440x900.png" width="32%" alt="Lab home, desktop">
  <img src="docs/assets/lab-map-1440x900.png" width="32%" alt="Lab map, desktop">
  <img src="docs/assets/lab-replay-1440x900.png" width="32%" alt="Lab replay, desktop">
</p>
<p>
  <img src="docs/assets/lab-home-412x915.png" width="24%" alt="Lab home, phone">
  <img src="docs/assets/lab-map-412x915.png" width="24%" alt="Lab map, phone">
  <img src="docs/assets/lab-replay-412x915.png" width="24%" alt="Lab replay, phone">
</p>

**Drives**: recorded drives and charge sessions, with distance, energy and Wh/km. (`/drives`)

**Cockpit**: the engineer's view. Live statechart, invariants, voltage band, battery and physics panels, and the episode graph rebuilt from SQLite. (`/cockpit`)

![Cockpit overview](docs/assets/cockpit-overview.png)

**Consumer**: your morning brief in 3 seconds. 24 h ribbon, overnight soak, a share card with the VIN masked and GPS fuzzed. Daylight and Obsidian themes. (`/consumer`)

<p>
  <img src="docs/assets/consumer-daylight.png" width="49%" alt="Consumer view, Daylight theme">
  <img src="docs/assets/consumer-obsidian.png" width="49%" alt="Consumer view, Obsidian theme">
</p>

**Mechanical Engineer's Wiki**: 7 articles (HV contactor precharge, LFP top-balance, cold regen thermal, quantization noise folding, pitot aero and heater bias, TLA+ verification, zero-wake economics) with diagrams driven by the same numbers as the car. (`/wiki`)

<p>
  <img src="docs/assets/wiki-pitot.png" width="49%" alt="Wiki: pitot-tube physics">
  <img src="docs/assets/wiki-tla.png" width="49%" alt="Wiki: TLA+ formal verification">
</p>

**Ride Replay**: the physics kernel in the browser, built from the same crate as the native tests. (`/replay`)

**Dashcam**: local MP4 SEI preview. The clip stays on this machine. (`/dashcam`)

All screenshots come from the synthetic replay.

## Architecture

```mermaid
flowchart LR
  V["Any Tesla"] -->|"Fleet Telemetry (mTLS)"| T["fleet-telemetry server"]
  T -->|"logs/server.log"| C["contactor engine (Rust, native)"]
  C -->|"every raw sample"| S[("SQLite WAL")]
  S --> A["contactor serve (read-only API)"]
  A --> D["Dashboard: Lab / Drives / Cockpit / Consumer / Wiki / Replay / Dashcam"]
  O["Open-Meteo weather"] --> C
```

The database is one SQLite file, `raw_telemetry.db`, defined by `SCHEMA_SQL` in `engine/src/store.rs`. Each signal is its own row. `samples` holds one row per vehicle, timestamp, and signal name (`num`, `txt`, or `lat`/`lon`, plus `resend` and `recv_ts`), including the ~60 V open-contactor wake readings. `events` holds records whose kind is not `V`, `state` holds the open episode machine as JSON, `meta` holds the log offset and the vehicle-key salt, and `weather_cache` holds Open-Meteo observations. `contactor serve` opens that file read-only. Parked, charging, and driving episodes in the API are rebuilt from `Gear`, `DetailedChargeState`, charging power, `weather_cache`, and `Version`.

`PackVoltage` under 200 V is an open-contactor reading (`PackVoltageReading` in `engine/src/domain.rs`) and is left out of any pack-voltage reading the dashboard treats as a closed bus. The cockpit episode graph is the `metagraph` object `live.rs` builds from this SQLite file. The `engine/` crate is the native binary. `physics/kernel` and `dashcam` are the crates that also build `wasm32-unknown-unknown`. An existing database that still has an `outbox` table drops it the next time it is opened.

### Framework vs. private runtime data

```mermaid
flowchart TB
  subgraph PUB["~/src/contactor : PUBLIC git repo (git pull)"]
    E["engine/"] --- DB["dashboard/"] --- FM["formal/ + physics/"] --- IN["insights/ + vehicles/"] --- CF["config/*.example"]
  end
  subgraph PRIV["~/.contactor or CONTACTOR_DATA_DIR : PRIVATE, never in git"]
    ENV[".env + tokens"] --- RAW["raw_telemetry.db"] --- CERT["certs/ + keys/"] --- LOG["logs/server.log"] --- DEN["privacy-denylist.txt"]
  end
  PUB -. "reads path from CONTACTOR_DATA_DIR" .-> PRIV
  PRIV -. "scanned by" .-> G["scripts/privacy-guard.sh (pre-commit + make privacy-check)"]
  G -. "blocks commit" .-> PUB
```

The code finds your data through one variable and ships only *templates* (`config/*.example`). That is what lets the repo stay public and current while your car's data stays yours. Details: [docs/SELF-HOSTING.md](docs/SELF-HOSTING.md).

## Layout

| Path | What |
|---|---|
| `engine/` | The one native `contactor` binary: ingest (`server.log` into SQLite), `contactor serve` (dashboard + read-only API), `contactor decode-vin`, `contactor critical-segments`, `contactor dashcam`. |
| `dashboard/` | Lab (`/`), Drives (`/drives`), Cockpit, Consumer, Wiki, Ride Replay (`/replay`), and Dashcam (`/dashcam`). `api/` holds the contract, JSON schema, and replay fixture. Pages are embedded in the binary at build time. |
| `dashcam/` | Dashcam MP4 SEI parser. Native library for the CLI and `wasm32-unknown-unknown` for `/dashcam`. |
| `formal/statechart/` | `TeslaMetagraph.tla` + `.cfg` + mutants: 157 states, 0 violations. |
| `formal/layers/contactor-precharge/` | HV contactor and precharge TLA+ layer. |
| `formal/brake-economics/` | Friction-versus-regen bookkeeping, checked by TLC. |
| `formal/physics/` | Lean 4 development of the champion longitudinal model. |
| `physics/kernel/` | Champion ODE, RTS grade, thermal, brake economics, and privacy kernel. Native and `wasm32-unknown-unknown`. |
| `physics/pitot/` | Pitot aerodynamics physics layer (TLA+ and scripts). |
| `insights/` | 4 query packs (aero-winter, battery-lfp, driving-fsd, ops-anomalies). SQL runs against `SCHEMA_SQL`. |
| `vehicles/` | `registry.json` (5 families, 27 trims, wheel modifiers, VIN tables) and `vin-decoder.json`, the tables `contactor decode-vin` embeds. |
| `config/` | Templates only: `vehicle-fields.example.json` (58 Fleet Telemetry fields), `contactor.env.example`. |
| `deploy/` | Docker Compose and macOS launchd files. |
| `scripts/` | Privacy guard, schema check, TLA tool fetcher. |
| `docs/` | [Self-hosting](docs/SELF-HOSTING.md), [ADR-0001 canonical energy counter](docs/ADR-0001-canonical-energy-counter.md), [dashcam parser](docs/dashcam.md), [dashcam SEI filters](docs/dashcam-sei.md), and screenshots. |

Decode a VIN: `contactor decode-vin <VIN>` (JSON out; `--self-test` runs the 16 synthetic cases).

Critical windows from a telemetry DB or a 30-36 Hz dashcam JSONL stream: `contactor critical-segments --db PATH` or `--jsonl PATH` (`--self-test` uses synthetic frames only). The same summary is `GET /api/critical-segments` on `contactor serve`. Absolute GPS is not emitted.

Dashcam clip import (local file only): `contactor dashcam <file.mp4> [more.mp4 ...] --format csv|json [--out PATH]`. See [docs/dashcam.md](docs/dashcam.md). The same parser runs in the browser at `/dashcam`.

## Make targets

| Target | What it does |
|---|---|
| `make demo` | Replay dashboard on `127.0.0.1:8767`, zero hardware |
| `make test` | Rust tests + self-test, VIN decoder, API schema check, query packs |
| `make privacy-check` | `scripts/privacy-guard.sh --all` over the tracked tree |
| `make install-hooks` | Run the privacy guard before every commit |
| `make gates` | All nine gates in [AGENTS.md](AGENTS.md), including full TLC and the privacy guard |
| `make verify-tla` | Full TLC: `scripts/verify-tla.sh --full` (every spec, mutant, and witness) |
| `make up` | `docker compose up -d` (dashboard on `127.0.0.1`). `COMPOSE_PROFILES=live` also starts the engine following `server.log`. |

## Run it on your own car

Follow [docs/SELF-HOSTING.md](docs/SELF-HOSTING.md): domain and public key, developer.tesla.com app, OAuth, virtual key pairing, fleet-telemetry server, then `contactor --follow` and the dashboard under launchd or Docker. Cost math is there too: about $5 a month in streamed signals, $0 in wakes.

## Security

Read-only, localhost-only, no auth (so never expose it), secrets outside git. Full model and how to report a problem: [SECURITY.md](SECURITY.md). A leaked Tesla key or token can unlock or drive a car; treat `$CONTACTOR_DATA_DIR` like a password vault.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md): `make install-hooks`, `make test`, `make privacy-check`.

## Status

Early (v0.2.0, the `engine` crate version). The vehicle registry covers 5 families and 27 trims, for any Tesla. Issues and PRs welcome.

## License

MIT. Copyright (c) 2026 Huw01. Not affiliated with Tesla, Inc.
