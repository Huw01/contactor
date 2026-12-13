# Aero, pitot-tube physics and cold-climate winter range: query catalog

Insights team 2/4. Nothing here wakes the car, calls the Fleet API, or touches the data host. Run the queries on the machine that owns the data.
Claim labels: **measured** (read from code or ran it), **inferred** (follows from measured), **guess** (prior to be fitted).

| file | what |
|---|---|
| `queries.cypher` | 4 read-only Neo4j statements (Q1a, Q1b, Q2a, Q2b). Trip-level only. |
| `queries.sql` | 42 SQLite statements: params, a build step, 2 diagnostics (Q0a, Q0b), 11 result queries (Q3a-c, Q4a-b, Q5a-b, Q6a-b, Q7a-b). Read-only, TEMP tables only. |
| `verify/` | `run_all.sh` re-runs everything below. `gen_and_run.py` simulates a Model Y with known CdA/Crr and checks the queries get it back. |

Run SQL: `sqlite3 -readonly /path/to/raw_telemetry.db < queries.sql` (needs SQLite >= 3.38 with math functions; preflight `SELECT cos(0), json_extract('{}','$.a');`).
Run Cypher: one statement at a time in the Neo4j browser on the data host, or `cypher-shell -f queries.cypher`.
Tune a guess: `UPDATE temp.qp SET v=... WHERE k='mass_kg';` then re-run from "1. BUILD". Every parameter has a note and a label in `temp.qp`.

## Schema grounding (measured)

SQLite (`engine/src/store.rs`): `samples(vin,ts,name,num,txt,lat,lon,resend)`, `weather_cache(obs_id,body)`. Units: VehicleSpeed **mph**, Odometer **miles**, Gear text `ShiftStateD`.
Neo4j (`engine.rs`, `weather.rs`): `Vehicle -TOOK_TRIP-> Trip -STARTED_AT/ENDED_AT-> Place`, `Trip -EXPERIENCED_WEATHER-> WeatherObservation`, `Trip -PRECEDED_BY-> ParkSession`. Trip props used: `wh_per_km, distance_km, avg_speed_kmh, avg_temp_c, avg_air_density_kg_m3, precipitation_mm, snowfall_cm, avg_headwind_kmh, avg_crosswind_kmh, micro, partial_start, status, synthetic`. `TelemetryPoint` appears in `schema.cypher` but the Rust engine never writes it, so nothing here uses it.
The SQLite trip windows come from Gear (the engine keeps no Trip table in SQLite): a trip runs from the first non-P gear after P to the next P, and N counts as inside the trip.

## TLC gates (what every physics row must satisfy)

**AeroGate** (queries.sql, per 10 s tick): Trip window AND gear in {D,N} AND closed bus (`PackVoltage >= closed_min_v`, 330 V per ARCHITECTURE F2, not 200 V) AND speed >= 15 km/h (City/Highway) AND heading fresh (sampled after the last Creep/Stopped sample and after trip start, so a latched `GpsHeading` never counts) AND Open-Meteo obs of this UTC hour and this 0.1 degree cell (the exact `weather_cache` key the engine writes). **KinImuReady**: a `GradeEstimatePercent` frame newer than the trip start. Neutral coast adds: `gear=N` on the tick and both neighbours (F1), `|V*I| <= coast_p_max`, decel in (0, 0.8] m/s2.
Trip-level `avg_headwind_kmh` is never subtracted or fitted anywhere (mutant `aero-stale-wx`, depth 12). In `queries.cypher` it is only printed, tagged `DESCRIPTIVE`. Wind is rebuilt per tick from `weather_cache` + `GpsHeading` instead.

## Catalog

