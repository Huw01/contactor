# Driving behaviour, FSD, routes, commute and regen (insights team 3/4)

Grounded on SQLite `samples` from `engine/src/store.rs`. `contactor serve` rebuilds trips from Gear and the other signals in that table.
Labels: **measured** = read from code or run here, **inferred** = follows from measured, **guess** = threshold/prior to tune.
No real drive data exists yet: SQL ran on a temp DB with seeded synthetic trips.

| file | what |
|---|---|
| queries.sql | 13 SQLite SELECTs + 18 TEMP setup statements (views `v_trip_windows`, `v_step`, `v_fsd_seg`), by the prior worker |
| verify.py | builds the temp DB from `store.rs` SCHEMA_SQL, seeds trips, runs read-only, checks behaviour |

## Counts (measured)
- SQLite: **13 SELECT queries** (C0a, C0b, I1c, I3a, I3b, I3c, I4a, I5a, I5b, I6a, I6b, I7a, I7b) + 18 setup statements.
- Ready Today: 12 SQL. `[Needs Field Addition]`: SQL I5b (`LifetimeEnergyGainedRegen`).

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

**Trip windows** come from Gear in `samples`, the same way `contactor serve` rebuilds them. A closed trip is the span from the first non-P gear after P until the next P.

- **Neutral:** `Gear::parse` maps `"N"` to Neutral, and Neutral is not an episode edge, so a coast after D/R stays inside the open trip. SQL `v_step` still excludes steps held in N, and a trip that starts in N is not opened until D/R. TLC `KinGate` allows `gear in {"D","N"}`, so the SQL gate is stricter there.
- **Closed bus:** live code uses `MIN_PACK_VOLTAGE_V = 200`. The example config requests `BMSState` (field 160). This pack still uses 200 V. The TLC HV layer treats 200-330 V as ramping and wants `>= 330 V` plus `BMSState` Support/Active.

## Catalog
| Insight | IDs | Hidden pattern | Min data | Status | Gate |
|---|---|---|---|---|---|
| PackCurrent sign + energy calibration | C0a, C0b | Confirms current sign and that V·I integral matches the car's EnergyRemaining drop (seeded: ratio 0.999-1.002) | 1 drive | Ready Today | v_step; C0a speed >= 60 km/h |
| FSD vs human efficiency | I1c | FSD-dominant vs human Wh/km at the same speed band | 1 trip per class, ~20 for an answer | Ready Today | v_step, >= 80 % coverage |
| FSD share heatmap and trend | I3a | Where/when FSD drives (band x time of day) | a few miles of counters | Ready Today (whole-mile resolution) | v_fsd_seg |
| FSD -> manual handover | I3b | Where FSD hands back, band and per 100 FSD km (seeded: 1 highway handover) | several FSD miles | Ready Today (inferred, coarse) | v_fsd_seg |
| Brake takeover in FSD | I3c | Firm brake takeovers inside FSD segments | `BrakePedal` samples (the example config requests the field) | Ready Today. Returns 0 rows until those samples exist | v_fsd_seg |
| Regen capture per trip | I4a | Share of drive energy handed back, by trip and outside temp | 1 trip >= 1 km | Ready Today (HVAC/aux inflate drive_wh) | v_step |
| Cold-pack regen limit | I5a | Cold LFP accepts less regen; deficit vs your best bucket (seeded: 6.9 % capture at -15..-5 C vs ~21 % at -5..5 C) | decelerations on flat road in 2 temp bands | Ready Today (OutsideTemp proxy) | v_step + ke_wh < 0 + speed >= creep + abs(grade) <= 3 % |
| Regen ground truth | I5b | Car's own regen counter vs our integral | needs field | **[Needs Field Addition: LifetimeEnergyGainedRegen]** | v_step |
| Speed-band energy budget | I6a, I6b | Which slice of a trip eats the battery; personal Wh/km per band; Stopped-in-D idle drain | 1 trip | Ready Today | v_step |
| Smoothness / stop-start penalty | I7a, I7b | Stops per km, kinetic churn, and Wh/km cost per extra stop per km (seeded slope 6.02) | I7b: >= 5 trips | Ready Today | v_step (+ flat for churn) |

## Field gaps
`config/vehicle-fields.example.json` requests 58 fields, including `BrakePedal`, `PedalPosition`, `BMSState`, `ModuleTempMin`, `HvacPower`, and the arrival signals (`ExpectedEnergyPercentAtTripArrival`, `MilesToArrival`, `MinutesToArrival`, `DestinationName`, `RouteLine`). This pack does not read the arrival signals, `PedalPosition`, `BMSState`, `ModuleTempMin`, or `HvacPower`. Absent from that file: `BrakePedalPos`, `LateralAcceleration`, `LongitudinalAcceleration`, `SteeringAngle`, `AutopilotState`, `LifetimeEnergyGainedRegen`.
`PackCurrent` sign convention is measured: negative = discharge, positive = regen (first logged drive); the canonical trip energy counter is the BMS `EnergyRemaining` delta (see docs/ADR-0001-canonical-energy-counter.md).

## Verification (measured)
`python3 insights/driving-fsd/verify.py` builds a temp DB from `SCHEMA_SQL`, seeds synthetic trips, and checks calibration, cold-vs-warm regen, FSD/human classes, and the query plans. Local civil time uses `tz_offset_s` (seconds east of UTC, DST included). The default is 0.
