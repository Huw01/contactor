-- =============================================================================
-- Contactor / Tesla Lab -- Battery, LFP pack health and charging forensics (SQLite)
-- Source of truth for the schema: engine/src/store.rs (SCHEMA_SQL).
-- Table used: samples(vin, ts, name, num, txt, lat, lon, resend). ts = unix seconds UTC. Booleans are 1/0 in num.
-- Enum signals are raw txt, e.g. Gear='ShiftStateP', DetailedChargeState='DetailedChargeStateStarting'.
-- Units as streamed: RatedRange in miles, Soc in percent, EnergyRemaining and NominalFullPackEnergyKwh in kWh,
-- PackVoltage V, PackCurrent A, Brick* V, OutsideTemp C, *ChargingPower kW.
--
-- Parameters (all read-only queries). In sqlite3:  .parameter set :vin "'<VIN>'"  .parameter set :t_from 0  .parameter set :t_to 9999999999
--
-- TLC validity gates enforced (layers/ARCHITECTURE.md, physics/pitot/README.md):
--   G-BUS   closed bus: latest PackVoltage within 300 s of the sample is >= 200 V (an open contactor reads ~60 V).
--           Stricter rule once streamed: >= 330 V AND BMSState in (Support, Active)
--           [Needs Schema/Field Addition: BMSState]  (Fleet Telemetry field 160, not in the 47 configured fields).
--   G-SOAK  passive soak: Gear = ShiftStateP and no other gear in window; no Charging/Starting state; no BatteryHeaterOn,
--           PreconditioningEnabled or DefrostMode != Off in window or latched at its start.
--           [Needs Schema/Field Addition: HvacPower, SentryMode, ClimateKeeperMode] (HVAC proxy only today).
--   G-CURVE charge curve / avg_kw / peak_kw: drop BatteryHeaterOn = 1 samples and DetailedChargeState = '...Starting' samples.
-- =============================================================================

-- @query S1
-- 1. LFP 100% top-balance calibration drift (raw samples).
-- Hidden insight: does the BMS's NominalFullPackEnergyKwh / projected full range sag the longer the pack goes without a 100% charge?
-- "TopBalance" is not a signal. A top-balance event is inferred as a closed-bus Soc >= 99.5 sample (label: inferred).
-- Gate: G-BUS on the nominal-energy sample AND on the 100% sample. Min data: 2 readings of NominalFullPackEnergyKwh and 1 Soc >= 99.5.
WITH full_evt AS (
  SELECT s.ts FROM samples s
  WHERE s.vin=:vin AND s.name='Soc' AND s.num >= 99.5 AND s.ts BETWEEN :t_from AND :t_to
    AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=s.ts AND x.ts>=s.ts-300 ORDER BY x.ts DESC LIMIT 1), 0) >= 200
), nf AS (
  SELECT n.ts, n.num AS nominal_kwh,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=n.ts AND x.ts>=n.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=n.ts ORDER BY x.ts DESC LIMIT 1) AS soc,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='RatedRange' AND x.ts<=n.ts ORDER BY x.ts DESC LIMIT 1) AS rated_mi,
         (SELECT max(f.ts) FROM full_evt f WHERE f.ts <= n.ts) AS t_full
  FROM samples n
  WHERE n.vin=:vin AND n.name='NominalFullPackEnergyKwh' AND n.num IS NOT NULL AND n.ts BETWEEN :t_from AND :t_to
)
SELECT datetime(ts,'unixepoch') AS at_utc,
       ROUND(nominal_kwh, 3) AS nominal_full_kwh,
       ROUND(v_pack, 1) AS pack_v,
       soc,
       CASE WHEN t_full IS NULL THEN NULL ELSE ROUND((ts - t_full) / 86400.0, 2) END AS days_since_100pct,
       ROUND(rated_mi * 1.609344, 1) AS rated_range_km,
       CASE WHEN soc >= 20 AND rated_mi IS NOT NULL THEN ROUND(rated_mi * 1.609344 / (soc / 100.0), 1) END AS projected_full_range_km
