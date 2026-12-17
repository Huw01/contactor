-- =============================================================================
-- Tesla Lab / Insights team 3: Driving behaviour, FSD and regen -- SQLite
-- Source schema: engine/src/store.rs (samples / events / state / meta / weather_cache).
-- Run:   sqlite3 -readonly raw_telemetry.db   (the TEMP setup below never writes the DB file)
--        then   .read queries.sql   after  .parameter set :vin '<your VIN>'
-- Python: con.execute(q, {"vin": VIN}); run the SETUP block once per connection first.
-- Every query is read-only. Labels: measured = read from code/config, inferred = follows from it, guess = prior.
--
-- TLC VALIDITY GATE enforced by every step-level query (view v_step), mirrors MovementKinematics.tla
-- (KinOnlyOnTrip, NoMotionOnOpenBus, KinNeverReverse, KinOnlyMoving) and PitotPhysics.tla (PowerClosedBus):
--   Trip window      = Gear D/R from P ... next P            (v_trip_windows, closed trips only)
--   closed bus       = held PackVoltage >= min_bus_v (200 V)  (PackVoltageReading::classify, domain.rs)
--   forward motion   = held Gear = 'D' (Reverse and Neutral never counted) and held VehicleSpeed known
-- FRESHNESS GATE: PackVoltage / PackCurrent / VehicleSpeed are looked up only inside the trip window [t0, tick], so a value
-- latched from a previous trip or from the parked 60 V bus can never leak into a step (pitot A4: latched input = explicit freshness).
-- NOTE (inferred): VehicleSpeed has minimum_delta 2 / PackCurrent 5 A in vehicle-fields.json, so a quiet
-- signal means "unchanged", not "missing". Integration therefore holds the last value (zero-order hold)
-- up to max_step_s, instead of dropping long steps.
-- =============================================================================

-- ===================================== SETUP =====================================
DROP TABLE IF EXISTS temp.qp;
CREATE TEMP TABLE qp AS SELECT
  -1.0     AS discharge_sign,     -- measured on the first logged drive: PackCurrent < 0 = discharge, > 0 = regen.
  200.0    AS min_bus_v,          -- measured: MIN_PACK_VOLTAGE_V in domain.rs
  1.609344 AS mph_to_kmh,         -- measured: engine.rs MI (VehicleSpeed and Odometer are stored in mph / miles)
  1.0      AS stopped_kmh,        -- guess: MovementKinematics.tla Stopped < 1 km/h
  15.0     AS creep_kmh,          -- this pack's creep floor. City is above it and below highway_kmh
  80.0     AS highway_kmh,        -- guess: MovementKinematics.tla City < 80 <= Highway
  300.0    AS max_step_s,         -- guess: longest gap bridged by zero-order hold
  2000.0   AS mass_kg,            -- guess: physics/pitot/README.md "m ~ 2000 kg + occupants"
  0        AS tz_offset_s,        -- seconds east of UTC for this vehicle. Set it, DST included. 0 leaves civil time in UTC.
  3.0      AS max_abs_grade_pct;  -- guess: regen/KE queries skip hills (GradeEstimatePercent)

DROP VIEW IF EXISTS temp.v_gear;
CREATE TEMP VIEW v_gear AS
SELECT vin, ts, CASE WHEN txt LIKE 'ShiftState%' THEN substr(txt, 11) ELSE txt END AS g
FROM samples WHERE name = 'Gear' AND txt IS NOT NULL;

DROP VIEW IF EXISTS temp.v_gear_ev;
CREATE TEMP VIEW v_gear_ev AS      -- only D/R/P are episode boundaries (Gear::parse accepts N; Neutral is not an episode edge)
SELECT vin, ts, g, (g <> 'P') AS d,
       LAG(g <> 'P') OVER (PARTITION BY vin ORDER BY ts) AS pd
FROM v_gear WHERE g IN ('D', 'R', 'P');

DROP VIEW IF EXISTS temp.v_trip_windows;
CREATE TEMP VIEW v_trip_windows AS -- t1 is NULL while the trip is still open; every query below skips those
SELECT vin, t0, t1 FROM (
  SELECT vin, ts AS t0, d, pd,
         MIN(CASE WHEN d = 0 THEN ts END) OVER (PARTITION BY vin ORDER BY ts ROWS BETWEEN 1 FOLLOWING AND UNBOUNDED FOLLOWING) AS t1
  FROM v_gear_ev)
