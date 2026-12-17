# Contactor engine

Native Rust binary for Tesla Fleet Telemetry. `physics/kernel` and `dashcam` are the crates that also build `wasm32-unknown-unknown`.

fleet-telemetry `logs/server.log` -> **contactor** -> `raw_telemetry.db` (SQLite).

`src/store.rs` `SCHEMA_SQL` is the store:

| Table | Rows |
|---|---|
| `samples` | One per vehicle, timestamp, and signal name: `num`, `txt`, or `lat`/`lon`, plus `resend` and `recv_ts`. `VehicleSpeed` and `Odometer` are stored as delivered, in miles. A kilometre value uses `src/engine.rs` `MI` (`1.609344` km per mile), re-exported by `src/dash/util.rs`. |
| `events` | Records whose kind is not `V` (not a vehicle sample). Indexed on `(vin, kind, ts)`. |
| `state` | JSON for the open episode machine, one row per vehicle. Unknown keys in an older row are ignored on load. |
| `meta` | Log follow offset and the vehicle-key salt. |
| `weather_cache` | Open-Meteo observations. The primary key is `OBS-<lat>_<lon>-<hour>` (`synthetic-` prefixed in synthetic mode), with latitude and longitude rounded to 0.1° and the hour in UTC. The JSON body's `obs_id` is `wx-<lat>_<lon>-<hour>` with the same prefix and rounding. The two spellings stay distinct. |

`migrate` adds `samples.recv_ts` when an older file lacks it, and drops a legacy `outbox` table if one is still there. Both steps are safe to run again. `SCHEMA_SQL` creates `events_vin_kind_ts` on every open.

- `src/domain.rs`: the pure state machine. `ActiveEpisode::{None, Parked{park, charge}, Driving{trip}}` rules out a Trip overlapping a park or charge session, and rules out an orphan ChargeSession. `PackVoltageReading` keeps readings under 200 V out of a closed-bus voltage. `ContextBinding` defers place and weather binding until it can be done, and retries the weather lookup every 300 s.
- `src/engine.rs`: runs those effects. Samples, events, state, and weather land in SQLite. An `IsResend` frame is stored and does not move the episode machine; a number counts only when it is finite and non-zero (`dash::util::json_truthy`). Place and weather ids are stored on the open episode in `state`. `--replay-db` rebuilds that state from the non-resend rows and keeps the savepoint only when the rebuild finishes. `contactor serve` rebuilds parked, charging, and driving episodes from `samples`, `weather_cache`, and `Version`.
- `src/dash/`: `contactor serve`, the dashboard and read-only API (stdlib `TcpListener`, pages, schema, and fixture embedded). `live.rs` reads SQLite read-only and rebuilds the `metagraph` section from those rows. Live responses omit `BatterySnapshot` nodes. `replay.rs` serves the synthetic fixture. `physics.rs`, `statechart.rs`, and `privacy.rs` build the snapshot. `serve.rs` holds the Host/Origin guard, headers, and SSE.
- `src/vin.rs`: `contactor decode-vin`, driven by `../vehicles/vin-decoder.json` (16 synthetic test cases).

```
usage: contactor (--follow [FILE] | --stdin | --replay-db | --self-test | --init) [--data-dir DIR] [--db PATH] [--log PATH] [--env PATH] [--offline]
       contactor serve [--port N] [--host 127.0.0.1|localhost] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--tiles-dir DIR] [--vehicles PATH] [--fixture PATH] [--privacy] [--home LAT,LON] [--vin VIN] [--tz NAME|NAME,±HH:MM,north_america|europe|none] [--fake-now SEC]
       contactor tiles fetch --bbox W,S,E,N [--maxzoom N] [--source URL] [--tiles-dir DIR] [--name FILE]
       contactor decode-vin <VIN> [<VIN> ...] [--json] | --self-test
       contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--vin VIN] [--salt SALT] [--decel MPS2] [--friction-j J] [--current-a A] [--sag-v V] [--mass KG] [--regen-cap MPS2] | --self-test
       contactor dashcam <file.mp4> [more.mp4 ...] [--format csv|json] [--out PATH]
```

Unset `--tz` and `CONTACTOR_TZ` use the host zone: the `TZ` environment variable, otherwise the `/etc/localtime` symlink target, otherwise `UTC`. `--tz` overrides. `America/Toronto` is that city, standard offset -05:00, `north_america` daylight saving. Any other zone is `NAME,±HH:MM,north_america|europe|none`.

`--follow` keeps its byte offset in the `meta` table. `--offline` skips Open-Meteo. Weather that was already cached is still read.

Contactor never sends a command to the car and never prints credentials.