FROM nf
WHERE COALESCE(v_pack, 0) >= 200
ORDER BY ts;

-- @query S1b
-- 1b. Cadence of 100% charges (days between closed-bus Soc >= 99.5 days). Long gaps are where drift in S1 can show up.
WITH full_day AS (
  SELECT DATE(s.ts,'unixepoch') AS d, MIN(s.ts) AS first_ts
  FROM samples s
  WHERE s.vin=:vin AND s.name='Soc' AND s.num >= 99.5 AND s.ts BETWEEN :t_from AND :t_to
    AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=s.ts AND x.ts>=s.ts-300 ORDER BY x.ts DESC LIMIT 1), 0) >= 200
  GROUP BY d
)
SELECT d AS full_charge_day_utc,
       ROUND((first_ts - LAG(first_ts) OVER (ORDER BY first_ts)) / 86400.0, 2) AS days_since_previous_100pct
FROM full_day
ORDER BY d;

-- @query S2
-- 2. Brick voltage imbalance (BrickVoltageMax - BrickVoltageMin) by SoC band x outside temp x rest/load.
-- Hidden insight: where in the SoC window and at what cold temperature the pack spreads out (LFP is flat mid-SoC, so spread
-- balloons at the knees), and how that compares to the day-one 2 mV baseline (baseline taken from the task brief, not re-measured here).
-- Gate: G-BUS. regime: rest |I| < 2 A, light < 20 A, load >= 20 A (thresholds are guesses). Min data: ~30 brick pairs for a stable band.
WITH b AS (
  SELECT mx.ts, mx.num AS vmax,
         (SELECT m.num FROM samples m WHERE m.vin=:vin AND m.name='BrickVoltageMin' AND m.ts<=mx.ts AND m.ts>=mx.ts-120 ORDER BY m.ts DESC LIMIT 1) AS vmin,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=mx.ts AND x.ts>=mx.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=mx.ts ORDER BY x.ts DESC LIMIT 1) AS soc,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=mx.ts ORDER BY x.ts DESC LIMIT 1) AS t_out,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackCurrent' AND x.ts<=mx.ts AND x.ts>=mx.ts-60 ORDER BY x.ts DESC LIMIT 1) AS amps
  FROM samples mx
  WHERE mx.vin=:vin AND mx.name='BrickVoltageMax' AND mx.num IS NOT NULL AND mx.ts BETWEEN :t_from AND :t_to
), g AS (
  SELECT *, (vmax - vmin) * 1000.0 AS spread_mv,
         CASE WHEN amps IS NULL THEN 'unknown' WHEN ABS(amps) < 2 THEN 'rest' WHEN ABS(amps) < 20 THEN 'light' ELSE 'load' END AS regime
  FROM b
  WHERE vmin IS NOT NULL AND COALESCE(v_pack, 0) >= 200 AND vmax >= vmin
)
SELECT CASE WHEN soc IS NULL THEN NULL ELSE CAST(soc/10.0 AS INTEGER)*10 END AS soc_band_floor,
       CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
       regime,
       COUNT(*) AS n,
       ROUND(AVG(spread_mv), 2) AS avg_spread_mv,
       ROUND(MIN(spread_mv), 2) AS min_spread_mv,
       ROUND(MAX(spread_mv), 2) AS max_spread_mv,
       ROUND(AVG(spread_mv) - 2.0, 2) AS avg_delta_vs_dec11_2mv
FROM g
GROUP BY soc_band_floor, outside_temp_band, regime
ORDER BY soc_band_floor, outside_temp_band, regime;