WHERE d = 1 AND COALESCE(pd, 0) = 0;

DROP VIEW IF EXISTS temp.v_tick;
CREATE TEMP VIEW v_tick AS         -- one tick per moment any driving signal changed, plus the trip start
SELECT w.vin, w.t0, w.t1, k.ts,
       LEAD(k.ts, 1, w.t1) OVER (PARTITION BY w.vin, w.t0 ORDER BY k.ts) AS ts_next
FROM v_trip_windows w
JOIN (SELECT vin, ts FROM samples WHERE name IN ('PackCurrent', 'PackVoltage', 'VehicleSpeed', 'Gear')
      UNION SELECT vin, t0 FROM v_trip_windows) k
  ON k.vin = w.vin AND k.ts >= w.t0 AND k.ts < w.t1;

DROP VIEW IF EXISTS temp.v_step_raw;
CREATE TEMP VIEW v_step_raw AS     -- held (as-of) value of every signal at each tick
SELECT k.vin, k.t0, k.t1, k.ts, k.ts_next,
  MIN(k.ts_next - k.ts, (SELECT max_step_s FROM qp)) AS dt_s,
  (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'PackVoltage'  AND a.ts BETWEEN k.t0 AND k.ts ORDER BY a.ts DESC LIMIT 1) AS v_pack,
  (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'PackCurrent'  AND a.ts BETWEEN k.t0 AND k.ts ORDER BY a.ts DESC LIMIT 1) AS i_pack,
  (SELECT a.num * (SELECT mph_to_kmh FROM qp) FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'VehicleSpeed' AND a.ts BETWEEN k.t0 AND k.ts ORDER BY a.ts DESC LIMIT 1) AS spd_kmh,
  (SELECT CASE WHEN a.txt LIKE 'ShiftState%' THEN substr(a.txt, 11) ELSE a.txt END FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'Gear' AND a.ts <= k.ts ORDER BY a.ts DESC LIMIT 1) AS gear,
  (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'GradeEstimatePercent' AND a.ts <= k.ts ORDER BY a.ts DESC LIMIT 1) AS grade_pct,
  (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'OutsideTemp' AND a.ts <= k.ts ORDER BY a.ts DESC LIMIT 1) AS out_c,
  (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = k.vin AND a.name = 'BatteryHeaterOn' AND a.ts <= k.ts ORDER BY a.ts DESC LIMIT 1) AS heater_on
FROM v_tick k;

DROP VIEW IF EXISTS temp.v_step_lead;
CREATE TEMP VIEW v_step_lead AS
SELECT r.*, LEAD(r.spd_kmh) OVER (PARTITION BY r.vin, r.t0 ORDER BY r.ts) AS spd_next_kmh
FROM v_step_raw r;

DROP VIEW IF EXISTS temp.v_step;   -- THE GATED STEP TABLE. All kinematic / energy insights read only this.
CREATE TEMP VIEW v_step AS
SELECT l.vin, l.t0, l.t1, l.ts, l.dt_s, l.v_pack, l.i_pack, l.spd_kmh, l.spd_next_kmh, l.grade_pct, l.out_c, l.heater_on,
  qp.discharge_sign * l.v_pack * l.i_pack                                   AS p_w,
  qp.discharge_sign * l.v_pack * l.i_pack * l.dt_s / 3600.0                 AS wh,        -- net battery Wh (+ drawn, - regen)
  l.spd_kmh * l.dt_s / 3600.0                                               AS km,
  CASE WHEN l.spd_kmh < qp.stopped_kmh THEN 'Stopped'
       WHEN l.spd_kmh < qp.creep_kmh   THEN 'Creep'
       WHEN l.spd_kmh < qp.highway_kmh THEN 'City' ELSE 'Highway' END       AS band,
  CASE WHEN l.spd_next_kmh IS NULL THEN NULL
       ELSE 0.5 * qp.mass_kg * ((l.spd_next_kmh / 3.6) * (l.spd_next_kmh / 3.6) - (l.spd_kmh / 3.6) * (l.spd_kmh / 3.6)) / 3600.0
  END                                                                       AS ke_wh,     -- signed kinetic energy change over the step
  CASE WHEN ABS(COALESCE(l.grade_pct, 0)) <= qp.max_abs_grade_pct THEN 1 ELSE 0 END AS flat,
  (l.ts - l.t0) / 60.0                                                      AS elapsed_min,
  CAST(strftime('%H', l.ts + qp.tz_offset_s, 'unixepoch') AS INTEGER)       AS local_hour
