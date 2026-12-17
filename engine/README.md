# Contactor engine

Native Rust binary for Tesla Fleet Telemetry. `physics/kernel` and `dashcam` are the crates that also build `wasm32-unknown-unknown`.

fleet-telemetry `logs/server.log` -> **contactor** -> `raw_telemetry.db` (SQLite).

`src/store.rs` `SCHEMA_SQL` is the store:

| Table | Rows |
|---|---|
| `samples` | One per vehicle, timestamp, and signal name: `num`, `txt`, or `lat`/`lon`, plus `resend` and `recv_ts`. |
| `events` | Records whose kind is not `V` (not a vehicle sample). |
| `state` | JSON for the open episode machine, one row per vehicle. |
| `meta` | Log follow offset and the vehicle-key salt. |
| `weather_cache` | Open-Meteo observations, keyed by `obs_id`. |

`migrate` adds `samples.recv_ts` when an older file lacks it, and drops a legacy `outbox` table if one is still there. Both steps are safe to run again.

- `src/domain.rs`: the pure state machine. `ActiveEpisode::{None, Parked{park, charge}, Driving{trip}}` rules out a Trip overlapping a park or charge session, and rules out an orphan ChargeSession. `PackVoltageReading` keeps readings under 200 V out of a closed-bus voltage. `ContextBinding` defers place and weather binding until it can be done, and retries the weather lookup every 300 s.
- `src/engine.rs`: runs those effects. Samples, events, state, and weather land in SQLite. Place and weather ids are stored on the open episode in `state`. `contactor serve` rebuilds parked, charging, and driving episodes from `samples`, `weather_cache`, and `Version`.
- `src/dash/`: `contactor serve`, the dashboard and read-only API (stdlib `TcpListener`, pages, schema, and fixture embedded). `live.rs` reads SQLite read-only and rebuilds the `metagraph` section from those rows. Live responses omit `BatterySnapshot` nodes. `replay.rs` serves the synthetic fixture. `physics.rs`, `statechart.rs`, and `privacy.rs` build the snapshot. `serve.rs` holds the Host/Origin guard, headers, and SSE.
- `src/vin.rs`: `contactor decode-vin`, driven by `../vehicles/vin-decoder.json` (16 synthetic test cases).

```
contactor --follow [FILE]        # tail server.log (offset kept in the meta table)
contactor --replay-db            # rebuild episode state from SQLite
contactor --stdin                # fleet-telemetry ... | contactor --stdin
contactor --self-test            # synthetic day, temp SQLite
contactor --init                 # create SCHEMA_SQL
  [--db PATH] [--log PATH] [--env PATH] [--offline]
contactor serve [--port N] [--host H] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--vehicles PATH] [--privacy]
contactor decode-vin <VIN> [--json] | --self-test
contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--decel MPS2] | --self-test
```

`--offline` skips Open-Meteo. Weather that was already cached is still read.

Contactor never sends a command to the car and never prints credentials.