-- @query S3
-- 3. Pack internal-resistance proxy from current steps: R = dV/dI (PackCurrent is negative on discharge) between two PackCurrent samples <= 20 s apart with |dI| >= 40 A.
-- Hidden insight: LFP resistance climbs hard in the cold, so this is the sag you feel (and lose regen to) in a cold-climate winter.
-- Gate: G-BUS on both voltage reads (<= 10 s old). PackCurrent sign is measured: negative = discharge, positive = regen (first logged drive),
-- so wrong-sign pairs are still counted, not silently dropped. Min data: ~20 steps per band.
WITH c AS (
  SELECT ts AS t_cur, num AS amps,
         LAG(ts)  OVER (ORDER BY ts) AS t_prev,
         LAG(num) OVER (ORDER BY ts) AS a_prev
  FROM samples WHERE vin=:vin AND name='PackCurrent' AND num IS NOT NULL AND ts BETWEEN :t_from AND :t_to
), d AS (
  SELECT t_cur, amps, a_prev,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t_cur AND x.ts>=t_cur-10 ORDER BY x.ts DESC LIMIT 1) AS v1, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t_prev AND x.ts>=t_prev-10 ORDER BY x.ts DESC LIMIT 1) AS v0,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t_cur ORDER BY x.ts DESC LIMIT 1) AS soc, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=t_cur ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM c
  WHERE t_prev IS NOT NULL AND t_cur - t_prev <= 20 AND ABS(amps - a_prev) >= 40
), r AS (
  SELECT *, ((v1 - v0) / (amps - a_prev)) * 1000.0 AS r_mohm
  FROM d WHERE COALESCE(v1, 0) >= 200 AND COALESCE(v0, 0) >= 200
)
SELECT CASE WHEN soc IS NULL THEN NULL ELSE CAST(soc/20.0 AS INTEGER)*20 END AS soc_band_floor,
       CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
       COUNT(*) AS n_steps,
       SUM(r_mohm <= 0) AS n_wrong_sign,
       ROUND(AVG(CASE WHEN r_mohm > 0 THEN r_mohm END), 2) AS avg_r_mohm_pack
FROM r
GROUP BY soc_band_floor, outside_temp_band
ORDER BY soc_band_floor, outside_temp_band;

-- @query S4a
-- 4a. TRUE passive-soak vampire drain per window between consecutive EnergyRemaining samples (>= 1 h apart).
-- Hidden insight: what the pack really loses parked, with HVAC preheat / battery heater / charging / driving removed,
-- in Wh/h and %/day, stratified by outside temp (cold-soak LFP pack warming itself vs summer baseline).
-- Gates: G-BUS (both endpoints) + G-SOAK (parked, no charge, no heater/preconditioning/defrost). ok_energy_not_rising drops
-- windows where energy rose (an unseen charge), counted in S4c. Sentry Mode is NOT observable today:
-- [Needs Schema/Field Addition: SentryMode] so a Sentry night will look like fat vampire drain (inferred). Outside temp = latest OutsideTemp at window end (inferred; the car samples it only awake).
WITH er AS (
  SELECT ts, num FROM samples
  WHERE vin=:vin AND name='EnergyRemaining' AND num IS NOT NULL AND ts BETWEEN :t_from AND :t_to
), pr AS (
  SELECT LAG(ts) OVER (ORDER BY ts) AS t0, ts AS t1, LAG(num) OVER (ORDER BY ts) AS e0, num AS e1 FROM er
), win AS (
  SELECT t0, t1, e0, e1, (t1 - t0) / 3600.0 AS hours,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t0 AND x.ts>=t0-300 ORDER BY x.ts DESC LIMIT 1) AS v0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t1 AND x.ts>=t1-300 ORDER BY x.ts DESC LIMIT 1) AS v1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1) AS s0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS s1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM pr WHERE t0 IS NOT NULL AND t1 - t0 >= 3600
), flg AS (
  SELECT *,
    (COALESCE(v0, 0) >= 200 AND COALESCE(v1, 0) >= 200) AS ok_bus,
    (COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') = 'ShiftStateP'
       AND NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts BETWEEN t0 AND t1 AND x.txt <> 'ShiftStateP')) AS ok_parked,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name IN ('DetailedChargeState','ChargeState') AND x.ts BETWEEN t0 AND t1
                   AND (x.txt LIKE '%Charging' OR x.txt LIKE '%Starting'))
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting') AS ok_nocharge,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.ts BETWEEN t0 AND t1
                   AND ((x.name IN ('BatteryHeaterOn','PreconditioningEnabled') AND x.num = 1)
                     OR (x.name = 'DefrostMode' AND x.txt NOT LIKE '%Off')))
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PreconditioningEnabled' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DefrostMode' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 'Off') LIKE '%Off') AS ok_noheat,
    (e1 <= e0 + 0.05) AS ok_energy_not_rising
  FROM win
)
SELECT datetime(t0,'unixepoch') AS from_utc, datetime(t1,'unixepoch') AS to_utc,
       ROUND(hours, 2) AS hours,
       ROUND(e0 - e1, 3) AS drain_kwh,
       ROUND((e0 - e1) * 1000.0 / hours, 1) AS wh_per_hour,
       CASE WHEN s0 IS NOT NULL AND s1 IS NOT NULL THEN ROUND((s0 - s1) / hours * 24.0, 3) END AS soc_pct_per_day,
       ROUND(t_out, 1) AS outside_c, CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band