FROM v_step_lead l CROSS JOIN qp
WHERE l.dt_s > 0
  AND l.v_pack >= qp.min_bus_v          -- GATE: closed bus
  AND l.gear = 'D'                      -- GATE: forward drive (no R, no N, no P)
  AND l.spd_kmh IS NOT NULL
  AND l.i_pack IS NOT NULL;

DROP VIEW IF EXISTS temp.v_fsd_seg;
CREATE TEMP VIEW v_fsd_seg AS      -- segments between MilesSinceReset samples (1-mile resolution, see README)
WITH mt AS (
  SELECT vin, t0, t1, t0 AS ts FROM v_trip_windows WHERE t1 IS NOT NULL
  UNION
  SELECT w.vin, w.t0, w.t1, s.ts FROM v_trip_windows w
  JOIN samples s ON s.vin = w.vin AND s.name = 'MilesSinceReset' AND s.ts > w.t0 AND s.ts <= w.t1
  WHERE w.t1 IS NOT NULL),
mv AS (
  SELECT m.*,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = m.vin AND a.name = 'MilesSinceReset'           AND a.ts <= m.ts ORDER BY a.ts DESC LIMIT 1) AS ms,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = m.vin AND a.name = 'SelfDrivingMilesSinceReset' AND a.ts <= m.ts ORDER BY a.ts DESC LIMIT 1) AS sd
  FROM mt m),
seg AS (
  SELECT vin, t0, ts, LAG(ts) OVER w AS ts_prev, ms - LAG(ms) OVER w AS dms, sd - LAG(sd) OVER w AS dsd
  FROM mv WINDOW w AS (PARTITION BY vin, t0 ORDER BY ts)),
ok AS (
  SELECT * FROM seg
  WHERE ts_prev IS NOT NULL AND dms > 0 AND dsd >= 0 AND dsd <= dms * 1.05),   -- drops counter resets and desync
agg AS (
  SELECT g.vin, g.t0, g.ts_prev, g.ts, g.dms, g.dsd, SUM(st.dt_s) AS gated_s, SUM(st.spd_kmh * st.dt_s) AS spd_dt
  FROM ok g LEFT JOIN v_step st ON st.vin = g.vin AND st.t0 = g.t0 AND st.ts >= g.ts_prev AND st.ts < g.ts
  GROUP BY g.vin, g.t0, g.ts_prev, g.ts, g.dms, g.dsd)
SELECT a.vin, a.t0, a.ts_prev, a.ts, a.dms AS miles, a.dsd AS fsd_miles, a.dsd / a.dms AS fsd_frac,
  CASE WHEN a.dsd / a.dms >= 0.8 THEN 'FSD' WHEN a.dsd / a.dms <= 0.2 THEN 'Manual' ELSE 'Mixed' END AS seg_state,
  a.spd_dt / a.gated_s AS avg_kmh,
  CASE WHEN a.spd_dt / a.gated_s < qp.creep_kmh   THEN 'Creep'
       WHEN a.spd_dt / a.gated_s < qp.highway_kmh THEN 'City' ELSE 'Highway' END AS band,
  CAST(strftime('%H', a.ts + qp.tz_offset_s, 'unixepoch') AS INTEGER) AS local_hour
FROM agg a CROSS JOIN qp
WHERE a.gated_s >= 0.8 * (a.ts - a.ts_prev);   -- GATE: >= 80% of the segment passed the closed-bus + forward-drive gate

-- =================================================================================
-- [C0a] CALIBRATION: PackCurrent sign convention.   Ready Today (needs >= 1 drive)
-- Gate: v_step (Trip + closed bus + D) and speed >= 60 km/h so we are looking at cruise, not regen.
-- =================================================================================
SELECT COUNT(*) AS n_steps,
       ROUND(SUM(i_pack * dt_s) / SUM(dt_s), 2) AS mean_pack_current_a_at_cruise,
       CASE WHEN COUNT(*) = 0 THEN 'no data yet'
            WHEN SUM(i_pack * dt_s) > 0 THEN 'positive = discharge: contradicts the measured convention, check the data'
            ELSE 'negative = discharge: matches the measured convention (discharge_sign = -1)' END AS inferred_convention
