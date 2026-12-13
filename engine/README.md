# Contactor

Tesla Lab's Fleet Telemetry consumer, in Rust. It is a drop-in replacement for `telemetry/consumer.py`.

fleet-telemetry `logs/server.log` -> **contactor** -> `raw_telemetry.db` (SQLite, every raw sample) -> local Neo4j (episodes only)

- `src/domain.rs`: the pure state machine. `ActiveEpisode::{None, Parked{park, charge}, Driving{trip}}` rules out a Trip overlapping a park or charge session, and rules out an orphan ChargeSession. `PackVoltageReading` keeps open-contactor bleed voltage out of BatterySnapshot. `ContextBinding` defers Place/Weather binding until it can be done, and retries the weather lookup every 300 s.
- `src/engine.rs`: runs the domain effects against SQLite and a `GraphSink` (`Neo4jSink` over the Query API v2, `FakeSink` for tests, `JsonlSink` for `--dry-run`).
- `src/dash/`: `contactor serve`, the dashboard and read-only API (stdlib `TcpListener`, pages/schema/fixture embedded). `live.rs` reads SQLite read-only, `replay.rs` serves the synthetic fixture, `physics.rs`/`statechart.rs`/`privacy.rs` build the snapshot, `serve.rs` holds the Host/Origin guard, headers and SSE.
- `src/vin.rs`: `contactor decode-vin`, driven by `../vehicles/vin-decoder.json` (16 synthetic test cases).
- Schema, Cypher, ids, and state JSON are unchanged from consumer.py, so no migration is needed and you can roll back either way.

```
contactor --follow [FILE]        # tail server.log (offset kept in the meta table)
contactor --replay-db            # rebuild episodes from SQLite
contactor --stdin                # fleet-telemetry ... | contactor --stdin
contactor --self-test            # synthetic day through the real engine, temp SQLite + FakeSink (never touches Neo4j)
contactor --init                 # Neo4j episode constraints/indexes
  [--db PATH] [--log PATH] [--env PATH] [--offline] [--dry-run]
contactor serve [--port N] [--host H] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--vehicles PATH] [--privacy]
contactor decode-vin <VIN> [--json] | --self-test
contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--decel MPS2] | --self-test
```

`parity/` runs consumer.py and contactor on the same input and diffs every Cypher call (`compare.py`).
Contactor never sends a command to the car and never prints credentials.