FROM flg
WHERE ok_bus AND ok_parked AND ok_nocharge AND ok_noheat AND ok_energy_not_rising
ORDER BY t0;

-- @query S4b
-- 4b. Vampire drain rollup by outside-temp band (hours-weighted, so a 30 h soak counts more than a 1 h one).
WITH er AS (
  SELECT ts, num FROM samples
  WHERE vin=:vin AND name='EnergyRemaining' AND num IS NOT NULL AND ts BETWEEN :t_from AND :t_to
), pr AS (
  SELECT LAG(ts) OVER (ORDER BY ts) AS t0, ts AS t1, LAG(num) OVER (ORDER BY ts) AS e0, num AS e1 FROM er
), win AS (
  SELECT t0, t1, e0, e1, (t1 - t0) / 3600.0 AS hours,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t0 AND x.ts>=t0-300 ORDER BY x.ts DESC LIMIT 1) AS v0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t1 AND x.ts>=t1-300 ORDER BY x.ts DESC LIMIT 1) AS v1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1) AS s0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS s1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM pr WHERE t0 IS NOT NULL AND t1 - t0 >= 3600
), flg AS (
  SELECT *,
    (COALESCE(v0, 0) >= 200 AND COALESCE(v1, 0) >= 200) AS ok_bus,
    (COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') = 'ShiftStateP'
       AND NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts BETWEEN t0 AND t1 AND x.txt <> 'ShiftStateP')) AS ok_parked,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name IN ('DetailedChargeState','ChargeState') AND x.ts BETWEEN t0 AND t1
                   AND (x.txt LIKE '%Charging' OR x.txt LIKE '%Starting'))
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting') AS ok_nocharge,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.ts BETWEEN t0 AND t1
                   AND ((x.name IN ('BatteryHeaterOn','PreconditioningEnabled') AND x.num = 1)
                     OR (x.name = 'DefrostMode' AND x.txt NOT LIKE '%Off')))
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PreconditioningEnabled' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DefrostMode' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 'Off') LIKE '%Off') AS ok_noheat,
    (e1 <= e0 + 0.05) AS ok_energy_not_rising
  FROM win
)
SELECT CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
       COUNT(*) AS windows,
       ROUND(SUM(hours), 1) AS total_hours,
       ROUND(SUM(e0 - e1) * 1000.0 / SUM(hours), 1) AS wh_per_hour,
       ROUND(SUM(CASE WHEN s0 IS NOT NULL AND s1 IS NOT NULL THEN s0 - s1 END) * 24.0 / SUM(CASE WHEN s0 IS NOT NULL AND s1 IS NOT NULL THEN hours END), 3) AS soc_pct_per_day