FROM v_step WHERE vin = :vin AND spd_kmh >= 60;

-- =================================================================================
-- [C0b] CALIBRATION: does our current x voltage integral match the car's own energy meter?
-- Ready Today. Gate: v_step; coverage column shows how much of the trip passed the gate.
-- ratio near 1.0 = trust I1/I4-I7; far from 1.0 = fix discharge_sign / max_step_s first.
-- =================================================================================
WITH st AS (
  SELECT vin, t0, SUM(wh) AS net_wh, SUM(dt_s) AS gated_s FROM v_step WHERE vin = :vin GROUP BY vin, t0),
t AS (
  SELECT w.vin, w.t0, w.t1, st.net_wh, st.gated_s,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = w.vin AND a.name = 'EnergyRemaining' AND a.ts <= w.t0 ORDER BY a.ts DESC LIMIT 1) AS e0_kwh,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = w.vin AND a.name = 'EnergyRemaining' AND a.ts <= w.t1 ORDER BY a.ts DESC LIMIT 1) AS e1_kwh
  FROM v_trip_windows w LEFT JOIN st ON st.vin = w.vin AND st.t0 = w.t0 WHERE w.vin = :vin AND w.t1 IS NOT NULL)
SELECT datetime(t0 + (SELECT tz_offset_s FROM qp), 'unixepoch') AS local_start,
       ROUND((t1 - t0) / 60.0, 1) AS trip_min,
       ROUND(100.0 * gated_s / (t1 - t0), 1) AS gate_coverage_pct,
       ROUND(net_wh, 0) AS integrated_net_wh,
       ROUND((e0_kwh - e1_kwh) * 1000, 0) AS energy_remaining_delta_wh,
       ROUND(net_wh / ((e0_kwh - e1_kwh) * 1000), 3) AS ratio
FROM t WHERE gated_s IS NOT NULL AND e0_kwh IS NOT NULL AND e1_kwh IS NOT NULL AND e0_kwh > e1_kwh
ORDER BY t0;

-- =================================================================================
-- [I1c] FSD vs Human efficiency, SQLite side, controlled by trip speed band.   Ready Today
-- Hidden insight: FSD-dominant vs human-dominant Wh/km at the same kind of trip (city / highway), from raw samples.
-- Gate: v_step (Trip + closed bus + D); trips need >= 80% gate coverage and >= 1 km; counters must not reset.
-- Class thresholds (guess): FSD >= 80% of miles, Human <= 5%.
-- =================================================================================
WITH trip AS (
  SELECT s.vin, s.t0, MAX(s.t1) AS t1, SUM(s.km) AS km, SUM(s.wh) AS net_wh, SUM(s.dt_s) AS gated_s,
         SUM(CASE WHEN s.p_w < 0 THEN -s.wh ELSE 0 END) AS regen_wh
  FROM v_step s WHERE s.vin = :vin GROUP BY s.vin, s.t0),
cnt AS (
  SELECT trip.*,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = trip.vin AND a.name = 'SelfDrivingMilesSinceReset' AND a.ts <= trip.t0 ORDER BY a.ts DESC LIMIT 1) AS sd0,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = trip.vin AND a.name = 'SelfDrivingMilesSinceReset' AND a.ts <= trip.t1 ORDER BY a.ts DESC LIMIT 1) AS sd1,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = trip.vin AND a.name = 'MilesSinceReset' AND a.ts <= trip.t0 ORDER BY a.ts DESC LIMIT 1) AS ms0,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = trip.vin AND a.name = 'MilesSinceReset' AND a.ts <= trip.t1 ORDER BY a.ts DESC LIMIT 1) AS ms1
  FROM trip),
cls AS (
  SELECT *, (sd1 - sd0) / (ms1 - ms0) AS fsd_share, km / gated_s * 3600.0 AS avg_kmh
  FROM cnt
  WHERE sd0 IS NOT NULL AND sd1 IS NOT NULL AND ms0 IS NOT NULL AND ms1 > ms0 AND sd1 >= sd0   -- reset => excluded
    AND km >= 1.0 AND gated_s >= 0.8 * (t1 - t0))
