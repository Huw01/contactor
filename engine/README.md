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
| `outbox` | Cypher waiting on the graph sink. FIFO by `id`. A row at 20 attempts is a dead letter and stays. |

- `src/domain.rs`: the pure state machine. `ActiveEpisode::{None, Parked{park, charge}, Driving{trip}}` rules out a Trip overlapping a park or charge session, and rules out an orphan ChargeSession. `PackVoltageReading` keeps readings under 200 V out of battery snapshots. `ContextBinding` defers place and weather binding until it can be done, and retries the weather lookup every 300 s.
- `src/engine.rs`: runs those effects. Samples, events, state, and weather land in SQLite. Episode, place, weather, firmware, and battery-snapshot writes also leave as Cypher through a `GraphSink`.
- `src/sink.rs`: `Neo4jSink` posts to the localhost Query API v2 and refuses any other host. `JsonlSink` is `--dry-run`. `FakeSink` is for tests.
- A transient `Neo4jSink` error inserts the statement into `outbox`. Later ticks drain it in `id` order. That table exists to feed the graph sink.
- `src/dash/`: `contactor serve`, the dashboard and read-only API (stdlib `TcpListener`, pages, schema, and fixture embedded). `live.rs` reads SQLite read-only and rebuilds the `metagraph` section from `samples`, `weather_cache`, and `Version`. Live responses omit `BatterySnapshot` nodes. `replay.rs` serves the synthetic fixture. `physics.rs`, `statechart.rs`, and `privacy.rs` build the snapshot. `serve.rs` holds the Host/Origin guard, headers, and SSE.
- `src/vin.rs`: `contactor decode-vin`, driven by `../vehicles/vin-decoder.json` (16 synthetic test cases).

```
contactor --follow [FILE]        # tail server.log (offset kept in the meta table)
contactor --replay-db            # rebuild episodes from SQLite
contactor --stdin                # fleet-telemetry ... | contactor --stdin
contactor --self-test            # synthetic day, temp SQLite, FakeSink
contactor --init                 # create SCHEMA_SQL; without --dry-run, also run the three Cypher constraints
  [--db PATH] [--log PATH] [--env PATH] [--offline] [--dry-run]
contactor serve [--port N] [--host H] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--vehicles PATH] [--privacy]
contactor decode-vin <VIN> [--json] | --self-test
contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--decel MPS2] | --self-test
```

`--init` without `--dry-run` needs `NEO4J_USERNAME` and `NEO4J_PASSWORD` in the env file (`NEO4J_HTTP` defaults to `http://127.0.0.1:7474`). `--dry-run` prints the Cypher as JSON lines through `JsonlSink`.

`parity/compare.py` diffs two JSONL logs of Cypher calls. `parity/py_record.py` imports a `consumer` module from `TESLA_LAB_PY` or `./telemetry`. That module is not in this repo.

Contactor never sends a command to the car and never prints credentials.
