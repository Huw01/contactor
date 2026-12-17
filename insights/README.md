# Contactor Live-State Insights Catalog

Four specialist query packs built against the live Contactor SQLite schema (`engine/src/store.rs`), gated by the TLC statechart invariants.

## Verification Status (`measured`)
| Team | Folder | SQLite Queries | SQLite Verification |
|---|---|---:|---|
| 1. Battery & LFP | `battery-lfp/` | 11 | PASS (empty + 8-bucket seeded soak funnel) |
| 2. Aero & Winter | `aero-winter/` | 13 result sets (42 stmts) | PASS (read-only + 18/18 simulated CdA=0.58 physics checks) |
| 3. Driving & FSD | `driving-fsd/` | 13 SELECTs | PASS (read-only + seeded trips/regen/handover checks) |
| 4. Ops & Anomalies | `ops-anomalies/` | 21 | PASS (59/59 seeded checks incl. day-one 60.46→359.59 V ramp + morning brief) |
| **Total** | | **58 query sets** | **All SQLite verified against live `SCHEMA_SQL`** |

## Shared rules
- All 4 packs use the exact live `SCHEMA_SQL` tables and columns. A `[Needs Field Addition: X]` tag means `X` is absent from `config/vehicle-fields.example.json` (58 fields). A query that ignores a field that file already requests says so in prose and does not use that tag.
- All 4 packs distinguish the live engine's `PackVoltage >= 200 V` closed-bus rule from the stricter TLC HV-layer `>= 330 V` floor. `Gear::parse` accepts `"N"`; Neutral is not an episode edge, so driving windows still use only D/R/P.
- Physics and behaviour checks run on synthetic seeded data.
- `PackCurrent` uses the engine sign: negative is discharge. Aero `cur_sign` defaults to -1. Driving `C0a` and aero `Q0b` compare V·I with `EnergyRemaining`.

## What the example config already requests

`config/vehicle-fields.example.json` has 58 fields. It requests `HvacPower` (30 s), `ModuleTempMin`, `ModuleTempMax`, `BMSState`, `BrakePedal`, `PedalPosition`, `SentryMode`, and `TpmsPressureFl` / `Fr` / `Rl` / `Rr`. `GpsHeading` `minimum_delta` is 2 degrees. `PackCurrent` `minimum_delta` is 1 A (about 0.37 kW at 370 V) and its `interval_seconds` is 5; `VehicleSpeed` and `PackVoltage` stay at 10 s with `VehicleSpeed` `minimum_delta` 2 mph. The engine writes another Open-Meteo row every 30 min or 10 km (`TRIP_WX_EVERY_S`, `TRIP_WX_EVERY_KM` in `engine/src/domain.rs`) and retries a failed fetch after 300 s (`WX_RETRY_S`). The cache key is the UTC hour and the 0.1 degree cell.

Absent from that file: `AutopilotState`, `BrakePedalPos`, `LifetimeEnergyGainedRegen`, `LateralAcceleration`, `LongitudinalAcceleration`, `SteeringAngle`, `ClimateKeeperMode`. A wall-meter kWh reading is outside Fleet Telemetry.

Packs that still ignore a requested field: battery soak (S4) reads `BatteryHeaterOn`, `PreconditioningEnabled`, and `DefrostMode`, and does not read `HvacPower` or `SentryMode`. Battery and driving temperature bands read `OutsideTemp`, and do not read `ModuleTempMin`. Aero coast (Q6) uses `|V*I|` and deceleration, and does not read `PedalPosition`. Driving `I5b` still needs `LifetimeEnergyGainedRegen`.

Park, charge, and trip fields the dashboard shows are derived from `samples` when `contactor serve` builds the snapshot. `samples.recv_ts` is written on ingest.