SELECT CASE WHEN fsd_share >= 0.8 THEN 'FSD' WHEN fsd_share <= 0.05 THEN 'Human' ELSE 'Mixed' END AS drive_class,
       CASE WHEN avg_kmh < 50 THEN 'urban (<50 km/h avg)' WHEN avg_kmh < 80 THEN 'mixed (50-80)' ELSE 'highway (>=80)' END AS trip_speed_band,
       COUNT(*) AS trips, ROUND(SUM(km), 1) AS km,
       ROUND(SUM(net_wh) / SUM(km), 1) AS wh_per_km,
       ROUND(100.0 * SUM(regen_wh) / NULLIF(SUM(CASE WHEN net_wh > 0 THEN net_wh ELSE 0 END) + SUM(regen_wh), 0), 1) AS regen_pct_of_gross
FROM cls
GROUP BY drive_class, trip_speed_band
ORDER BY trip_speed_band, drive_class;

-- =================================================================================
-- [I3a] FSD share heatmap: speed band x time of day.   Ready Today (coarse: counters move in whole-mile steps)
-- Hidden insight: where and when you actually let FSD drive. Distance-weighted: SUM(fsd miles) / SUM(miles).
-- Gate: v_fsd_seg (Trip windows; >= 80% of each segment inside the closed-bus + D gate; counter resets dropped).
-- =================================================================================
SELECT band,
       CASE WHEN local_hour < 5 THEN 'night 00-05' WHEN local_hour < 9 THEN 'morning 05-09' WHEN local_hour < 16 THEN 'day 09-16'
            WHEN local_hour < 20 THEN 'evening 16-20' ELSE 'night 20-24' END AS time_of_day,
       COUNT(*) AS segments, ROUND(SUM(miles), 1) AS miles, ROUND(SUM(fsd_miles), 1) AS fsd_miles,
       ROUND(100.0 * SUM(fsd_miles) / SUM(miles), 1) AS fsd_pct
FROM v_fsd_seg WHERE vin = :vin
GROUP BY band, time_of_day
ORDER BY band, MIN(local_hour);

-- =================================================================================
-- [I3b] FSD -> manual handover detector.   Ready Today (inferred; whole-mile resolution)
-- Hidden insight: where FSD stops and you take over: which speed band, time of day, and how often per 100 km.
-- A handover = a segment classed 'FSD' immediately followed (same trip) by a segment that is not 'FSD'.
-- Finer resolution needs BrakePedal: see [I3c].
-- =================================================================================
WITH s AS (
  SELECT *, LAG(seg_state) OVER (PARTITION BY vin, t0 ORDER BY ts) AS prev_state FROM v_fsd_seg WHERE vin = :vin)
SELECT band AS band_after_handover,
       COUNT(*) AS handovers,
       ROUND(AVG(avg_kmh), 0) AS avg_kmh_after,
       MIN(datetime(ts + (SELECT tz_offset_s FROM qp), 'unixepoch')) AS first_local,
       MAX(datetime(ts + (SELECT tz_offset_s FROM qp), 'unixepoch')) AS last_local,
       ROUND(1.0 * COUNT(*) / NULLIF((SELECT SUM(miles) FROM v_fsd_seg WHERE vin = :vin AND seg_state = 'FSD') * 1.609344 / 100.0, 0), 2) AS handovers_per_100_fsd_km
FROM s WHERE prev_state = 'FSD' AND seg_state <> 'FSD'
GROUP BY band;

-- =================================================================================
-- [I3c] Brake-pedal takeover inside FSD segments.   Needs Field Addition
-- [Needs Schema/Field Addition: BrakePedal]  (Fleet Telemetry field 13, in vehicle_data.proto, not in the 47 configured fields)
-- Runs today but returns 0 rows until BrakePedal is streamed. Brake = 1 inside an FSD segment is a firm takeover.
-- =================================================================================
SELECT g.band, COUNT(*) AS brake_events_in_fsd_segments
FROM v_fsd_seg g
JOIN samples b INDEXED BY samples_name_ts ON b.vin = g.vin AND b.name = 'BrakePedal' AND b.num = 1 AND b.ts > g.ts_prev AND b.ts <= g.ts
WHERE g.vin = :vin AND g.seg_state = 'FSD'
GROUP BY g.band;

