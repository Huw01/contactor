# Aero, pitot-tube physics and cold-climate winter range: query catalog

Insights team 2/4. Nothing here wakes the car, calls the Fleet API, or touches the data host. Run the queries on the machine that owns the data.
Claim labels: **measured** (read from code or ran it), **inferred** (follows from measured), **guess** (prior to be fitted).

| file | what |
|---|---|
| `queries.sql` | 42 SQLite statements: params, a build step, 2 diagnostics (Q0a, Q0b), 11 result queries (Q3a-c, Q4a-b, Q5a-b, Q6a-b, Q7a-b). Read-only, TEMP tables only. |
| `verify.py` | Simulates a car with known CdA/Crr and checks the queries get it back. Schema path is resolved from the script. |

Run SQL: `sqlite3 -readonly /path/to/raw_telemetry.db < queries.sql` (needs SQLite >= 3.38 with math functions; preflight `SELECT cos(0), json_extract('{}','$.a');`).
Tune a guess: `UPDATE temp.qp SET v=... WHERE k='mass_kg';` then re-run from "1. BUILD". Every parameter has a note and a label in `temp.qp`.

## Schema grounding (measured)

SQLite (`engine/src/store.rs`): `samples(vin,ts,name,num,txt,lat,lon,resend,recv_ts)`, `weather_cache(obs_id,body)`. Units: VehicleSpeed **mph**, Odometer **miles**, Gear text `ShiftStateD`.
The SQLite trip windows come from Gear (the engine keeps no Trip table): a trip runs from the first non-P gear after P to the next P, and N counts as inside the trip. `contactor serve` rebuilds the same windows for the dashboard.

## TLC gates (what every physics row must satisfy)

**AeroGate** (queries.sql, per 10 s tick): Trip window AND gear in {D,N} AND closed bus (`PackVoltage >= closed_min_v`, 330 V for these fits; live ingest uses 200 V) AND speed >= 15 km/h (this pack's city floor) AND heading fresh (sampled after the last Creep/Stopped sample and after trip start, so a latched `GpsHeading` never counts) AND Open-Meteo obs of this UTC hour and this 0.1 degree cell (the exact `weather_cache` key the engine writes). **KinImuReady**: a `GradeEstimatePercent` frame newer than the trip start. Neutral coast adds: `gear=N` on the tick and both neighbours, `|V*I| <= coast_p_max`, decel in (0, 0.8] m/s2. `Gear::parse` accepts Neutral and the episode machine does not open or close on it.
A single trip-level `avg_headwind_kmh` is never subtracted or fitted anywhere (mutant `aero-stale-wx`, depth 12). Wind is rebuilt per tick from `weather_cache` + `GpsHeading` instead.

## Catalog

| id | question and hidden insight | min data | status | TLC predicate enforced |
|---|---|---|---|---|
| Q0a (SQL) | Which gate starves the data? Funnel from raw ticks to AeroGate. Run first. | 1 trip | Ready Today | all gates, as counters |
| Q0b (SQL) | Is the extract's PackCurrent sign the engine sign? Integrated V*I over EnergyRemaining drop per trip (ratio near -1 means negative discharge, `cur_sign=-1`). | 1 trip >= 10 km | Ready Today | closed bus |
| **Q3a/b/c** (SQL) | Speed-band drag knee: Wh/km split into wind effect, density effect, still-air aero, grade, inertia and the non-aero rest, per temperature x City/Highway; then Wh/km vs v_air^2 bins and a two-segment OLS with implied CdA. Heater-on ticks are excluded. Q3c says 'insufficient clean data' below 10 clean ticks, and 'weak' when the speed range is too narrow. HVAC watts are estimates. | >= 5 min at >= 80 km/h with fresh weather, heater off | Ready Today | AeroGate AND gear=D AND KinImuReady AND power known AND quasi-steady AND heater off |
| **Q4a/b** (SQL) | Cabin preheat ROI: plugged vs unplugged vs none, short (<8 km) vs long (>=25 km), per outside-temp band, net of the preheat battery cost. Q4b gives the saving in Wh/km. | ~3 trips per cell | Ready Today. This query reads `PreconditioningEnabled`. The example config also requests `HvacPower` (30 s); this query does not read it. | thermal preheat regime: parked, bus closed, hvac proxy on; unplugged cost from EnergyRemaining, plugged cost is grid energy |
| **Q5a/b** (SQL) | Steady 60 s cruise windows with a per-window CdA, then a joint (CdA, Crr) 2x2 least squares per temperature band. Fewer than 6 clean windows is 'insufficient clean data' (not an ungated fit). HVAC watts are estimates. | ~10 clean windows, 3+ speeds | Ready Today. The example config sets `PackCurrent` `minimum_delta` to 1 A. `verify.py` still emits a 5 A quantum. | AeroGate AND gear=D AND KinImuReady AND v>=30 AND dry AND gust<=30 AND steady AND |grade|<=1 AND heater off |
| **Q6a/b** (SQL) | Neutral coast-down runs, per-run CdA and pooled (CdA, Crr). The cleanest aero test the car allows. | 3+ coasts from >= 80 km/h, N gear in samples | Ready Today if the car shows `ShiftStateN`. `PedalPosition` is in the example config. [Needs Schema/Field Addition: BrakePedalPos]. This query still uses absolute V*I and deceleration. | AeroGate AND gear=N (tick and neighbours) AND KinImuReady AND low V*I AND natural decel |
| **Q7a/b** (SQL) | Does the car's own `RollingResistanceCoefficient` move with temperature or wet roads? Band table and a Crr-per-degC slope. | ~10 frames over >= 10 degC | Ready Today. The example config requests `TpmsPressureFl` / `Fr` / `Rl` / `Rr`. This query does not read them. | weather uses the same hour+cell key; no motion gate (car's own value) |

