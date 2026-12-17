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

## Cross-Team Audit Notes (R1)
- All 4 packs use the exact live `SCHEMA_SQL` tables and columns, tagging every missing signal explicitly as `[Needs Field Addition]`.
- All 4 packs distinguish the live engine's `PackVoltage >= 200 V` closed-bus rule from the stricter TLC HV-layer `>= 330 V` floor. `Gear::parse` accepts `"N"`; Neutral is not an episode edge, so driving windows still use only D/R/P.
- Physics and behaviour checks run on synthetic seeded data.
- `PackCurrent` uses the engine sign: negative is discharge. Aero `cur_sign` defaults to -1. Driving `C0a` and aero `Q0b` compare V·I with `EnergyRemaining`.

## High-ROI Field / Schema Additions (Ranked Across All 4 Teams)
1. **`HvacPower`** — Unblocks clean winter `Crr`/`CdA` (without it, a 1.5 kW cabin heater fakes a +44% Crr bias), clean parked soak windows, and preheat energy accounting.
2. **`ModuleTempMin` / `ModuleTempMax`** — Replaces outside-temperature proxy for LFP cold-pack regen loss, preheat cost, and cell internal resistance.
3. **`BMSState` (field 160)** — Replaces voltage-only (`200 V` / `330 V`) precharge/contactor detection with ground-truth closed-bus state.
4. **`GpsHeading` & `PackCurrent` `minimum_delta` tuning** (currently `5`, which starves steady-state aero gates and adds ~1.9 kW quantization noise) + periodic mid-trip Open-Meteo weather refresh.
5. **`BrakePedal` / `PedalPosition` / `AutopilotState` / `SentryMode` / `TpmsPressure*`** — Unblocks exact FSD takeover events, friction-brake vs regen split, Sentry soak attribution, and tire-pressure rolling-resistance checks.
6. Park, charge, and trip fields the dashboard shows are derived from `samples` when `contactor serve` builds the snapshot. `samples.recv_ts` is already written on ingest.
