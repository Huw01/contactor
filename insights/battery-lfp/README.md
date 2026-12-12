# Battery, LFP pack health and charging forensics (insights team 1/4)

Everything here is grounded on the real schema: SQLite `samples` from `engine/src/store.rs`, and Neo4j nodes written by `engine.rs` (`close_charge`, `close_park`, `snapshot`, `put_node`) plus `ingest_snapshot.py`.
Labels: **measured** (read in code or run here), **inferred** (follows from measured), **guess** (threshold or prior to tune).
No car, Mac mini, or secret was touched. No real data exists yet: the SQL was run on a temp DB with a seeded scenario, the Cypher was only schema-linted.

## Names that differ from the brief (measured)
- There is no `CellVoltageMax/Min`. The streamed signals are `BrickVoltageMax` / `BrickVoltageMin` (snapshot props `brick_v_max`, `brick_v_min`, `brick_v_spread_v`).
- There is no `TopBalance` field. A top-balance event is **inferred** as closed-bus `Soc >= 99.5` (SQL) or a closed ChargeSession with `end_soc >= 99.5` (Cypher).
- `NominalFullPackEnergyKwh` is the signal, `nominal_full_pack_kwh` the snapshot prop. `RatedRange` is in miles (snapshot `rated_range_km` is converted).

## Run it
- SQLite (on a COPY of the Mac mini DB, read-only): `sqlite3 -readonly raw_telemetry.db`, then `.parameter set :vin "'<VIN>'"`, `.parameter set :t_from 0`, `.parameter set :t_to 9999999999`, then `.read` one statement (each starts with `-- @query Sx`).
- Neo4j: `cypher-shell -f queries.cypher`, or paste one statement at a time.
- Verify: `python3 verify/verify_sql.py` (SQLite syntax + gate behaviour) and `python3 verify/lint_cypher.py` (schema lint).

## TLC validity predicates (do not weaken)
| id | predicate | where enforced |
|---|---|---|
| G-BUS | closed bus: latest `PackVoltage` within 300 s is >= 200 V (SQL), or `contactors_open = false AND pack_voltage_v >= 200` (Cypher). NULL/unknown counts as rejected. Tighten to >= 330 V + `BMSState` Support/Active once streamed | S1, S1b, S2, S3, S4*, S5*, S6, S7, C1, C2 |
| G-SOAK | Gear = `ShiftStateP` and no other gear in window, no `...Charging`/`...Starting` state, no `BatteryHeaterOn` / `PreconditioningEnabled` = 1, no `DefrostMode` != Off, in the window or latched at its start | S4a, S4b, S4c |
| G-CURVE | drop samples with latched `BatteryHeaterOn = 1` or `DetailedChargeState` ending `Starting`. Session-level in the graph: `preconditioned = false` | S5a, S5b, S6, S7 (as the clear point), C4, C5 (no avg_kw/peak_kw returned for heated sessions) |

## Catalog (7 insights, 11 SQLite + 7 Cypher statements = 18)
| # | Insight | Statements | Hidden insight it reveals | Min data | Status | Predicate |
|---|---|---|---|---|---|---|
| 1 | LFP 100% top-balance drift | S1, S1b, C1, C1b | Does `NominalFullPackEnergyKwh` / projected full range sag with days since the last 100% charge, and how often do 100% charges really happen | 2 nominal readings + 1 charge to 100% (a real trend needs ~3 weeks) | **Ready Today** (closed-bus snapshots needed: Rust snapshots only) | G-BUS on the reading and on the 100% sample |
| 2a | Brick imbalance by SoC x temp x rest/load | S2, C2 | Where the spread opens up (LFP is flat mid-SoC so the knees show it), cold-weather growth vs the day-one 2 mV baseline (from the brief, not re-measured) | ~30 brick pairs per band (SQL), ~10 snapshots per band (graph) | **Ready Today** | G-BUS |
| 2b | Pack resistance / sag proxy | S3 | R = dV/dI from current steps (PackCurrent is negative on discharge, measured), by temp: the cold LFP sag behind lost regen and winter range. Wrong-sign pairs are still counted | ~20 steps per band (needs a few drives) | **Ready Today** (needs drive data) | G-BUS (both reads <= 10 s old) |
| 3 | True passive-soak vampire drain, Wh/h and %/day by temp | S4a, S4b, S4c, C3 | Real parked loss with HVAC, heater, charging and trips removed, plus a funnel showing why windows were rejected | 1 pair >= 1 h apart; ~10 clean windows per temp band | S4*: **Ready Today**. C3: **Needs Field Addition**, it is only a screening view (see below) | G-BUS + G-SOAK |
| 4 | True AC/DC charge curve and taper-knee tracker | S5a, S5b, C4 | Real taper shape and knee SoC per session and temp, with corrected `avg_kw`/`peak_kw` | 1 session per kind, 5+ per temp band | **Ready Today** | G-CURVE + G-BUS |
| 5 | Charge efficiency proxy (stored kWh / counted kWh) | S6 | How much of the counted energy lands in the pack, by temp and kind. NOT true wall-to-pack: the counter's reference point is unverified (inferred) | 1 session with >= 3 kWh counted and >= 10 min clean | **Ready Today** as a proxy. True wall number: **Needs Field Addition** [Needs Schema/Field Addition: wall-meter kWh] | G-CURVE + G-BUS |
| 6 | Cold-pack preheat tax | S7, C5 | Minutes and kWh spent warming the pack before the curve is clean, per temp band (S7), and extra minutes per SoC point vs unheated sessions (C5) | 1 cold session, 5+ per band | **Ready Today** for time and in-session kWh. Navigation preconditioning energy before plug-in: **Needs Field Addition** [Needs Schema/Field Addition: HvacPower] | G-CURVE + G-BUS; C5 returns no heated avg_kw/peak_kw |
| 7 | Gate funnel (data-quality canary) | C6, S4c | How much battery history survives G-BUS (REST-sourced and open-contactor snapshots drop out), and where soak windows die | none | **Ready Today** | reports the gates |

