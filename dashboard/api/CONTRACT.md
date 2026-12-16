# Contactor Live Dashboard API - contract `contactor-dashboard-api/1`

TL-18, swarm slice 3/3 (api-brief). Engine: `contactor 0.2.0`. Everything here is **read-only**: it never calls Tesla, never wakes the car ($0.00), never touches Neo4j, never writes SQLite.

## Run

```
contactor serve --mode auto                                  # live if the db has >= 1 trip, else replay fixture
contactor serve --db /path/raw_telemetry.db --mode live      # the engine's SQLite file, opened read-only + query_only
contactor serve --mode replay --privacy --port 0             # share mode; --port 0 = ephemeral, prints LISTENING http://127.0.0.1:PORT ...
cd engine && cargo test --locked --test serve                # end-to-end route, guard, SSE and read-only checks
```

* Served by the `contactor` binary (Rust, stdlib TcpListener; pages, schema and fixture embedded). Binds `127.0.0.1` only; `--host 0.0.0.0` is accepted only with `CONTACTOR_IN_CONTAINER=1`. GET only (POST -> 405). Host must be `127.0.0.1`/`localhost`, Origin must be absent or localhost (else 403: DNS-rebinding guard). Fine behind an SSH tunnel; do not put it on a public port without auth.
* Live DB default: `--db` required for live. It is opened `SQLITE_OPEN_READ_ONLY` with `PRAGMA query_only=1`. For a WAL-mode DB the `-shm` file must be readable next to it (SQLite limitation); the main file and the WAL are never written.
* `--vin` picks the car (default: most recently seen). `--home lat,lon` sets home for fuzzing (default: most visited Place). `--fixture` swaps the replay file.
* `--privacy` (or `PRIVACY_MODE=1`) drops coordinates from `/api/car`, `/api/charges`, `/api/timeline` and `/api/drives/{id}/track`. They are left out, not jittered. Without that flag the lab map on localhost can show the newest SQLite fix, and replay mode shows the synthetic demo anchor already in the fixture.
* `--tiles-dir` (default `~/.local/share/contactor/tiles`, or `CONTACTOR_TILES_DIR`) is where `GET /tiles/{name}.pmtiles` reads archives. Nothing in that directory is committed.
* `contactor tiles fetch --bbox W,S,E,N [--maxzoom 14] [--source URL]` runs the `pmtiles` CLI against a Protomaps daily build. Only the bbox is sent. If `pmtiles` is not installed the command prints install instructions and does not guess a car position. MapLibre, PMTiles, Protomaps styles, glyphs and sprites are served from `dashboard/vendor/` (on disk, not inside the binary). With no archive, the lab map still draws a local grid, the car, tracks and charge pins.

## Endpoints