-- =================================================================================
-- [I4a] Regen capture ratio per trip.   Ready Today
-- Hidden insight: how much of the energy you spend is handed back, trip by trip (driving style + temperature).
-- regen_wh = integral of the negative part of (sign x PackVoltage x PackCurrent). drive_wh = positive part
-- (includes HVAC and aux: inferred overstatement; [Needs Schema/Field Addition: HvacPower] to subtract it).
-- Gate: v_step (Trip + closed bus >= 200 V + gear D).
-- =================================================================================
SELECT datetime(t0 + (SELECT tz_offset_s FROM qp), 'unixepoch') AS local_start,
       ROUND(SUM(km), 2) AS km,
       ROUND(SUM(CASE WHEN p_w > 0 THEN wh ELSE 0 END), 0) AS drive_wh,
       ROUND(SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END), 0) AS regen_wh,
       ROUND(100.0 * SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) / NULLIF(SUM(CASE WHEN p_w > 0 THEN wh ELSE 0 END), 0), 1) AS regen_capture_pct,
       ROUND(SUM(wh) / NULLIF(SUM(km), 0), 1) AS net_wh_per_km,
       ROUND(AVG(out_c), 1) AS avg_outside_c
FROM v_step WHERE vin = :vin
GROUP BY vin, t0 HAVING SUM(km) >= 1.0
ORDER BY t0;

-- =================================================================================
-- [I5a] Cold-pack regen limitation detector.   Ready Today (pack temp is a proxy: OutsideTemp + minutes into the trip)
-- Hidden insight: in cold weather an LFP pack accepts less regen current; the kinetic energy it refuses ends up in
-- the friction brakes. capture = regen_wh / kinetic energy released while slowing (only decelerating steps, flat road).
-- unrecovered_wh is an UPPER bound: it also contains drag and rolling losses. deficit_vs_best_wh compares each
-- bucket with the best-capturing bucket in your own data (so it works before any summer data exists).
-- [Needs Schema/Field Addition: ModuleTempMin]  (field 31; replaces the OutsideTemp proxy with real pack temp)
-- Gate: v_step (Trip + closed bus + D) + decelerating (ke_wh < 0) + speed >= creep + |grade| <= 3 %.
-- =================================================================================
WITH base AS (
  SELECT *, CASE WHEN out_c IS NULL THEN 'unknown' WHEN out_c < -15 THEN 'a) < -15 C' WHEN out_c < -5 THEN 'b) -15..-5 C'
                 WHEN out_c < 5 THEN 'c) -5..5 C' WHEN out_c < 15 THEN 'd) 5..15 C' ELSE 'e) >= 15 C' END AS temp_band,
            CASE WHEN elapsed_min < 10 THEN '1) 0-10 min' WHEN elapsed_min < 30 THEN '2) 10-30 min' ELSE '3) 30+ min' END AS trip_elapsed
  FROM v_step
  WHERE vin = :vin AND ke_wh < 0 AND flat = 1 AND spd_kmh >= (SELECT creep_kmh FROM qp)),
g AS (
  SELECT temp_band, trip_elapsed, COUNT(DISTINCT t0) AS trips, SUM(dt_s) / 60.0 AS decel_min,
         SUM(-ke_wh) AS ke_wh, SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) AS regen_wh,
         100.0 * SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) / SUM(-ke_wh) AS capture_pct,
         AVG(COALESCE(heater_on, 0)) AS heater_share
  FROM base GROUP BY temp_band, trip_elapsed HAVING SUM(-ke_wh) >= 50.0)
SELECT temp_band, trip_elapsed, trips, ROUND(decel_min, 1) AS decel_min, ROUND(ke_wh, 0) AS ke_released_wh,
       ROUND(regen_wh, 0) AS regen_wh, ROUND(capture_pct, 1) AS capture_pct,
       ROUND(ke_wh - regen_wh, 0) AS unrecovered_wh_upper_bound,
       ROUND(ke_wh * (MAX(capture_pct) OVER () - capture_pct) / 100.0, 0) AS deficit_vs_best_wh,
       ROUND(heater_share, 2) AS battery_heater_share
