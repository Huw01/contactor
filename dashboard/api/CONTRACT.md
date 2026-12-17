# Contactor Live Dashboard API - contract `contactor-dashboard-api/1`

Engine: `contactor 0.2.0`. The server is read-only: it serves stored telemetry and does not send vehicle commands or write SQLite.

## Run

```
contactor serve --mode auto
contactor serve --db /path/raw_telemetry.db --mode live
contactor serve --mode replay --privacy --port 0
cd engine && cargo test --locked --test serve
```

* Served by the `contactor` binary (Rust, stdlib `TcpListener`). Pages, `schema.json`, and `replay-fixture.json` are embedded. The process binds `127.0.0.1` only. `--host 0.0.0.0` is accepted only with `CONTACTOR_IN_CONTAINER=1`. GET and HEAD are the allowed methods (anything else is 405). Host must be `127.0.0.1` or `localhost`, and Origin must be absent or that same localhost port (else 403).
* Live mode opens `--db` with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only=1`. For a WAL database the `-shm` file has to be readable beside it.
* `--vin` selects the car. `--home lat,lon` is the home hint used when the snapshot has no home coordinate. `--fixture` swaps the replay file.
* `--tiles-dir` (default `~/.local/share/contactor/tiles`, or `CONTACTOR_TILES_DIR`) is where `GET /tiles/{name}.pmtiles` reads archives. Nothing in that directory is committed. `contactor tiles fetch --bbox W,S,E,N` runs the `pmtiles` CLI and sends only that bbox.

## Privacy

Snapshot redaction is always on. `App::snapshot` runs `Privacy::apply` before the body leaves the process, in replay and in live:

* `source.privacy` is `true`. `GET /api/health` reports `privacy: true` as well.
* The VIN is masked to 13 asterisks and at most the last 4 characters (`*************XXXX`).
* `source.vehicle.home` is `null`. The home label is replaced.
* Each surviving coordinate is shifted by one rigid offset of 1 to 2 km and rounded to 3 decimal places. `share_card.privacy.gps_precision_decimals` is `3`.
* A point within 500 m of home is dropped. Metagraph `Location` nodes inside that geofence are removed, with the edges that touch them.
* A body that still contains the VIN, or a coordinate inside the home geofence, is HTTP 500 `PrivacyLeak`.

`--privacy`, and `PRIVACY_MODE=1`, do not turn that snapshot pass on or off. The flag only omits lab locations. `GET /api/car`, `GET /api/charges`, and `GET /api/timeline` then leave coordinates out, and `GET /api/drives/{id}/track` is 404 `{"error":"location_omitted","reason":"privacy"}`.

## Endpoints

| Path | What |
|---|---|
| `GET /api/snapshot` | one JSON document. Top-level shape is `#/$defs/snapshot` in `schema.json`. `tz` is a free string, the configured civil zone name |
| `GET /api/stream` | Server-Sent Events. Query: `interval` seconds (default 2 in replay, 5 in live, minimum 0.05), `max` events then `bye` (0 means unlimited), `snapshot_every` seconds (default 60, minimum 1) |
| `GET /api/schema` | the JSON Schema |
| `GET /api/health` | `{ok, mode, privacy, api_version, engine}`. `privacy` is `true`. A missing database is 503 |
| `GET /api/vehicles` | the vehicle registry |
| `GET /api/critical-segments` | critical windows from live SQLite (empty `segments` in replay). Query: `from`, `to`, `decel`, `friction_j`, `current_a`, `sag_v`. No VIN and no absolute GPS |
| `GET /api/drives` | drives and charge sessions, newest first. No VIN, no place names, no latitude or longitude. Drive geometry is relative metres |
| `GET /api/drives/{id}` | one drive or charge. `{id}` is the stored id or `d-<unix>` / `c-<unix>`. The first and last 500 m are removed and the kept track is rebased to the origin. A drive shorter than 1 km returns stats and an empty `samples` array |
| `GET /api/drives/{id}/track` | absolute `lat`/`lon` after that same 500 m strip. Omitted when `--privacy` is set |
| `GET /api/car` | lab car. `location` is null when `--privacy` is set. Shape `#/$defs/car` |
| `GET /api/charges` | charge sessions. `location` is null when `--privacy` is set |
| `GET /api/charges/{id}` | one session. `{id}` is the stored id or `c-<unix>` |
| `GET /api/timeline?days=N` | park, drive, and charge episodes. `days` is an integer from 1 to 120 (default 14) |
| `GET /api/tiles` | names of `*.pmtiles` files. No coordinates |
| `GET /tiles/{name}.pmtiles` | the archive, including `Range` |
| `GET /` and `GET /home` | Tesla Lab |
| `GET /drives` | drive reviewer |
| `GET /cockpit` | engineering snapshot |
| `GET /consumer` | day view |
| `GET /wiki` | explainers |
| `GET /replay` | ride replay |
| `GET /dashcam` | local MP4 drop zone |

### SSE

`hello` is `{api_version, mode, privacy, server_ts, retry_ms, sections}`, then `snapshot` (the full document) and `car`. Each tick sends `live` `{cursor_ts, live}`, `car`, `transition`, and `gate_sample`. `heartbeat` is `{ts, seq}` about every 15 seconds. `bye` is `{reason, ts}` with `reason` of `max_events` or `error`. Payloads use the `sse_*` definitions in `schema.json`. Replay advances 150 seconds of car time per tick and wraps the fixture day.

## Snapshot

`source.privacy` is `const true`. Sections are `live`, `statechart`, `morning_brief`, `timeline_24h`, `gate_samples`, `physics_trips`, `charge_sessions`, `lfp_health`, and `metagraph`. `morning_brief.wake_cost_usd` is optional and the pages do not show it. `lfp_health.baseline` is an object or null. Each `physics_trips` entry carries the engine fit in `fit`: `cda_m2`, `crr`, `all_points_cda_m2`, `all_points_crr`, and `heater_bias_pct_crr`. The cockpit plots those fields.

`replay-fixture.json` is synthetic. Its coordinates are metres from a synthetic origin near 0,0, with the first and last 500 m of each track removed, and speeds stay at or under 94 km/h.