| Path | What |
|---|---|
| `GET /api/snapshot` | one JSON document, validates against `schema.json` (top-level `$ref #/$defs/snapshot`) |
| `GET /api/stream` | Server-Sent Events. Query: `interval` seconds (default 2 replay / 5 live, min 0.05), `max` events then `bye` (0 = unlimited), `snapshot_every` seconds (default 60) |
| `GET /api/schema` | the JSON Schema (draft 2020-12 subset; closed objects, explicit nulls) |
| `GET /api/health` | `{ok, mode, privacy, api_version, engine}` |
| `GET /api/critical-segments` | critical windows from the live SQLite file (empty `segments` in replay). Query: `from`, `to` (unix seconds), `decel` (m/s^2, default -3.5), `friction_j`, `current_a`, `sag_v`. Shape: `#/$defs/critical_segments`. No VIN and no absolute GPS. |
| `GET /api/drives` | recorded drives and charge sessions, newest first. Drives carry distance, duration, energy, Wh/km, speed, regen versus friction, aero/grade/HVAC losses, a comparison with the other drives, and hard-brake events (`kind` = `drive`). Charge sessions are their own entries (`kind` = `charge`) with start and end, AC/DC, charger type, peak and time-weighted average kW, kWh added, start and end SoC, duration and rated range added. Replay mode serves the synthetic fixture. No VIN, no place names, no latitude or longitude. |
| `GET /api/drives/{id}` | one drive plus replay samples (`t_s`, `v_dash_ms`, `p_wheel_w`, relative `x_m`/`y_m`, heading, steering, brake, regen, blinkers, `interpolated`). Samples filled between raw points are `interpolated: true`. Optional `signals` carry only fields that were actually recorded (SoC, pedal, temperatures, GpsHeading) plus a weather headwind marked `inferred` when the drive has one. The first and last 500 m are removed and the kept track is rebased to the origin. A drive shorter than 1 km returns stats and an empty `samples` array. `ends_stripped` is true. `{id}` may be the stored id or the date alias `d-<unix>` / `c-<unix>` (no vehicle key in the alias). |
| `GET /api/car` | live car for the lab home. `phase`, `headline` (ASLEEP/PARKED/DRIVING/CHARGING), `gear`, `soc_pct`, `range_km`, inside/outside temperature, `charging` or null, and `location` `{lat, lon, as_of_ts, stale_sec, label}` or null. `provenance` names telemetry, derived, synthetic or omitted per field. Replay mode returns the synthetic fixture car, labelled `demo data, speed-rescaled`. With `--privacy`, `location` is null and the body contains no coordinates. Shape: `#/$defs/car`. |
| `GET /api/charges` | charge sessions, newest first, built with `engine/src/charge.rs` (same edges and energy as the snapshot). Each session has start/end, charger kind, SoC, `energy_added_kwh` + `energy_source`, peak and average kW, derived duration, curve `samples`, and `location` or null. Shape: `#/$defs/charges`. |
| `GET /api/charges/{id}` | one session. `{id}` is the stored id or `c-<started unix>`. |
| `GET /api/timeline?days=N` | park, drive and charge episodes merged, newest first. `days` is 1 to 120 (default 14). Shape: `#/$defs/timeline`. |
| `GET /api/drives/{id}/track` | absolute `lat`/`lon` for the drive after the first and last 500 m are removed. With `--privacy` the route is 404 `{"error":"location_omitted","reason":"privacy"}` and the body has no coordinates. Shape: `#/$defs/drive_track`. |
| `GET /api/tiles` | names of `*.pmtiles` files in the tiles directory. No coordinates. |
| `GET /tiles/{name}.pmtiles` | the archive itself, with `Range` (`206`, `Content-Range`, `Accept-Ranges`). |
| `GET /` | Tesla Lab home (chapters, map, charge detail). Drives stay at `/drives`. |
| `GET /morning-brief-prototype.html` | the card prototype (pick "Live" to load `/api/snapshot`) |

### SSE events (`id:` = 1..n, `retry:` = interval)

`hello` {api_version, mode, privacy, server_ts, retry_ms, sections} -> `snapshot` (full document) -> `car` (same body as `GET /api/car`) -> `live` {cursor_ts, live} every tick, with another `car` event -> `gate_sample` (one gate decision as it is replayed/observed; same shape as `gate_samples.samples[]`) -> `transition` {ts, action, from_state_id, to_state_id, invariants_held, note} -> `heartbeat` {ts, seq} -> `bye` {reason: max_events|server_shutdown, ts}. Every payload has a `sse_*` def in `schema.json`.
Replay streams a looping 24 h day (150 s of car time per tick); live streams the newest SQLite rows since the server started, so it only sees what the engine has already written.

## Snapshot sections