FROM flg
WHERE ok_bus AND ok_parked AND ok_nocharge AND ok_noheat AND ok_energy_not_rising
GROUP BY outside_temp_band
ORDER BY outside_temp_band;

-- @query S4c
-- 4c. Gate funnel: why candidate windows (>= 1 h between EnergyRemaining samples) were rejected. Use it to see whether the
-- data is too sparse (e.g. every wake starts on an open contactor) before trusting S4a/S4b.
WITH er AS (
  SELECT ts, num FROM samples
  WHERE vin=:vin AND name='EnergyRemaining' AND num IS NOT NULL AND ts BETWEEN :t_from AND :t_to
), pr AS (
  SELECT LAG(ts) OVER (ORDER BY ts) AS t0, ts AS t1, LAG(num) OVER (ORDER BY ts) AS e0, num AS e1 FROM er
), win AS (
  SELECT t0, t1, e0, e1, (t1 - t0) / 3600.0 AS hours,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t0 AND x.ts>=t0-300 ORDER BY x.ts DESC LIMIT 1) AS v0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=t1 AND x.ts>=t1-300 ORDER BY x.ts DESC LIMIT 1) AS v1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1) AS s0, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS s1,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=t1 ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM pr WHERE t0 IS NOT NULL AND t1 - t0 >= 3600
), flg AS (
  SELECT *,
    (COALESCE(v0, 0) >= 200 AND COALESCE(v1, 0) >= 200) AS ok_bus,
    (COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') = 'ShiftStateP'
       AND NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name='Gear' AND x.ts BETWEEN t0 AND t1 AND x.txt <> 'ShiftStateP')) AS ok_parked,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.name IN ('DetailedChargeState','ChargeState') AND x.ts BETWEEN t0 AND t1
                   AND (x.txt LIKE '%Charging' OR x.txt LIKE '%Starting'))
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Charging'
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='ChargeState' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), '') NOT LIKE '%Starting') AS ok_nocharge,
    (NOT EXISTS (SELECT 1 FROM samples x WHERE x.vin=:vin AND x.ts BETWEEN t0 AND t1
                   AND ((x.name IN ('BatteryHeaterOn','PreconditioningEnabled') AND x.num = 1)
                     OR (x.name = 'DefrostMode' AND x.txt NOT LIKE '%Off')))
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PreconditioningEnabled' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 0) <> 1
       AND COALESCE((SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DefrostMode' AND x.ts<=t0 ORDER BY x.ts DESC LIMIT 1), 'Off') LIKE '%Off') AS ok_noheat,
    (e1 <= e0 + 0.05) AS ok_energy_not_rising
  FROM win
)
SELECT COUNT(*) AS candidate_windows,
       SUM(ok_bus) AS pass_closed_bus,
       SUM(NOT ok_bus) AS rejected_open_or_unknown_bus,
       SUM(ok_bus AND NOT ok_parked) AS rejected_not_parked_or_trip,
       SUM(ok_bus AND ok_parked AND NOT ok_nocharge) AS rejected_charging,
       SUM(ok_bus AND ok_parked AND ok_nocharge AND NOT ok_noheat) AS rejected_heater_or_hvac,
       SUM(ok_bus AND ok_parked AND ok_nocharge AND ok_noheat AND NOT ok_energy_not_rising) AS rejected_energy_rose,
       SUM(ok_bus AND ok_parked AND ok_nocharge AND ok_noheat AND ok_energy_not_rising) AS clean_soak_windows
FROM flg;

-- @query S5a
-- 5a. True AC vs DC charge curves: kW vs SoC (5% bins) x outside temp, with preheat samples removed.
-- Hidden insight: the real taper shape of the LFP pack, free of the heater-ramp samples that currently pollute ChargeSession.avg_kw / peak_kw.
-- Gate: G-CURVE (heater latched 1 -> drop; DetailedChargeState '...Starting' -> drop) + G-BUS. kind = DC when the DC series, else AC.
-- Min data: 1 charge session per kind; 5+ sessions per temp band to trust the bands.
WITH pw AS (
  SELECT p.ts, p.name AS series, p.num AS kw,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS soc, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=p.ts AND x.ts>=p.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS heater,
         (SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS dcs,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM samples p
  WHERE p.vin=:vin AND p.name IN ('DCChargingPower','ACChargingPower') AND p.num > 0 AND p.ts BETWEEN :t_from AND :t_to
), ok AS (
  SELECT * FROM pw
  WHERE COALESCE(v_pack, 0) >= 200
    AND COALESCE(heater, 0) <> 1
    AND COALESCE(dcs, '') NOT LIKE '%Starting'
    AND soc IS NOT NULL
), g1 AS (
  SELECT *, CASE WHEN ts - LAG(ts) OVER (PARTITION BY series ORDER BY ts) > 3600 THEN 1 ELSE 0 END AS brk FROM ok
), g2 AS (
  SELECT *, SUM(brk) OVER (PARTITION BY series ORDER BY ts) AS sess FROM g1
)
SELECT CASE series WHEN 'DCChargingPower' THEN 'DC' ELSE 'AC' END AS kind,
       CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
       CASE WHEN soc IS NULL THEN NULL ELSE CAST(soc/5.0 AS INTEGER)*5 END AS soc_bin_floor,
       COUNT(*) AS n,
       ROUND(AVG(kw), 2) AS avg_kw,
       ROUND(MAX(kw), 2) AS max_kw
FROM g2
GROUP BY kind, outside_temp_band, soc_bin_floor
ORDER BY kind, outside_temp_band, soc_bin_floor;

-- @query S5b
-- 5b. Per-session LFP taper-knee tracker. Session = run of gated power samples with no > 1 h gap (inferred; ChargeSession nodes are not in SQLite).
-- knee_soc = lowest SoC above the peak where kW has fallen to <= 80% of the session peak (0.8 is a guess). NULL on a flat AC session.
-- avg_kw / peak_kw here are the CORRECTED values (preheat and Starting samples excluded). Compare to ChargeSession.avg_kw in C4.
WITH pw AS (
  SELECT p.ts, p.name AS series, p.num AS kw,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS soc, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=p.ts AND x.ts>=p.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS heater,
         (SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS dcs,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM samples p
  WHERE p.vin=:vin AND p.name IN ('DCChargingPower','ACChargingPower') AND p.num > 0 AND p.ts BETWEEN :t_from AND :t_to
), ok AS (
  SELECT * FROM pw
  WHERE COALESCE(v_pack, 0) >= 200
    AND COALESCE(heater, 0) <> 1
    AND COALESCE(dcs, '') NOT LIKE '%Starting'
    AND soc IS NOT NULL
), g1 AS (
  SELECT *, CASE WHEN ts - LAG(ts) OVER (PARTITION BY series ORDER BY ts) > 3600 THEN 1 ELSE 0 END AS brk FROM ok
), g2 AS (
  SELECT *, SUM(brk) OVER (PARTITION BY series ORDER BY ts) AS sess FROM g1
)
SELECT datetime(MIN(ts),'unixepoch') AS start_utc,
       CASE series WHEN 'DCChargingPower' THEN 'DC' ELSE 'AC' END AS kind,
       COUNT(*) AS n_samples,
       ROUND(MAX(kw), 2) AS peak_kw,
       ROUND(AVG(kw), 2) AS avg_kw_gated,
       (SELECT g.soc FROM g2 g WHERE g.series=g2.series AND g.sess=g2.sess ORDER BY g.kw DESC, g.ts LIMIT 1) AS soc_at_peak,
       (SELECT MIN(g.soc) FROM g2 g WHERE g.series=g2.series AND g.sess=g2.sess AND g.kw <= 0.8 * MAX(g2.kw)
           AND g.soc > (SELECT g3.soc FROM g2 g3 WHERE g3.series=g2.series AND g3.sess=g2.sess ORDER BY g3.kw DESC, g3.ts LIMIT 1)) AS knee_soc,
       MIN(soc) AS soc_min, MAX(soc) AS soc_max,
       ROUND(AVG(t_out), 1) AS avg_outside_c
FROM g2
GROUP BY series, sess
ORDER BY MIN(ts);

-- @query S6
-- 6. Charge efficiency proxy: kWh stored in the pack (delta EnergyRemaining) / kWh counted by the charger-in counter (AC|DC ChargingEnergyIn),
-- measured ONLY across the gated (post-preheat, non-Starting, closed-bus) part of each session.
-- Hidden insight: how much of what you pay for lands in the pack (AC losses, LFP heat, cold). NOT true wall-to-pack: the counter is
-- Tesla's own and whether it is wall-side or pack-side is unverified (label: inferred). A real wall number needs a meter:
-- [Needs Schema/Field Addition: wall-meter kWh (external, e.g. a Shelly/Emporia reading)]. Min data: >= 3 kWh counted and >= 10 min per session.
WITH pw AS (
  SELECT p.ts, p.name AS series, p.num AS kw,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='Soc' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS soc, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=p.ts AND x.ts>=p.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS heater,
         (SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS dcs,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM samples p
  WHERE p.vin=:vin AND p.name IN ('DCChargingPower','ACChargingPower') AND p.num > 0 AND p.ts BETWEEN :t_from AND :t_to
), ok AS (
  SELECT * FROM pw
  WHERE COALESCE(v_pack, 0) >= 200
    AND COALESCE(heater, 0) <> 1
    AND COALESCE(dcs, '') NOT LIKE '%Starting'
    AND soc IS NOT NULL
), g1 AS (
  SELECT *, CASE WHEN ts - LAG(ts) OVER (PARTITION BY series ORDER BY ts) > 3600 THEN 1 ELSE 0 END AS brk FROM ok
), g2 AS (
  SELECT *, SUM(brk) OVER (PARTITION BY series ORDER BY ts) AS sess FROM g1
), s AS (
  SELECT series, sess, MIN(ts) AS t_a, MAX(ts) AS t_b, AVG(t_out) AS t_out FROM g2 GROUP BY series, sess
)
SELECT datetime(t_a,'unixepoch') AS start_utc,
       CASE series WHEN 'DCChargingPower' THEN 'DC' ELSE 'AC' END AS kind,
       ROUND((t_b - t_a) / 60.0, 1) AS minutes,
       ROUND((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_b ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_a ORDER BY x.ts DESC LIMIT 1), 3) AS counter_in_kwh,
       ROUND((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=t_b ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=t_a ORDER BY x.ts DESC LIMIT 1), 3) AS stored_kwh,
       ROUND(((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=t_b ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=t_a ORDER BY x.ts DESC LIMIT 1)) / ((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_b ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_a ORDER BY x.ts DESC LIMIT 1)), 4) AS stored_over_counted,
       ROUND(t_out, 1) AS avg_outside_c
FROM s
WHERE (t_b - t_a) >= 600 AND ((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_b ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= t_a ORDER BY x.ts DESC LIMIT 1)) >= 3
ORDER BY t_a;

-- @query S7
-- 7. Cold-pack preheat tax per charge session: time and kWh spent warming the LFP pack before the curve is clean.
-- Per session: t_start = first charger-power sample; t_clear = first sample with the heater off, non-Starting and closed bus (G-CURVE + G-BUS).
-- preheat_minutes = t_clear - t_start. tax_kwh = counter energy in over [t_start, t_clear] minus the energy that actually reached the pack
-- (delta EnergyRemaining) = heater + cabin + losses while still charging (inferred). heater_lead_min = how long the heater/preconditioning ran
-- before the charger started (nav preconditioning on the way; its battery energy is NOT separable today:
-- [Needs Schema/Field Addition: HvacPower]). Sessions that never clear have t_clear NULL and show their whole length as preheat.
-- Min data: 1 cold-start session; bands need 5+.
WITH pw AS (
  SELECT p.ts, p.name AS series, p.num AS kw,
         (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='PackVoltage' AND x.ts<=p.ts AND x.ts>=p.ts-300 ORDER BY x.ts DESC LIMIT 1) AS v_pack, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='BatteryHeaterOn' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS heater,
         (SELECT x.txt FROM samples x WHERE x.vin=:vin AND x.name='DetailedChargeState' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS dcs, (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='OutsideTemp' AND x.ts<=p.ts ORDER BY x.ts DESC LIMIT 1) AS t_out
  FROM samples p
  WHERE p.vin=:vin AND p.name IN ('DCChargingPower','ACChargingPower') AND p.num > 0 AND p.ts BETWEEN :t_from AND :t_to
), g1 AS (
  SELECT *, CASE WHEN ts - LAG(ts) OVER (PARTITION BY series ORDER BY ts) > 3600 THEN 1 ELSE 0 END AS brk FROM pw
), g2 AS (
  SELECT *, SUM(brk) OVER (PARTITION BY series ORDER BY ts) AS sess FROM g1
), s AS (
  SELECT series, sess, MIN(ts) AS t_start, MAX(ts) AS t_end, AVG(t_out) AS t_out,
         MIN(CASE WHEN COALESCE(v_pack, 0) >= 200 AND COALESCE(heater, 0) <> 1 AND COALESCE(dcs, '') NOT LIKE '%Starting' THEN ts END) AS t_clear
  FROM g2 GROUP BY series, sess
)
SELECT datetime(t_start,'unixepoch') AS start_utc,
       CASE series WHEN 'DCChargingPower' THEN 'DC' ELSE 'AC' END AS kind,
       ROUND(t_out, 1) AS avg_outside_c, CASE WHEN t_out IS NULL THEN '9 unknown' WHEN t_out < -15 THEN '1 < -15C' WHEN t_out < -5 THEN '2 -15..-5C' WHEN t_out < 5 THEN '3 -5..5C' WHEN t_out < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
       ROUND((COALESCE(t_clear, t_end) - t_start) / 60.0, 1) AS preheat_minutes,
       CASE WHEN t_clear IS NULL THEN 'never_cleared' ELSE 'cleared' END AS state,
       ROUND((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= COALESCE(s.t_clear, s.t_end) ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= s.t_start ORDER BY x.ts DESC LIMIT 1), 3) AS counter_in_kwh_during_preheat,
       ROUND((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=COALESCE(s.t_clear, s.t_end) ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=s.t_start ORDER BY x.ts DESC LIMIT 1), 3) AS stored_kwh_during_preheat,
       ROUND(((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= COALESCE(s.t_clear, s.t_end) ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name = CASE s.series WHEN 'DCChargingPower' THEN 'DCChargingEnergyIn' ELSE 'ACChargingEnergyIn' END AND x.ts <= s.t_start ORDER BY x.ts DESC LIMIT 1)) - ((SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=COALESCE(s.t_clear, s.t_end) ORDER BY x.ts DESC LIMIT 1) - (SELECT x.num FROM samples x WHERE x.vin=:vin AND x.name='EnergyRemaining' AND x.ts<=s.t_start ORDER BY x.ts DESC LIMIT 1)), 3) AS tax_kwh,
       (SELECT ROUND((s.t_start - MIN(h.ts)) / 60.0, 1) FROM samples h
         WHERE h.vin=:vin AND h.name IN ('BatteryHeaterOn','PreconditioningEnabled') AND h.num = 1
           AND h.ts BETWEEN s.t_start - 7200 AND s.t_start) AS heater_lead_min
FROM s
ORDER BY t_start;