FROM g ORDER BY temp_band, trip_elapsed;

-- =================================================================================
-- [I5b] Ground truth for regen: the car's own regen counter vs our current x voltage integral.   Needs Field Addition
-- [Needs Schema/Field Addition: LifetimeEnergyGainedRegen]  (Fleet Telemetry field 134, in vehicle_data.proto, not configured)
-- Runs today and returns 0 rows until the field is streamed. ratio ~1 validates [I4a] and [I5a].
-- =================================================================================
WITH st AS (
  SELECT vin, t0, SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) AS our_regen_wh FROM v_step WHERE vin = :vin GROUP BY vin, t0),
t AS (
  SELECT w.vin, w.t0, w.t1, st.our_regen_wh,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = w.vin AND a.name = 'LifetimeEnergyGainedRegen' AND a.ts <= w.t0 ORDER BY a.ts DESC LIMIT 1) AS r0_kwh,
    (SELECT a.num FROM samples a INDEXED BY samples_name_ts WHERE a.vin = w.vin AND a.name = 'LifetimeEnergyGainedRegen' AND a.ts <= w.t1 ORDER BY a.ts DESC LIMIT 1) AS r1_kwh
  FROM v_trip_windows w LEFT JOIN st ON st.vin = w.vin AND st.t0 = w.t0 WHERE w.vin = :vin AND w.t1 IS NOT NULL)
SELECT datetime(t0 + (SELECT tz_offset_s FROM qp), 'unixepoch') AS local_start,
       ROUND(our_regen_wh, 0) AS our_regen_wh, ROUND((r1_kwh - r0_kwh) * 1000, 0) AS car_regen_wh,
       ROUND(our_regen_wh / ((r1_kwh - r0_kwh) * 1000), 3) AS ratio
FROM t WHERE r0_kwh IS NOT NULL AND r1_kwh > r0_kwh AND our_regen_wh IS NOT NULL;

-- =================================================================================
-- [I6a] Speed-band energy and time budget per trip (Creep / City / Highway, plus Stopped-in-D).   Ready Today
-- Hidden insight: which slice of each trip eats your battery: 5 % of the time at Highway can be 40 % of the Wh.
-- Gate: v_step (Trip + closed bus + D). Stopped = gear D at < 1 km/h (red lights): pure HVAC/aux drain, no km, so wh_per_km is NULL there and avg_kw is the number to read.
-- =================================================================================
SELECT datetime(t0 + (SELECT tz_offset_s FROM qp), 'unixepoch') AS local_start, band,
       ROUND(SUM(dt_s) / 60.0, 1) AS minutes,
       ROUND(100.0 * SUM(dt_s) / SUM(SUM(dt_s)) OVER (PARTITION BY vin, t0), 1) AS pct_time,
       ROUND(SUM(km), 2) AS km,
       ROUND(SUM(wh), 0) AS net_wh,
       ROUND(100.0 * SUM(wh) / NULLIF(SUM(SUM(wh)) OVER (PARTITION BY vin, t0), 0), 1) AS pct_energy,
       CASE WHEN band = 'Stopped' THEN NULL ELSE ROUND(SUM(wh) / NULLIF(SUM(km), 0), 1) END AS wh_per_km,
       ROUND(SUM(wh) * 3.6 / NULLIF(SUM(dt_s), 0), 2) AS avg_kw,
       ROUND(SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END), 0) AS regen_wh
FROM v_step WHERE vin = :vin
GROUP BY vin, t0, band
ORDER BY t0, CASE band WHEN 'Stopped' THEN 0 WHEN 'Creep' THEN 1 WHEN 'City' THEN 2 ELSE 3 END;

-- =================================================================================
-- [I6b] Speed-band budget, all trips together.   Ready Today
-- Your personal "what does a km cost at each speed" curve. Same gate as [I6a].
-- =================================================================================
SELECT band, COUNT(DISTINCT t0) AS trips, ROUND(SUM(dt_s) / 3600.0, 2) AS hours, ROUND(SUM(km), 1) AS km,
       ROUND(SUM(wh) / 1000.0, 2) AS net_kwh,
       CASE WHEN band = 'Stopped' THEN NULL ELSE ROUND(SUM(wh) / NULLIF(SUM(km), 0), 1) END AS wh_per_km,
       ROUND(SUM(wh) * 3.6 / NULLIF(SUM(dt_s), 0), 2) AS avg_kw,
       ROUND(SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) / 1000.0, 2) AS regen_kwh