| id | question and hidden insight | min data | status | TLC predicate enforced |
|---|---|---|---|---|
| Q0a (SQL) | Which gate starves the data? Funnel from raw ticks to AeroGate. Run first. | 1 trip | Ready Today | all gates, as counters |
| Q0b (SQL) | Is `PackCurrent > 0` discharge? Integrated V*I over EnergyRemaining drop per trip (ratio near +1 or -1). | 1 trip >= 10 km | Ready Today | closed bus |
| **Q1a/b** (Cypher) | Wh/km with the air-density term removed, per trip and by month x temperature band. Shows how much of winter is just denser air. | 1+ closed highway trip >= 10 km | Ready Today | closed, non-micro, non-partial Trip; weather bound; avg speed >= 70; headwind NOT used |
| **Q2a/b** (Cypher) | Same route, 1 km origin/destination cells: Wh/km per degC below 15 (within-OD OLS), plus extra for cold soak, rain/snow, wind (wind descriptive). Q2b pools it, dry vs wet. | >= 4 trips per OD, >= 8 degC spread | Ready Today | closed Trip with both Place edges and weather; ParkSession soak >= 180 min; headwind DESCRIPTIVE only |
| **Q3a/b/c** (SQL) | Speed-band drag knee: Wh/km split into wind effect, density effect, still-air aero, grade, inertia and the non-aero rest, per temperature x City/Highway; then Wh/km vs v_air^2 bins and a two-segment OLS with implied CdA. Heater-on ticks are excluded. Q3c says 'insufficient clean data' below 10 clean ticks, and 'weak' when the speed range is too narrow. HVAC watts are estimates. | >= 5 min at >= 80 km/h with fresh weather, heater off | Ready Today | AeroGate AND gear=D AND KinImuReady AND power known AND quasi-steady AND heater off |
| **Q4a/b** (SQL) | Cabin preheat ROI: plugged vs unplugged vs none, short (<8 km) vs long (>=25 km), per outside-temp band, net of the preheat battery cost. Q4b gives the saving in Wh/km. | ~3 trips per cell | Ready Today (`PreconditioningEnabled` is a proxy for HVAC on, inferred). Precise: [Needs Schema/Field Addition: HvacPower] | thermal preheat regime: parked, bus closed, hvac proxy on; unplugged cost from EnergyRemaining, plugged cost is grid energy |
| **Q5a/b** (SQL) | Steady 60 s cruise windows with a per-window CdA, then a joint (CdA, Crr) 2x2 least squares per temperature band. Fewer than 6 clean windows is 'insufficient clean data' (not an ungated fit). HVAC watts are estimates. | ~10 clean windows, 3+ speeds | Ready Today. Tight: PackCurrent minimum_delta | AeroGate AND gear=D AND KinImuReady AND v>=30 AND dry AND gust<=30 AND steady AND |grade|<=1 AND heater off |
| **Q6a/b** (SQL) | Neutral coast-down runs, per-run CdA and pooled (CdA, Crr). The cleanest aero test the car allows. | 3+ coasts from >= 80 km/h, N gear in samples | Ready Today if the car shows `ShiftStateN`. Tight: [Needs Schema/Field Addition: PedalPosition], [Needs Schema/Field Addition: BrakePedalPos] | AeroGate AND gear=N (tick and neighbours, F1) AND KinImuReady AND low V*I AND natural decel |
| **Q7a/b** (SQL) | Does the car's own `RollingResistanceCoefficient` move with temperature or wet roads? Band table and a Crr-per-degC slope. | ~10 frames over >= 10 degC | Ready Today. Tyre pressure driver: [Needs Schema/Field Addition: TpmsPressureFl], [Needs Schema/Field Addition: TpmsPressureFr], [Needs Schema/Field Addition: TpmsPressureRl], [Needs Schema/Field Addition: TpmsPressureRr] | weather uses the same hour+cell key; no motion gate (car's own value) |

## Verified (measured, this box, 2026-12-12)

- **42/42 SQLite statements ran with 0 errors** on four temp DBs built from the `SCHEMA_SQL` in `store.rs`: empty, clean physics, winter+mutants, preheat. A read-only open (`mode=ro`) also ran all 42 and left the file hash unchanged. `queries.cypher`: 4 statements passed a static check (every label, relationship and property exists in what the Rust engine writes, balanced, read-only, no TelemetryPoint); **Cypher was not executed** because there is no Neo4j on the box.
- Forward-simulated Model Y (true CdA 0.58, Crr 0.0095 plus winter drift, eta 0.9, Fleet Telemetry `minimum_delta` emission rules, latched heading at trip start, hourly weather cache keys built independently in Python). All 18 checks passed: Q5b CdA recovered to 0.577 / 0.604 / 0.582 in three bands; Q5a median per-window CdA 0.580; Q6a coast CdA 0.587-0.588; Q6b pooled 0.560; Q3c Highway 0.514 (low, Crr and aux confound); Q0b ratio 0.92-1.00; Q7b Crr slope -3.6e-5 per degC vs true -5e-5; moving ticks on the latched 30 degree heading, open-bus ticks, creep ticks and R/P gears never reach `gate_aero`; Q0a funnel drops the stale-weather mutant trip.
- These numbers prove the SQL does the physics it claims. They say nothing about the real car yet: the real DB has about 131 samples and no drives (inferred from the Contactor notes).