* `source` mode (live|replay), engine, privacy, synthetic, vehicle {vin, home...}, per-section `provenance` (what is measured vs derived vs replayed).
* `live` the statechart cursor: `phase` (Asleep|Waking|Parked|Driving|Charging) x `link` -> one of the **9 states** s0..s8 of `TeslaMetagraph.tla`; `episode` (None|Park|ParkCharge|Trip), `invariants[7]` (TypeOK, ValidOpenEpisodes, EpisodeMatchesPhase, NoStaleContactorVoltage, EpisodeContextValid, ContactorMatchesPhase, NoDeadlock; status hold|violated|unknown, with who evaluated it), `voltage_band` {band, latest_v, live_floor_v **200**, hv_floor_v **330**, bms_state, hv_layer_ok}, `staleness_sec`, `outbox_depth`, `outbox_dead_letters`, `synced_fields_count`, `configured_fields_count`, `hvac_power` as the enum Off|On|Precondition|OverheatProtect, soc, range, temps, `last_transition`.
* `statechart` 9 states + 15 arrows (actions CarWakes, LinkComes, LinkDrops, ContactorsClose, CarFallsAsleep, ChargingStarts, ChargingEnds, DriverStartsDriving, DriverParks) and the TLC badge (157 states, 0 violations, 3/3 mutants caught).
* `morning_brief` the zero-wake card: `state_now`; `soak_funnel` with **exactly 8 buckets** (clean, open_bus, trip, charging, heater, latched_preconditioning, defrost, energy_rose), drain Wh/h vs 30-night baseline and a kWh attribution; `yesterday_trips[]` vs route/temperature baseline (verdict incl. thin_baseline / no_baseline - never a fake comparison); `anomalies_24h.chips[]`; `share_card` (1080x1350, alt text, privacy block, headline tiles).
* `timeline_24h` ribbon: state intervals (+ coverage %) and transitions.
* `gate_samples` exact counts per reason + capped samples (all open-bus/ramping voltage rejects always kept, other rejects newest 300, accepts evenly thinned to ~120 but the first closed frame after each wake is pinned). Reasons: open_contactor_bus, ramping_bus, heater_on, hvac_active, defrost_on, brake_applied, sentry_on, not_steady_state, charge_frame_while_not_parked, resend_duplicate, stale_frame. Gates: G-BUS, G-BUS-HV, G-SOAK, G-CURVE, G-AERO, G-EPISODE, G-RESEND, G-FRESH.
* `physics_trips` per trip: Wh/km waterfall (rolling, aero split still-air / density / headwind, hvac+pack heat, grade+kinetic, drivetrain+regen loss, residual), P/v vs v^2 points and the CdA/Crr fit (also the heater-included fit and its Crr bias %), track, series; plus `repeat_cells` (1 km cells, rush vs off-peak) and `winter_stack`. `PackCurrent` sign is flagged `negative_discharge_verified` (negative = discharge). Every live trip carries `energy_source`, `energy_canonical`, `energy_counters_kwh` and `energy_counter_divergence` (non-null when counters differ by more than 25 %); `energy_used_kwh` is always the BMS EnergyRemaining delta when present; HVAC watts are estimates.
* `charge_sessions` sessions with per-sample `preheat`/`gate_accepted`. `avg_kw_raw` is the time-weighted average and includes battery-heater samples. `avg_kw_clean` is the time-weighted average with those heater samples left out, and it is labeled as such. `energy_added_kwh` is the session counter from its plug-in reset (baseline 0) through the last reading, plus power integrated after that reading; `energy_source` is `reported` or `calculated`. `fast_charger_type` comes from `FastChargerType`. Session bounds follow `DetailedChargeState` (Starting/Charging or charging power above 0 opens; Stopped/Complete/Disconnected/NoPower, or leaving Park, closes). `lfp_calibration` is days since 100 %.
* `lfp_health` brick spread (Dec 12 baseline 2 mV, gated), cold-pack regen bands, pack resistance bands, nominal full-pack kWh.
* `metagraph` nodes/edges for the episode graph (Vehicle, Firmware, Location, WeatherObs, BatterySnapshot, ParkSession, Trip, ChargeSession). `label_map_note` documents brief-name -> Neo4j label (FirmwareVersion, Place, WeatherObservation).

## Name mapping (brief vs real code)

SQLite `samples(name, num, txt, resend, recv_ts)` is exposed as `signal, value_num, value_text, resend`. Live mode **derives** the metagraph from SQLite; it never queries Neo4j, so `BatterySnapshot` nodes are absent in live mode (replay has 7).

## Privacy (`--privacy`)

VIN masked (`XP7*********0001`), every coordinate shifted rigidly 1-2 km (random per start) and rounded to 2 dp, home label replaced, route_line redacted, coordinate-derived node ids re-derived, destination names kept coarse. **This is fuzzing, not anonymisation**: distances, timings, temperatures and route shape remain. `verify.py` greps every served byte (snapshot + SSE, replay and live) for the VIN and exact home.

## Caveats

* `replay-fixture.json` is synthetic (physics-consistent cold-climate winter day, fake VIN) except two measured Dec 12 values: the 60.46 V -> 359.59 V wake and the 2 mV brick spread.
* Live mode was tested only against a simulated DB built from `store.rs` SCHEMA_SQL, never against the real file on the Mac mini.
* Cold-regen bands in live mode fill only where `ModuleTempMin/Max` exist; the soak funnel baseline needs several nights of history (`thin_baseline` otherwise).
* TLC invariant `NoDeadlock` is static (from the model check), the other six are evaluated live.
