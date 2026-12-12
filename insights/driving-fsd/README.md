# Driving behaviour, FSD, routes, commute and regen (insights team 3/4)

Grounded on the real schema only: SQLite `samples` from `engine/src/store.rs`, and Neo4j nodes/relationships written by `engine/src/engine.rs` (`close_trip`, `close_park`, `snapshot`, `put_episode`, `place`) plus `ingest_snapshot.py`.
Labels: **measured** = read from code or run here, **inferred** = follows from measured, **guess** = threshold/prior to tune.
Nothing touched the Mac mini, live Neo4j, the car or any secret. No real drive data exists yet: SQL ran on a temp DB with seeded synthetic trips; Cypher was only schema-linted (no Neo4j on the box).

| file | what |
|---|---|
| queries.sql | 13 SQLite SELECTs + 18 TEMP setup statements (views `v_trip_windows`, `v_step`, `v_fsd_seg`), by the prior worker |
| verify_sqlite.py | builds the temp DB from `store.rs` SCHEMA_SQL, seeds trips, runs read-only, checks behaviour |
| queries.cypher | 11 Neo4j statements, trip level |
| verify/lint_cypher.py | static schema lint, per label / relationship / endpoint (`--mutate` injects a fake prop, label and rel and must FAIL) |

## Counts (measured)
- SQLite: **13 SELECT queries** (C0a, C0b, I1c, I3a, I3b, I3c, I4a, I5a, I5b, I6a, I6b, I7a, I7b) + 18 setup statements.
- Cypher: **11 statements** (D1a, D1b, D2a, D2b, D3a, D3b, D4a, D5a, D5b, D6a, D7a).
- Ready Today: 11 SQL + 9 Cypher. `[Needs Field Addition]`: SQL I3c, I5b; Cypher D3b, D7a.

## TLC validity gates
**Step level (SQL `v_step`)**, mirroring `MovementKinematics.tla` (`KinOnlyOnTrip`, `NoMotionOnOpenBus`, `KinNeverReverse`, `KinOnlyMoving`):
```
trip window   = Gear D/R from P ... next P, closed trips only        (TripIffDriveGear: (episode = "Trip") <=> gear in DriveGears)
closed bus    = held PackVoltage >= min_bus_v (200 V)                (NoMotionOnOpenBus: speed # "Stopped" => contactor = "Closed")
forward drive = held Gear = 'D'  (R and N never counted)            (KinNeverReverse: reverse |-> gear in {"P","R"})
speed known   = held VehicleSpeed IS NOT NULL
freshness     = PackVoltage / PackCurrent / VehicleSpeed looked up only inside [t0, tick]
```
`v_fsd_seg` adds: >= 80 % of each mile-counter segment passed `v_step`, and counter resets (`dsd < 0` or `dsd > dms * 1.05`) are dropped.

**Trip level (Cypher)**: `t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL AND coalesce(t.micro,false) = false AND coalesce(t.partial_start,false) = false AND coalesce(t.partial_end,false) = false`, plus `fsd_counter_reset_suspected = false` wherever `fsd_share` is used. The lint requires this gate on every Trip statement. Honest limit (measured): a Trip node carries no PackVoltage, so the closed-bus gate cannot be checked on the graph; D6a uses the `trip_end` BatterySnapshot as a proxy.

- **F1 (measured, domain.rs:281-297):** `Gear::parse` has no `Neutral` arm, so `"N"` returns `None` and `engine.rs:218` drops it as an episode event. A Neutral coast-down after D/R therefore stays inside the open trip, but SQL `v_step` excludes steps held in N, and a trip that *starts* in N is not opened until D/R. TLC `KinGate` allows `gear in {"D","N"}` (N = coast-down), so the SQL gate is stricter than TLC here, never looser.
- **F2 (measured, domain.rs `MIN_PACK_VOLTAGE_V = 200.0`):** live closed bus = PackVoltage >= **200 V**. The HV layer showed 200-330 V is the Ramping band and wants >= **330 V** + `BMSState` Support/Active (`HvPolicy::LegacyVoltageOnly { closed_min_v: 330.0 }` until field 160 streams). So 200 V can admit a ramping bus. `[Needs Field Addition: BMSState]`. D6a reports both bands.