## Caveats and field/schema gaps
- **C3 is not gate-complete (measured).** `close_park` in `engine.rs` writes `energy_drain_kwh` from EnergyRemaining at park start/end with only an `included_charging` guard. It records no contactor state, heater, HVAC or Sentry. Use S4a/S4b for the real number. Proposed `close_park` props: `contactors_open_start`, `contactors_open_end`, `heater_or_hvac_seen`, `sentry_on` (tags: [Needs Schema/Field Addition: ParkSession.contactors_open_start], [Needs Schema/Field Addition: ParkSession.heater_or_hvac_seen]).
- **Sentry Mode is invisible today** [Needs Schema/Field Addition: SentryMode]. A Sentry night looks like heavy vampire drain in S4 (inferred).
- **`BMSState` (field 160) is not streamed** [Needs Schema/Field Addition: BMSState]. Until then the bus gate is voltage only (>= 200 V, tighten to >= 330 V), which the HV layer showed can admit a ramping or welded bus.
- **HVAC is a proxy** [Needs Schema/Field Addition: HvacPower]: `PreconditioningEnabled`, `DefrostMode` and `BatteryHeaterOn` only.
- **No pack temperature** [Needs Schema/Field Addition: ModuleTempMax]: temp bands use `OutsideTemp`, not pack temp, so a warm pack in a cold garage is binned cold (inferred).
- **Sleeping car = sparse samples.** The car streams only while awake, so S4 windows run between wakes, and wakes often start on an open contactor (~60 V, e.g. 60.46 V then 359.59 V). The gate rejects those endpoints, so soak windows can be scarce early. S4c shows how many were lost.
- **Latched values.** `BatteryHeaterOn`, `PreconditioningEnabled` and charging power stay at their last value until a new frame, so the gates read "latest <= t", which errs toward exclusion.
- **Charge sessions in SQL** are inferred: gated power samples with no gap over 1 h (ChargeSession nodes are not in SQLite).
- Thresholds that are guesses: rest/load current (2 A / 20 A), taper knee 80% of peak, 1 h minimum soak, 300 s max age for the latest PackVoltage.

## Verification (measured)
- `verify/verify_sql.py`: schema read from `engine/src/store.rs` (`SCHEMA_SQL`), all 11 statements prepared and run on the empty schema, then run against a seeded scenario: 8 single-window VINs (clean, heater, charging, trip, open contactor, energy rose, latched preconditioning, defrost) each land only in the intended S4c bucket, S4a returns 1 row (10.0 Wh/h) for the clean one and 0 for the rest, S1 drops an open-bus reading, S3 recovers an 80 mOhm step, S5 removes heater/Starting samples, S6/S7 compute. Output in `verify/RESULT.txt`.
- `verify/lint_cypher.py`: 7 statements, every label, relationship and property is in an allow-list grounded in `engine/src` / `ingest_snapshot.py`, brackets balanced, gate predicates present. Mutation-tested (a fake property and relationship are caught). **Not executed on Neo4j**, so Cypher runtime behaviour (for example the `CALL { WITH v, s ... }` subquery in C1, Neo4j 5 syntax) is unverified.