## Verified (measured, this box, 2026-12-17)

- **42/42 SQLite statements ran with 0 errors** on four temp DBs built from the `SCHEMA_SQL` in `store.rs`: empty, clean physics, winter+mutants, preheat. A read-only open (`mode=ro`) also ran all 42 and left the file hash unchanged.
- Forward-simulated car (true CdA 0.58, Crr 0.0095 plus winter drift, eta 0.9, latched heading at trip start, hourly weather cache keys built in this script). `verify.py` emits `VehicleSpeed` at the template's 2 mph quantum, `PackCurrent` at a 5 A quantum, and `GpsHeading` at 5 degrees. The example config is 1 A and 2 degrees for those last two. PackCurrent uses the engine sign (negative while discharging). All 18 checks passed on that coarser car: Q5b CdA recovered to 0.57 / 0.596 / 0.574 in the three clean bands; Q5a median per-window CdA 0.589; Q6a coast CdA 0.587-0.588; Q6b pooled 0.56; Q3c Highway 0.511 (low, Crr and aux confound); Q0b ratio near -1; Q7b Crr slope -3.6e-5 per degC vs true -5e-5; moving ticks on the latched 30 degree heading, open-bus ticks, creep ticks and R/P gears never reach `gate_aero`; Q0a funnel drops the stale-weather mutant trip.
- These numbers prove the SQL does the physics it claims on the synthetic car in `verify.py`.

## Top hidden insights these queries reveal

1. **Winter heater watts masquerade as rolling resistance when the heater state is missing.** Q3/Q5/Q6 now drop ticks where `HvacPower` is not Off-equivalent (`Off`, `HvacPowerStateOff`, empty, unknown) or `BatteryHeaterOn` is 1, carrying the last sample forward. A band with too few clean ticks is `insufficient clean data` and is not fit. `p_aux_w` on the remaining rows is 350 W, the dashboard base aux (`BASE_AUX_W`). HVAC On / Precondition / pack-heater watts (1.8 / 3.5 / 2.5 kW) are estimates and are not subtracted. If `HvacPower` was never sampled, NULL stays in the fit: the synthetic -12 degC day (2000 W aux, no enum) still inflates Crr. Do not read a winter Crr from a band whose `reliability` is not `ok`.
2. **Weather normalization splits the winter Wh/km gap cleanly (measured on synthetic, real values pending).** On the simulated -12 degC headwind trip vs 18 degC calm trip at the same speeds, 62 Wh/km raw gap = 41 Wh/km air (density + wind, removed by Q3a) + 21 Wh/km that is really heater and tyres. Q3a reports that second number as `wh_km_normalized`: the true winter penalty you could act on (preheat while plugged, tyre pressure).
3. **What still limits AeroGate (measured in code).** (a) A tick joins weather only when `weather_cache` has its UTC hour and its 0.1 degree cell (`OBS-<lat>_<lon>-<hour>`). The engine fetches that key on the episode's first fix, then every 30 min or 10 km (`TRIP_WX_EVERY_S`, `TRIP_WX_EVERY_KM`), and retries a failed fetch after 300 s (`WX_RETRY_S`). A cell is about 8-11 km wide, so the 10 km rule covers a cell change. Offline mode writes no row. (b) `GpsHeading` `minimum_delta` in the example config is 2 degrees. `g_hdg` still rejects a heading older than the trip start or the last creep sample, and older than `hdg_max_age_s` (900 s). A straight road that never moves 2 degrees keeps the latched value. (c) `PackCurrent` `minimum_delta` in the example config is 1 A, about 0.37 kW at 370 V. `verify.py` still emits 5 A (about 1.9 kW at 370 V) and a 5 degree heading. Q0a counts the gate drops before you trust a fit.

Also: Q4b shows the preheat ROI shape as built into the simulator (plugged preheat saves 9-45 Wh/km, unplugged loses 17-178 Wh/km, worst on short trips); on the real car this is a measurement, not a prediction (guess until you have ~3 trips per cell).

## Needs list (nothing is added or changed by this folder)

| tag | why | note |
|---|---|---|
| HvacPower (configured, 30 s) | Q3/Q5/Q6 exclude non-Off samples when the field is present. A missing sample is treated as off, so a winter band with no HvacPower rows stays biased. Q4 does not read it. | `config/vehicle-fields.example.json` |
| PedalPosition (configured, `minimum_delta` 5) | Q6 still uses absolute V*I and deceleration. [Needs Schema/Field Addition: BrakePedalPos] | PedalPosition is in the example config |
| TpmsPressureFl / Fr / Rl / Rr (configured, 300 s) | Q7 does not read them. Tyre pressure is still a hidden driver of the Crr slope. | example config |
| BMSState (configured, field 160, 5 s) | The CdA fit still uses a 330 V closed-bus floor. Live ingest uses 200 V. | example config |
| GpsHeading `minimum_delta` 2 | A straight road holds the last heading until it moves 2 degrees. `g_hdg` also requires a sample newer than the trip start and the last creep. | example config. `verify.py` emits 5 degrees |
| PackCurrent `minimum_delta` 1 A, `interval_seconds` 5 | About 0.37 kW at 370 V. | example config. `verify.py` emits 5 A |

This folder does not change `config/vehicle-fields.example.json`.