## Top hidden insights these queries reveal

1. **Winter heater watts masquerade as rolling resistance when the heater state is missing.** Q3/Q5/Q6 now drop ticks where `HvacPower` is not Off-equivalent (`Off`, `HvacPowerStateOff`, empty, unknown) or `BatteryHeaterOn` is 1, carrying the last sample forward. A band with too few clean ticks is `insufficient clean data` and is not fit. `p_aux_w` on the remaining rows is 350 W, the dashboard base aux (`BASE_AUX_W`). HVAC On / Precondition / pack-heater watts (1.8 / 3.5 / 2.5 kW) are estimates and are not subtracted. If `HvacPower` was never sampled, NULL stays in the fit: the synthetic -12 degC day (2000 W aux, no enum) still inflates Crr. Do not read a winter Crr from a band whose `reliability` is not `ok`.
2. **Weather normalization splits the winter Wh/km gap cleanly (measured on synthetic, real values pending).** On the simulated -12 degC headwind trip vs 18 degC calm trip at the same speeds, 62 Wh/km raw gap = 41 Wh/km air (density + wind, removed by Q3a) + 21 Wh/km that is really heater and tyres. Q3a/Q1b report that second number as `wh_km_normalized`: the true winter penalty you could act on (preheat while plugged, tyre pressure).
3. **The data pipeline itself starves the aero gate (measured in code).** (a) `engine.rs` fetches Open-Meteo only for the trip start hour and 0.1 degree cell (plus the end if > 20 km), so `g_wx` admits only ticks in that start cell and hour (inferred: roughly the first 5-7 minutes of a highway trip, a cell is about 8-11 km wide). (b) `GpsHeading` has `minimum_delta 5`, so a long straight start after a latched value never refreshes and `g_hdg` rejects the whole trip. (c) `PackCurrent` has `minimum_delta 5` A: a 5 A step at about 370 V is about 1.9 kW of power noise, about 14% of a 100 km/h cruise (about 13 kW). Q0a counts all three before you trust a fit.

Also: Q4b shows the preheat ROI shape as built into the simulator (plugged preheat saves 9-45 Wh/km, unplugged loses 17-178 Wh/km, worst on short trips); on the real car this is a measurement, not a prediction (guess until you have ~3 trips per cell).

## Needs list (nothing is added or changed by this folder)

| tag | why | rough cost (guess, Tesla pricing not re-checked) |
|---|---|---|
| HvacPower (configured, 30 s) | Q3/Q5/Q6 already exclude non-Off samples when the field is present. A missing sample is treated as off, so a winter band with no HvacPower rows stays biased | already in `config/vehicle-fields.example.json` |
| [Needs Schema/Field Addition: PedalPosition], [Needs Schema/Field Addition: BrakePedalPos] | proves a coast has no friction brake | same |
| [Needs Schema/Field Addition: TpmsPressureFl], [Needs Schema/Field Addition: TpmsPressureFr], [Needs Schema/Field Addition: TpmsPressureRl], [Needs Schema/Field Addition: TpmsPressureRr] | Crr depends on tyre pressure in winter | same |
| [Needs Schema/Field Addition: BMSState] | ARCHITECTURE F2: replaces the 330 V closed-bus rule | about $0.07/mo (ARCHITECTURE) |
| [Needs Schema/Field Addition: GpsHeading minimum_delta 0], [Needs Schema/Field Addition: PackCurrent minimum_delta 1] | heading refresh and power resolution while moving | about 16k extra signals/month each at 10 s while driving 1.5 h/day, so ~$0.1-0.3/mo total |
| [Needs Schema/Field Addition: mid-trip hourly WeatherObservation refresh per 0.1 degree cell] | an engine change, not a Fleet field: lets AeroGate cover a whole trip | free (Open-Meteo), zero car wakes |

Config changes in `vehicle-fields.json` need the owner's go-ahead and a `push_config.py` run; this team changed nothing.
