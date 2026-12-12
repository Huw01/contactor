# Contactor Live-State Insights Catalog

Four specialist query packs built against the live Contactor SQLite (`engine/src/store.rs`) and Neo4j (`engine/src/engine.rs`) schemas, gated by the 6-layer TLC statechart invariants (`layers/ARCHITECTURE.md`).

## Verification Status (`measured`)
| Team | Folder | SQLite Queries | Cypher Queries | SQLite Verification | Cypher Verification |
|---|---|---:|---:|---|---|
| 1. Battery & LFP | `battery-lfp/` | 11 | 7 | PASS (empty + 8-bucket seeded soak funnel) | Schema-linted (not run on Neo4j) |
| 2. Aero & Winter | `aero-winter/` | 13 result sets (42 stmts) | 4 | PASS (read-only + 18/18 simulated CdA=0.58 physics checks) | Schema-linted (not run on Neo4j) |
| 3. Driving & FSD | `driving-fsd/` | 13 SELECTs | 11 | PASS (read-only + seeded trips/regen/handover checks) | Schema-linted + mutation tested (not run on Neo4j) |
| 4. Ops & Anomalies | `ops-anomalies/` | 21 | 17 | PASS (59/59 seeded checks incl. day-one 60.46→359.59 V ramp + morning brief) | Schema-linted (not run on Neo4j) |
| **Total** | | **58 query sets** | **39 statements** | **All SQLite verified against live `SCHEMA_SQL`** | **All Cypher schema-linted; run once in Neo4j Browser on real data** |

## Cross-Team Audit Notes (R1)
- All 4 packs use the exact live `SCHEMA_SQL` tables/columns and `engine.rs` Neo4j labels/relationships/properties, tagging every missing signal explicitly as `[Needs Field Addition]`.
- All 4 packs distinguish the live engine's `PackVoltage >= 200 V` closed-bus rule from the stricter TLC HV-layer `>= 330 V` floor (Finding F2) and flag `Gear::parse` ignoring `"N"` (Finding F1).
- Real car data is still ~131 samples with 0 drives (`measured`), so physics/behavioral findings are verified on synthetic/seeded data (`inferred` for real drives until data arrives).
- Unchecked assumption: `PackCurrent` sign convention on drive vs regen is a `guess` — run `driving-fsd/queries.sql` `C0a` on the first real drive.

## High-ROI Field / Schema Additions (Ranked Across All 4 Teams)
1. **`HvacPower`** — Unblocks clean winter `Crr`/`CdA` (without it, a 1.5 kW cabin heater fakes a +44% Crr bias), clean parked soak windows, and preheat energy accounting.
2. **`ModuleTempMin` / `ModuleTempMax`** — Replaces outside-temperature proxy for LFP cold-pack regen loss, preheat cost, and cell internal resistance.
3. **`BMSState` (field 160)** — Replaces voltage-only (`200 V` / `330 V`) precharge/contactor detection with ground-truth closed-bus state.
4. **`GpsHeading` & `PackCurrent` `minimum_delta` tuning** (currently `5`, which starves steady-state aero gates and adds ~1.9 kW quantization noise) + periodic mid-trip Open-Meteo weather refresh.
5. **`BrakePedal` / `PedalPosition` / `AutopilotState` / `SentryMode` / `TpmsPressure*`** — Unblocks exact FSD takeover events, friction-brake vs regen split, Sentry soak attribution, and tire-pressure rolling-resistance checks.
6. **Engine schema additions (zero Tesla API cost):** `samples.recv_ts` (resend latency), `outbox` table (offline backlog), `ParkSession` gate properties (contactor/heater/HVAC/Sentry flags), and copying already-streamed nav fields (`ExpectedEnergyPercentAtTripArrival`, `DestinationName`, etc.) onto `Trip` nodes.
