# Battery, LFP pack health and charging forensics (insights team 1/4)

Everything here is grounded on SQLite `samples` from `engine/src/store.rs`. Charge and park summaries the dashboard shows are rebuilt from those rows by `contactor serve`.
Labels: **measured** (read in code or run here), **inferred** (follows from measured), **guess** (threshold or prior to tune).
No car or secret was touched. No real data exists yet: the SQL was run on a temp DB with a seeded scenario.

## Names that differ from the brief (measured)
- There is no `CellVoltageMax/Min`. The streamed signals are `BrickVoltageMax` / `BrickVoltageMin` (snapshot props `brick_v_max`, `brick_v_min`, `brick_v_spread_v`).
- There is no `TopBalance` field. A top-balance event is **inferred** as closed-bus `Soc >= 99.5`, or a charge session the dashboard rebuilds with `end_soc >= 99.5`.
- `NominalFullPackEnergyKwh` is the signal, `nominal_full_pack_kwh` the snapshot prop. `RatedRange` is in miles (snapshot `rated_range_km` is converted).

## Run it
- SQLite (on a COPY of your telemetry DB, read-only): `sqlite3 -readonly raw_telemetry.db`, then `.parameter set :vin "'<VIN>'"`, `.parameter set :t_from 0`, `.parameter set :t_to 9999999999`, then `.read` one statement (each starts with `-- @query Sx`).
- Verify: `python3 insights/battery-lfp/verify.py` (or `python3 verify.py` from this directory). The schema path is resolved from the script.

## TLC validity predicates (do not weaken)
| id | predicate | where enforced |
|---|---|---|
| G-BUS | closed bus: latest `PackVoltage` within 300 s is >= 200 V. NULL/unknown counts as rejected. Tighten to >= 330 V + `BMSState` Support/Active once streamed | S1, S1b, S2, S3, S4*, S5*, S6, S7 |
| G-SOAK | Gear = `ShiftStateP` and no other gear in window, no `...Charging`/`...Starting` state, no `BatteryHeaterOn` / `PreconditioningEnabled` = 1, no `DefrostMode` != Off, in the window or latched at its start | S4a, S4b, S4c |
| G-CURVE | drop samples with latched `BatteryHeaterOn = 1` or `DetailedChargeState` ending `Starting` | S5a, S5b, S6, S7 (as the clear point) |

## Catalog (SQLite)
| # | Insight | Statements | Hidden insight it reveals | Min data | Status | Predicate |
|---|---|---|---|---|---|---|
| 1 | LFP 100% top-balance drift | S1, S1b | Does `NominalFullPackEnergyKwh` / projected full range sag with days since the last 100% charge, and how often do 100% charges really happen | 2 nominal readings + 1 charge to 100% (a real trend needs ~3 weeks) | **Ready Today** | G-BUS on the reading and on the 100% sample |
| 2a | Brick imbalance by SoC x temp x rest/load | S2 | Where the spread opens up (LFP is flat mid-SoC so the knees show it), and how far the band sits from a 2 mV reference spread | ~30 brick pairs per band | **Ready Today** | G-BUS |
| 2b | Pack resistance / sag proxy | S3 | R = dV/dI from current steps (PackCurrent is negative on discharge, measured), by temp: the cold LFP sag behind lost regen and winter range. Wrong-sign pairs are still counted | ~20 steps per band (needs a few drives) | **Ready Today** (needs drive data) | G-BUS (both reads <= 10 s old) |
| 3 | True passive-soak vampire drain, Wh/h and %/day by temp | S4a, S4b, S4c | Real parked loss with HVAC, heater, charging and trips removed, plus a funnel showing why windows were rejected | 1 pair >= 1 h apart; ~10 clean windows per temp band | **Ready Today** | G-BUS + G-SOAK |
| 4 | True AC/DC charge curve and taper-knee tracker | S5a, S5b | Real taper shape and knee SoC per session and temp, with corrected `avg_kw`/`peak_kw` | 1 session per kind, 5+ per temp band | **Ready Today** | G-CURVE + G-BUS |
| 5 | Charge efficiency proxy (stored kWh / counted kWh) | S6 | How much of the counted energy lands in the pack, by temp and kind. NOT true wall-to-pack: the counter's reference point is unverified (inferred) | 1 session with >= 3 kWh counted and >= 10 min clean | **Ready Today** as a proxy. True wall number: **Needs Field Addition** [Needs Schema/Field Addition: wall-meter kWh] | G-CURVE + G-BUS |
| 6 | Cold-pack preheat tax | S7 | Minutes and kWh spent warming the pack before the curve is clean, per temp band | 1 cold session, 5+ per band | **Ready Today** for time and in-session kWh. The example config requests `HvacPower`; this query does not separate navigation preconditioning energy before plug-in | G-CURVE + G-BUS |
| 7 | Gate funnel (data-quality canary) | S4c | How much battery history survives G-BUS (open-contactor samples drop out), and where soak windows die | none | **Ready Today** | reports the gates |

## Caveats and field/schema gaps
- **S4a/S4b are the soak number.** Drain is the EnergyRemaining difference across a window that passes G-SOAK (parked, no charge, no heater, no defrost). S4c counts why other windows were rejected.
- **Sentry Mode.** The example config requests `SentryMode`. S4 does not read it, so an armed Sentry night still looks like heavy vampire drain (inferred).
- **`BMSState` (field 160) is in the example config.** This pack's bus gate is still voltage only (>= 200 V). The HV layer treats 200-330 V as ramping and wants `>= 330 V` plus `BMSState` Support/Active.
- **HVAC.** The example config requests `HvacPower`. This pack still uses `PreconditioningEnabled`, `DefrostMode`, and `BatteryHeaterOn`. [Needs Schema/Field Addition: ClimateKeeperMode].
- **Pack temperature.** The example config requests `ModuleTempMin` and `ModuleTempMax`. Temp bands in this pack still use `OutsideTemp`, so a warm pack in a cold garage is binned cold (inferred).
- **Sleeping car = sparse samples.** The car streams only while awake, so S4 windows run between wakes, and wakes often start on an open contactor (~60 V, e.g. 60.46 V then 359.59 V). The gate rejects those endpoints, so soak windows can be scarce early. S4c shows how many were lost.
- **Latched values.** `BatteryHeaterOn`, `PreconditioningEnabled` and charging power stay at their last value until a new frame, so the gates read "latest <= t", which errs toward exclusion.
- **Charge sessions in SQL** are inferred: gated power samples with no gap over 1 h (ChargeSession nodes are not in SQLite).
- Thresholds that are guesses: rest/load current (2 A / 20 A), taper knee 80% of peak, 1 h minimum soak, 300 s max age for the latest PackVoltage.

## Verification (measured)
- `verify.py`: schema read from `engine/src/store.rs` (`SCHEMA_SQL`), all 11 statements prepared and run on the empty schema, then run against a seeded scenario: 8 single-window VINs (clean, heater, charging, trip, open contactor, energy rose, latched preconditioning, defrost) each land only in the intended S4c bucket, S4a returns 1 row (10.0 Wh/h) for the clean one and 0 for the rest, S1 drops an open-bus reading, S3 recovers an 80 mOhm step, S5 removes heater/Starting samples, S6/S7 compute.