FROM v_step WHERE vin = :vin
GROUP BY band ORDER BY CASE band WHEN 'Stopped' THEN 0 WHEN 'Creep' THEN 1 WHEN 'City' THEN 2 ELSE 3 END;

-- =================================================================================
-- [I7a] Trip smoothness and stop-start penalty index.   Ready Today
-- stops_per_km        : times the car came to rest (Stopped band entered from a moving band) per km
-- kinetic_churn_wh_km : sum of every speed-up (positive KE change) per km: the energy you re-buy after each slow-down
-- idle_pct            : share of trip time sitting in D at < 1 km/h
-- regen_pct_of_churn  : how much of that churn regen hands back (a smooth driver brakes early and keeps this high)
-- Gate: v_step (Trip + closed bus + D) + flat road for churn (|grade| <= 3 %).
-- =================================================================================
WITH m AS (
  SELECT *, LAG(band) OVER (PARTITION BY vin, t0 ORDER BY ts) AS prev_band FROM v_step WHERE vin = :vin)
SELECT datetime(t0 + (SELECT tz_offset_s FROM qp), 'unixepoch') AS local_start,
       ROUND(SUM(km), 2) AS km,
       SUM(CASE WHEN band = 'Stopped' AND prev_band IS NOT NULL AND prev_band <> 'Stopped' THEN 1 ELSE 0 END) AS stops,
       ROUND(SUM(CASE WHEN band = 'Stopped' AND prev_band IS NOT NULL AND prev_band <> 'Stopped' THEN 1 ELSE 0 END) / NULLIF(SUM(km), 0), 2) AS stops_per_km,
       ROUND(SUM(CASE WHEN ke_wh > 0 AND flat = 1 THEN ke_wh ELSE 0 END) / NULLIF(SUM(km), 0), 1) AS kinetic_churn_wh_km,
       ROUND(100.0 * SUM(CASE WHEN band = 'Stopped' THEN dt_s ELSE 0 END) / SUM(dt_s), 1) AS idle_pct,
       ROUND(100.0 * SUM(CASE WHEN p_w < 0 THEN -wh ELSE 0 END) / NULLIF(SUM(CASE WHEN ke_wh > 0 AND flat = 1 THEN ke_wh ELSE 0 END), 0), 1) AS regen_pct_of_churn,
       ROUND(SUM(wh) / NULLIF(SUM(km), 0), 1) AS net_wh_per_km
FROM m GROUP BY vin, t0 HAVING SUM(km) >= 1.0 ORDER BY t0;

-- =================================================================================
-- [I7b] What one stop per km costs you: least-squares slope across trips.   Ready Today (needs >= 5 trips)
-- net_wh_per_km = intercept + slope x stops_per_km.  slope = extra Wh/km for each additional stop per km.
-- Mixes in temperature and speed, so read it as a hint next to [I7a].
-- Gate: v_step (Trip + closed bus + D).
-- =================================================================================
WITH m AS (
  SELECT *, LAG(band) OVER (PARTITION BY vin, t0 ORDER BY ts) AS prev_band FROM v_step WHERE vin = :vin),
t AS (
  SELECT t0, SUM(km) AS km, SUM(wh) / SUM(km) AS y,
         1.0 * SUM(CASE WHEN band = 'Stopped' AND prev_band IS NOT NULL AND prev_band <> 'Stopped' THEN 1 ELSE 0 END) / SUM(km) AS x
  FROM m GROUP BY t0 HAVING SUM(km) >= 1.0),
s AS (SELECT COUNT(*) AS n, SUM(x) AS sx, SUM(y) AS sy, SUM(x * y) AS sxy, SUM(x * x) AS sxx FROM t)
SELECT n,
       ROUND((n * sxy - sx * sy) / NULLIF(n * sxx - sx * sx, 0), 2) AS extra_wh_per_km_per_stop_per_km,
       ROUND((sy - (n * sxy - sx * sy) / NULLIF(n * sxx - sx * sx, 0) * sx) / n, 1) AS wh_per_km_with_no_stops
FROM s WHERE n >= 5;