## Catalog
| Insight | IDs | Hidden pattern | Min data | Status | Gate |
|---|---|---|---|---|---|
| PackCurrent sign + energy calibration | C0a, C0b | Confirms current sign and that V·I integral matches the car's EnergyRemaining drop (seeded: ratio 0.999-1.002) | 1 drive | Ready Today | v_step; C0a speed >= 60 km/h |
| FSD vs human efficiency | I1c, D1a | FSD-dominant vs human Wh/km at the same speed band (D1a also by temp) | 1 trip per class, ~20 for an answer | Ready Today | v_step, >= 80 % coverage; trip-level gate + no counter reset |
| FSD share heatmap and trend | I3a, D1b | Where/when FSD drives (band x time of day); long-run `cumulative_fsd_share` by day/firmware | a few miles of counters | Ready Today (whole-mile resolution) | v_fsd_seg; D1b fleet_telemetry snapshots only |
| FSD -> manual handover | I3b | Where FSD hands back, band and per 100 FSD km (seeded: 1 highway handover) | several FSD miles | Ready Today (inferred, coarse) | v_fsd_seg |
| Brake takeover in FSD | I3c | Firm brake takeovers inside FSD segments | needs BrakePedal | **[Needs Field Addition: BrakePedal]** | v_fsd_seg |
| Regen capture per trip | I4a | Share of drive energy handed back, by trip and outside temp | 1 trip >= 1 km | Ready Today (HVAC/aux inflate drive_wh) | v_step |
| Cold-pack regen limit | I5a | Cold LFP accepts less regen; deficit vs your best bucket (seeded: 6.9 % capture at -15..-5 C vs ~21 % at -5..5 C) | decelerations on flat road in 2 temp bands | Ready Today (OutsideTemp proxy) | v_step + ke_wh < 0 + speed >= creep + abs(grade) <= 3 % |
| Regen ground truth | I5b | Car's own regen counter vs our integral | needs field | **[Needs Field Addition: LifetimeEnergyGainedRegen]** | v_step |
| Speed-band energy budget | I6a, I6b | Which slice of a trip eats the battery; personal Wh/km per band; Stopped-in-D idle drain | 1 trip | Ready Today | v_step |
| Smoothness / stop-start penalty | I7a, I7b, D5a | Stops per km, kinetic churn, and Wh/km cost per extra stop per km (seeded slope 6.02); max/avg speed spread as proxy | I7b: >= 5 trips | Ready Today | v_step (+ flat for churn); trip-level gate |
| Commute fingerprint | D2a, D2b | Recurring OD pairs (~1 km Place cells), duration spread, rush vs off-peak penalty, FSD share per route | >= 2-3 trips per OD pair | Ready Today | trip-level gate |
| Route choice | D3a | Same OD pair split into distance clusters (+/- 5 %): different roads, time, energy | >= 4 trips per OD pair | Ready Today (coarse) | trip-level gate |
| Navigation plan vs reality | D3b | Planner arrival-energy optimism by temperature | needs Trip props | **[Needs Field Addition: Trip.planned props]** (signals streamed, not copied to Trip) | trip-level gate |
| Winter penalty on same route | D4a | Same route, extra Wh/km when cold (regen loss + heater + tyres + air) | 2 trips per OD in 2 temp bands | Ready Today (proxy) | trip-level gate |
| Pre-trip cold soak | D5b | Warm-up tax on short trips after long cold parks (via `PRECEDED_BY` ParkSession) | >= 5 trips | Ready Today | trip-level gate + preceding park closed |
| Trip-end bus canary | D6a | Trips whose end snapshot shows open/low bus, split 200 V vs 330 V bands | 1 trip_end snapshot | Ready Today | trip-level + snapshot closed-bus proxy |
| FSD engagement / overrides | D7a | Exact engagement and pedal/brake overrides | needs fields | **[Needs Field Addition: AutopilotState]**, **[Needs Field Addition: PedalPosition]**, **[Needs Field Addition: BrakePedalPos]** | trip-level gate |

## Field gaps
Not in the 47 configured fields (`config/vehicle-fields.example.json`): `BrakePedal`, `BrakePedalPos`, `PedalPosition`, `LateralAcceleration`, `LongitudinalAcceleration`, `SteeringAngle`, `AutopilotState`, `BMSState`, `LifetimeEnergyGainedRegen`, `ModuleTempMin`, `HvacPower`. Streamed but not on the Trip node: `ExpectedEnergyPercentAtTripArrival`, `MilesToArrival`, `MinutesToArrival`, `DestinationName`, `RouteLine`.
`PackCurrent` sign convention is measured: negative = discharge, positive = regen (first logged drive); the canonical trip energy counter is the BMS `EnergyRemaining` delta (see docs/ADR-0001-canonical-energy-counter.md).

## Verification (measured)
See `verify_sqlite.log` and `verify/lint_cypher.log`. Cypher is not executed anywhere.
