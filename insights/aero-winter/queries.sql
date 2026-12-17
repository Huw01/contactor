-- =============================================================================
-- Tesla Lab / Insights team 2: Aerodynamics, Pitot-tube physics and cold-climate winter range
-- SQLite queries over the REAL raw store (engine/src/store.rs SCHEMA_SQL): samples, weather_cache.
-- Read-only: only TEMP tables/views are created. Never wakes the car, never writes the DB file.
-- Run (on the machine that owns raw_telemetry.db; nothing here touches it):
--     sqlite3 -readonly /path/to/raw_telemetry.db < queries.sql
-- Needs SQLite >= 3.38 with math functions (cos, sin, radians, sqrt, atan). Preflight: SELECT cos(0), json_extract('{}','$.a');
--
-- UNITS (measured, engine/src/engine.rs and engine/src/energy.rs): VehicleSpeed is mph (engine multiplies by 1.609344), Odometer is miles,
--   EnergyRemaining kWh, PackVoltage V, PackCurrent A (negative = discharge; param cur_sign), GradeEstimatePercent %,
--   GpsHeading deg, Gear is text 'ShiftStateD' etc (engine strips 'ShiftState'), sample ts is unix seconds UTC.
--
-- TLC VALIDITY GATES enforced on every CdA / drag / Crr row (physics/pitot/README.md):
--   AeroGate = Trip window (Gear P ends it) AND gear in {D,N} AND closed bus (PackVoltage >= closed_min_v)
--              AND speed >= 15 km/h (City/Highway) AND heading FRESH (sampled after the last Creep/Stopped sample, after trip start)
--              AND Open-Meteo obs of THIS UTC hour and THIS 0.1 degree cell (same cache key the engine writes)
--   KinImuReady = GradeEstimatePercent frame newer than the trip start.
--   A single trip-level avg_headwind_kmh is NEVER used here (mutant aero-stale-wx). Wind is rebuilt per tick from weather_cache + GpsHeading.
--
-- HOW IT WORKS: section 1 builds TEMP tables once (a 10 s tick grid inside every Gear-derived trip, each tick joined as-of to the
-- latest frame of each signal). Change a parameter with UPDATE temp.qp SET v=... WHERE k='...' then re-run from section 1.
-- Claim labels: measured = read from code or data, inferred = follows from measured, guess = prior to be fitted.
-- =============================================================================

-- ===== 0. PARAMETERS ========================================================
CREATE TEMP TABLE IF NOT EXISTS qp(k TEXT PRIMARY KEY, v REAL NOT NULL, note TEXT);
INSERT OR IGNORE INTO qp(k,v,note) VALUES
  ('tick_s',10,'time-grid step. VehicleSpeed and PackVoltage interval_seconds are 10; PackCurrent is 5 (measured, config/vehicle-fields.example.json)'),
  ('hold_s',600,'max age of an as-of speed/voltage/current. minimum_delta suppresses unchanged frames, so a steady cruise is SPARSE and a held value stays valid until the next change (guess, risk = link drop inside a trip)'),
  ('closed_min_v',330,'closed-bus floor for these fits. Live ingest treats >= 200 V as closed; 200-330 V is the TLC ramping band. The example config requests BMSState (field 160); this fit still uses 330 V'),
  ('slow_kmh',15,'city floor for this pack. Creep is below it'),
  ('cda_floor_kmh',30,'CdA/Crr fit speed floor (guess, pitot README)'),
  ('hdg_max_age_s',900,'max age of a GpsHeading frame (guess). Heading must ALSO be newer than the last Creep/Stopped sample'),
  ('grade_max_age_s',900,'max age of a GradeEstimatePercent frame (guess). It must also be newer than the trip start (TripImu Ready, imu-carryover)'),
  ('loc_max_age_s',600,'max age of the Location frame that picks the Open-Meteo 0.1 degree cell (guess)'),
  ('a_max_ms2',0.15,'quasi-steady: |dv/dt| limit for Wh/km and steady CdA windows (guess)'),
  ('steady_dv_kmh',3.2,'steady window: max speed spread = one 2 mph VehicleSpeed quantum (measured minimum_delta 2)'),
  ('grade_max_pct',1,'steady/coast window: max |GradeEstimatePercent| (guess)'),
  ('gust_max_kmh',30,'CdA/Crr fits: max Open-Meteo wind_gusts_10m (guess)'),
  ('win_s',60,'steady window length'),
  ('mass_kg',2000,'car + occupants (guess, pitot README)'),
  ('m_eff_k',1.04,'rotational mass factor (guess, pitot README)'),
  ('eta_dt',0.9,'battery-to-wheel efficiency (guess)'),
  ('p_aux_w',350,'clean-row base aux, same watts as engine/src/dash/physics.rs BASE_AUX_W. HVAC On/Precondition/pack-heater watts are estimates (1800/3500/2500) and are excluded by heater_on, not subtracted. The old 500 W value was a flat HVAC+aux guess.'),
  ('cur_sign',-1,'engine sign: PackCurrent < 0 is discharge (energy.rs). Q0b ratio near -1 confirms it; near +1 means this extract is flipped, so set cur_sign to +1'),
  ('crr_default',0.01,'used when RollingResistanceCoefficient has no frame yet (guess)'),
  ('vair_k',0.75,'10 m wind to car-height scale (guess, pitot README 0.7-0.8)'),
  ('cda_prior',0.6,'CdA prior in m2, ONLY for normalization, never fitted from a prior (guess, pitot README)'),
  ('rho_ref',1.2,'reference air density kg/m3 (about 20 C, 1013 hPa)'),
  ('coast_min_kmh',30,'coast-down: lowest speed used'),
  ('coast_p_max_w',3000,'coast-down: max |V*I| (aux load only). The example config requests HvacPower; this gate still uses |V*I| (guess)'),
  ('coast_min_ticks',4,'coast-down: min ticks per run (40 s at 10 s)'),
  ('coast_max_decel',0.8,'coast-down: max natural decel in m/s2. Harder means friction brakes (guess). PedalPosition is in the example config; BrakePedalPos is not. This gate still uses decel'),
  ('pre_win_s',2700,'preheat: look back this far from departure for PreconditioningEnabled=1 (guess)'),
  ('short_km',8,'short trip class upper bound (guess)'),
  ('long_km',25,'long trip class lower bound (guess)'),
  ('min_er_km',10,'trips shorter than this use integrated V*I instead of EnergyRemaining (min_delta 0.2 kWh, measured)');
DROP VIEW IF EXISTS temp.p;
CREATE TEMP VIEW p AS SELECT
  MAX(CASE WHEN k='tick_s' THEN v END) AS tick_s,
  MAX(CASE WHEN k='hold_s' THEN v END) AS hold_s,
  MAX(CASE WHEN k='closed_min_v' THEN v END) AS closed_min_v,
  MAX(CASE WHEN k='slow_kmh' THEN v END) AS slow_kmh,
  MAX(CASE WHEN k='cda_floor_kmh' THEN v END) AS cda_floor_kmh,
  MAX(CASE WHEN k='hdg_max_age_s' THEN v END) AS hdg_max_age_s,
  MAX(CASE WHEN k='grade_max_age_s' THEN v END) AS grade_max_age_s,
  MAX(CASE WHEN k='loc_max_age_s' THEN v END) AS loc_max_age_s,
  MAX(CASE WHEN k='a_max_ms2' THEN v END) AS a_max_ms2,
  MAX(CASE WHEN k='steady_dv_kmh' THEN v END) AS steady_dv_kmh,
  MAX(CASE WHEN k='grade_max_pct' THEN v END) AS grade_max_pct,
  MAX(CASE WHEN k='gust_max_kmh' THEN v END) AS gust_max_kmh,
  MAX(CASE WHEN k='win_s' THEN v END) AS win_s,
  MAX(CASE WHEN k='mass_kg' THEN v END) AS mass_kg,
  MAX(CASE WHEN k='m_eff_k' THEN v END) AS m_eff_k,
  MAX(CASE WHEN k='eta_dt' THEN v END) AS eta_dt,
  MAX(CASE WHEN k='p_aux_w' THEN v END) AS p_aux_w,
  MAX(CASE WHEN k='cur_sign' THEN v END) AS cur_sign,
  MAX(CASE WHEN k='crr_default' THEN v END) AS crr_default,
  MAX(CASE WHEN k='vair_k' THEN v END) AS vair_k,
  MAX(CASE WHEN k='cda_prior' THEN v END) AS cda_prior,
  MAX(CASE WHEN k='rho_ref' THEN v END) AS rho_ref,
  MAX(CASE WHEN k='coast_min_kmh' THEN v END) AS coast_min_kmh,
  MAX(CASE WHEN k='coast_p_max_w' THEN v END) AS coast_p_max_w,
  MAX(CASE WHEN k='coast_min_ticks' THEN v END) AS coast_min_ticks,
  MAX(CASE WHEN k='coast_max_decel' THEN v END) AS coast_max_decel,
  MAX(CASE WHEN k='pre_win_s' THEN v END) AS pre_win_s,
  MAX(CASE WHEN k='short_km' THEN v END) AS short_km,
  MAX(CASE WHEN k='long_km' THEN v END) AS long_km,
  MAX(CASE WHEN k='min_er_km' THEN v END) AS min_er_km
FROM temp.qp;

-- ===== 1. BUILD (re-run after changing qp) =================================
-- 1a. Trips from Gear (P ends a trip). Gear::parse accepts N and the episode machine does not open or close on it, so N stays inside the trip. The raw samples keep it.
DROP TABLE IF EXISTS temp.trip_win;
CREATE TEMP TABLE trip_win AS
WITH e AS (
  SELECT vin, ts, replace(txt,'ShiftState','') AS g FROM samples WHERE name='Gear' AND txt IS NOT NULL),
f AS (
  SELECT vin, ts, g, LAG(g) OVER (PARTITION BY vin ORDER BY ts) AS pg FROM e WHERE g IN ('P','R','N','D'))
SELECT s.vin AS vin, s.ts AS t0,
       (SELECT MIN(x.ts) FROM f x WHERE x.vin=s.vin AND x.ts>s.ts AND x.g='P') AS t1
FROM f s
WHERE s.g IN ('R','N','D') AND (s.pg IS NULL OR s.pg='P')
  AND s.vin=(SELECT vin FROM samples GROUP BY vin ORDER BY COUNT(*) DESC LIMIT 1);
DELETE FROM temp.trip_win WHERE t1 IS NULL;

-- 1b. Tick grid inside each trip.
DROP TABLE IF EXISTS temp.tick;
CREATE TEMP TABLE tick AS
WITH RECURSIVE k(vin,t0,t1,t) AS (
  SELECT vin,t0,t1,t0 FROM temp.trip_win
  UNION ALL
  SELECT vin,t0,t1,t+(SELECT tick_s FROM temp.p) FROM k WHERE t+(SELECT tick_s FROM temp.p) < t1)
SELECT vin, t0, t1, CAST(t AS INTEGER) AS t FROM k;

-- 1c. As-of join of every raw signal to each tick (latest frame at or before the tick, within its max age).
DROP TABLE IF EXISTS temp.tf_raw;
CREATE TEMP TABLE tf_raw AS
SELECT k.vin, k.t0, k.t,
  (SELECT replace(txt,'ShiftState','') FROM samples s WHERE s.vin=k.vin AND s.name='Gear' AND s.ts<=k.t ORDER BY s.ts DESC LIMIT 1) AS gear,
  (SELECT s.num*1.609344 FROM samples s WHERE s.vin=k.vin AND s.name='VehicleSpeed' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hold_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS v_kmh,
  (SELECT s.ts FROM samples s WHERE s.vin=k.vin AND s.name='VehicleSpeed' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hold_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS v_ts,
  (SELECT MAX(s.ts) FROM samples s WHERE s.vin=k.vin AND s.name='VehicleSpeed' AND s.ts<=k.t AND s.ts>=k.t0 AND s.num*1.609344 < (SELECT slow_kmh FROM temp.p)) AS last_slow_ts,
  (SELECT s.num FROM samples s WHERE s.vin=k.vin AND s.name='GpsHeading' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hdg_max_age_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS hdg,
  (SELECT s.ts FROM samples s WHERE s.vin=k.vin AND s.name='GpsHeading' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hdg_max_age_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS hdg_ts,
  (SELECT s.num FROM samples s WHERE s.vin=k.vin AND s.name='PackVoltage' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hold_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS volt,
  (SELECT s.num FROM samples s WHERE s.vin=k.vin AND s.name='PackCurrent' AND s.ts<=k.t AND s.ts>=k.t-(SELECT hold_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS cur,
  (SELECT s.num FROM samples s WHERE s.vin=k.vin AND s.name='GradeEstimatePercent' AND s.ts<=k.t AND s.ts>=k.t-(SELECT grade_max_age_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS grade,
  (SELECT s.ts FROM samples s WHERE s.vin=k.vin AND s.name='GradeEstimatePercent' AND s.ts<=k.t AND s.ts>=k.t-(SELECT grade_max_age_s FROM temp.p) ORDER BY s.ts DESC LIMIT 1) AS grade_ts,
  (SELECT s.lat FROM samples s WHERE s.vin=k.vin AND s.name='Location' AND s.ts<=k.t AND s.ts>=k.t-(SELECT loc_max_age_s FROM temp.p) AND s.lat IS NOT NULL ORDER BY s.ts DESC LIMIT 1) AS lat,
  (SELECT s.lon FROM samples s WHERE s.vin=k.vin AND s.name='Location' AND s.ts<=k.t AND s.ts>=k.t-(SELECT loc_max_age_s FROM temp.p) AND s.lat IS NOT NULL ORDER BY s.ts DESC LIMIT 1) AS lon,
  (SELECT s.txt FROM samples s WHERE s.vin=k.vin AND s.name='HvacPower' AND s.ts<=k.t ORDER BY s.ts DESC LIMIT 1) AS hvac_txt,
  (SELECT s.num FROM samples s WHERE s.vin=k.vin AND s.name='BatteryHeaterOn' AND s.ts<=k.t ORDER BY s.ts DESC LIMIT 1) AS batt_heat
FROM temp.tick k;

-- 1d. Weather: the engine caches one Open-Meteo row per (0.1 degree cell, UTC hour) under obs_id 'OBS-<lat>_<lon>-<hour iso>'.
--     A tick only gets weather when ITS hour and ITS cell are in the cache (the "fresh binding" gate). Otherwise the wx_* columns stay NULL.
DROP TABLE IF EXISTS temp.tf_b;
CREATE TEMP TABLE tf_b AS
SELECT r.*,
  json_extract(wc.body,'$.temp_c') AS wx_temp, json_extract(wc.body,'$.relative_humidity_pct') AS wx_rh,
  json_extract(wc.body,'$.wind_speed_kmh') AS wx_wind, json_extract(wc.body,'$.wind_direction_deg') AS wx_dir,
  json_extract(wc.body,'$.wind_gusts_kmh') AS wx_gust, json_extract(wc.body,'$.precipitation_mm') AS wx_precip,
  json_extract(wc.body,'$.rain_mm') AS wx_rain, json_extract(wc.body,'$.snowfall_cm') AS wx_snow,
  json_extract(wc.body,'$.air_density_kg_m3') AS wx_rho, json_extract(wc.body,'$.weather_code') AS wx_code
FROM temp.tf_raw r
LEFT JOIN weather_cache wc ON wc.obs_id = CASE WHEN r.lat IS NULL OR r.lon IS NULL THEN NULL ELSE
  'OBS-' || printf('%.2f', ROUND(r.lat*10.0)/10.0) || '_' || printf('%.2f', ROUND(r.lon*10.0)/10.0) || '-' ||
  strftime('%Y-%m-%dT%H:00:00+00:00', r.t - (r.t % 3600), 'unixepoch') END;

-- 1e. Gates (TLC predicates) and per-tick physics.
DROP TABLE IF EXISTS temp.tf_c;
CREATE TEMP TABLE tf_c AS
WITH f AS (
  SELECT b.*,
    COALESCE(b.gear IN ('D','N'),0) AS g_gear,
    COALESCE(b.volt >= p.closed_min_v,0) AS g_bus,
    COALESCE(b.v_kmh >= p.slow_kmh,0) AS g_moving,
    COALESCE(b.hdg IS NOT NULL AND b.hdg_ts > b.t0 AND b.hdg_ts > COALESCE(b.last_slow_ts, b.t0) AND b.t-b.hdg_ts <= p.hdg_max_age_s,0) AS g_hdg,
    COALESCE(b.wx_rho IS NOT NULL AND b.wx_wind IS NOT NULL AND b.wx_dir IS NOT NULL,0) AS g_wx,
    COALESCE(b.grade IS NOT NULL AND b.grade_ts >= b.t0 AND b.t-b.grade_ts <= p.grade_max_age_s,0) AS g_imu
  FROM temp.tf_b b, temp.p p)
SELECT f.*,
  (f.g_gear AND f.g_bus AND f.g_moving AND f.g_hdg AND f.g_wx) AS gate_aero,
  f.v_kmh/3.6 AS v_ms,
  CASE WHEN f.g_hdg AND f.g_wx THEN f.wx_wind*COS(RADIANS(f.wx_dir-f.hdg)) END AS head_kmh,
  CASE WHEN f.g_hdg AND f.g_wx THEN ABS(f.wx_wind*SIN(RADIANS(f.wx_dir-f.hdg))) END AS cross_kmh,
  CASE WHEN f.g_bus AND f.cur IS NOT NULL THEN p.cur_sign*f.volt*f.cur END AS p_w
FROM f, temp.p p;

DROP TABLE IF EXISTS temp.tf;
CREATE TEMP TABLE tf AS
SELECT c.*,
  CASE WHEN c.head_kmh IS NOT NULL THEN c.v_ms + p.vair_k*c.head_kmh/3.6 END AS v_air_ms,
  (c.grade/100.0)/SQRT(1.0+(c.grade/100.0)*(c.grade/100.0)) AS sin_phi,
  1.0/SQRT(1.0+(c.grade/100.0)*(c.grade/100.0)) AS cos_phi,
  (LEAD(c.v_ms) OVER w - LAG(c.v_ms) OVER w) / NULLIF(LEAD(c.t) OVER w - LAG(c.t) OVER w, 0) AS a_ms2,
  LAG(c.gear) OVER w AS gear_prev, LEAD(c.gear) OVER w AS gear_next,
  -- heater_on matches dash/util.rs on_txt: Off, *StateOff and unknown are off; NULL HvacPower is off. BatteryHeaterOn num<>0 is on. Last sample at or before the tick is carried forward (HvacPower arrives on change). HVAC watts are estimates and are not subtracted here.
  CASE
    WHEN COALESCE(c.batt_heat, 0) <> 0 THEN 1
    WHEN c.hvac_txt IS NULL OR trim(c.hvac_txt) = '' THEN 0
    WHEN lower(trim(c.hvac_txt)) IN ('off','false','0','none','unknown') THEN 0
    WHEN lower(trim(c.hvac_txt)) LIKE '%stateoff' THEN 0
    WHEN lower(trim(c.hvac_txt)) LIKE '%unknown' THEN 0
    ELSE 1
  END AS heater_on
FROM temp.tf_c c, temp.p p
WINDOW w AS (PARTITION BY c.vin, c.t0 ORDER BY c.t);

-- ===== Q0a. GATE FUNNEL: which TLC gate starves the data? (diagnostic, run first) ======
-- Status Ready Today. Reads: samples, weather_cache. A big drop at 'hdg fresh' or 'wx fresh' tells you what to fix before trusting any fit.
SELECT COUNT(*) AS ticks_in_trips,
  SUM(g_gear) AS gear_D_or_N,
  SUM(g_gear AND g_bus) AS and_closed_bus,
  SUM(g_gear AND g_bus AND g_moving) AS and_moving_15kmh,
  SUM(g_gear AND g_bus AND g_moving AND g_hdg) AS and_heading_fresh,
  SUM(gate_aero) AS and_wx_fresh_AEROGATE,
  SUM(gate_aero AND g_imu) AS and_imu_ready,
  SUM(gate_aero AND g_imu AND p_w IS NOT NULL) AS and_power_known,
  SUM(gate_aero AND g_imu AND p_w IS NOT NULL AND heater_on=0) AS and_heater_off,
  ROUND(100.0*SUM(gate_aero AND g_imu AND p_w IS NOT NULL AND heater_on=0)/NULLIF(COUNT(*),0),1) AS pct_usable
FROM temp.tf;

-- ===== Q0b. PackCurrent SIGN CALIBRATION (run on the first logged drive, then set cur_sign) ====
-- Status Ready Today. Compare integrated V*I with the car's own EnergyRemaining drop per trip. Ratio near -1 => cur_sign=-1 (engine sign, negative discharge). Ratio near +1 => cur_sign=+1.
-- EnergyRemaining has minimum_delta 0.2 kWh, so only trips >= 10 km are meaningful (measured).
SELECT w.t0, datetime(w.t0,'unixepoch') AS start_utc,
  ROUND(((SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t0 ORDER BY s.ts DESC LIMIT 1)
       - (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t1 ORDER BY s.ts DESC LIMIT 1))*1000.0,0) AS er_drop_wh,
  ROUND(SUM(t.volt*t.cur)*(SELECT tick_s FROM temp.p)/3600.0,0) AS raw_v_times_i_wh,
  ROUND(SUM(t.volt*t.cur)*(SELECT tick_s FROM temp.p)/3600.0 / NULLIF((SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t0 ORDER BY s.ts DESC LIMIT 1) - (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t1 ORDER BY s.ts DESC LIMIT 1),0) / 1000.0, 2) AS ratio_vi_over_er,
  ROUND(100.0*COUNT(t.volt*t.cur)/COUNT(*),0) AS pct_ticks_with_closed_bus_power
FROM temp.trip_win w JOIN temp.tf t ON t.vin=w.vin AND t.t0=w.t0 AND t.g_bus=1
GROUP BY w.vin, w.t0 HAVING COUNT(*) >= 30 ORDER BY w.t0;

-- ===== Q3. SPEED-BAND AERO DRAG KNEE + WEATHER-NORMALIZED Wh/km (City vs Highway) ========
-- Insight: how much of each Wh/km is air density, wind, grade and inertia vs everything else (tyres, battery cold). HVAC watts are estimates; heater_on rows are excluded and a band with no clean ticks is 'insufficient clean data' rather than a fit.
-- Reads: samples (VehicleSpeed, PackVoltage, PackCurrent, GradeEstimatePercent, GpsHeading, Location, Gear, HvacPower, BatteryHeaterOn), weather_cache.
-- TLC: AeroGate AND gear=D AND KinImuReady AND power known AND quasi-steady. Aero terms use the CdA PRIOR (cda_prior, guess) only to subtract a known physics term,
-- never to fit CdA. wh_km_normalized = still air at rho_ref, flat road, steady speed. Compare t_band rows at the same speed band to see the true winter penalty.
-- Q3a: per temperature band and speed band
WITH e AS (
  SELECT
    CASE WHEN t.v_kmh < 80 THEN 'City' ELSE 'Highway' END AS band,
    CASE WHEN t.wx_temp IS NULL THEN 'unknown' WHEN t.wx_temp <= -15 THEN '1: <=-15C' WHEN t.wx_temp <= -5 THEN '2: -15..-5C' WHEN t.wx_temp <= 5 THEN '3: -5..5C' WHEN t.wx_temp <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band,
    t.heater_on AS heater_on,
    t.p_w*p.tick_s/3600.0 AS e_wh,
    t.v_ms*p.tick_s/1000.0 AS d_km,
    0.5*t.wx_rho*p.cda_prior*t.v_air_ms*t.v_air_ms*t.v_ms*p.tick_s/3600.0/p.eta_dt AS e_aero_wh,
    0.5*t.wx_rho*p.cda_prior*t.v_ms*t.v_ms*t.v_ms*p.tick_s/3600.0/p.eta_dt AS e_aero_still_wh,
    0.5*p.rho_ref*p.cda_prior*t.v_ms*t.v_ms*t.v_ms*p.tick_s/3600.0/p.eta_dt AS e_aero_ref_wh,
    p.mass_kg*9.80665*t.sin_phi*t.v_ms*p.tick_s/3600.0/p.eta_dt AS e_grade_wh,
    p.mass_kg*p.m_eff_k*t.a_ms2*t.v_ms*p.tick_s/3600.0/p.eta_dt AS e_inert_wh,
    t.wx_rho, t.head_kmh, t.cross_kmh
  FROM temp.tf t, temp.p p
  WHERE t.gate_aero AND t.gear='D' AND t.g_imu AND t.p_w IS NOT NULL AND t.a_ms2 IS NOT NULL AND ABS(t.a_ms2) <= p.a_max_ms2)
SELECT t_band, band,
  SUM(CASE WHEN heater_on=0 THEN 1 ELSE 0 END) AS n_ticks,
  SUM(heater_on) AS n_heater_excluded,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN 1 ELSE 0 END)=0 THEN 'insufficient clean data' ELSE 'ok' END AS reliability,
  ROUND(SUM(CASE WHEN heater_on=0 THEN d_km END),2) AS km,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND(SUM(CASE WHEN heater_on=0 THEN e_wh END)/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS wh_km_raw,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND((SUM(CASE WHEN heater_on=0 THEN e_wh END)-SUM(CASE WHEN heater_on=0 THEN e_grade_wh END)-SUM(CASE WHEN heater_on=0 THEN e_inert_wh END))/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS wh_km_flat_steady,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND((SUM(CASE WHEN heater_on=0 THEN e_wh END)-SUM(CASE WHEN heater_on=0 THEN e_grade_wh END)-SUM(CASE WHEN heater_on=0 THEN e_inert_wh END)-SUM(CASE WHEN heater_on=0 THEN e_aero_wh END)+SUM(CASE WHEN heater_on=0 THEN e_aero_ref_wh END))/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS wh_km_normalized,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND((SUM(CASE WHEN heater_on=0 THEN e_aero_wh END)-SUM(CASE WHEN heater_on=0 THEN e_aero_still_wh END))/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS wind_effect_wh_km,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND((SUM(CASE WHEN heater_on=0 THEN e_aero_still_wh END)-SUM(CASE WHEN heater_on=0 THEN e_aero_ref_wh END))/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS density_effect_wh_km,
  CASE WHEN SUM(CASE WHEN heater_on=0 THEN d_km END)>0 THEN ROUND(SUM(CASE WHEN heater_on=0 THEN e_aero_ref_wh END)/SUM(CASE WHEN heater_on=0 THEN d_km END),1) END AS aero_ref_wh_km,
  ROUND(AVG(CASE WHEN heater_on=0 THEN wx_rho END),4) AS mean_rho, ROUND(AVG(CASE WHEN heater_on=0 THEN head_kmh END),1) AS mean_headwind_kmh, ROUND(AVG(CASE WHEN heater_on=0 THEN cross_kmh END),1) AS mean_crosswind_kmh
FROM e GROUP BY t_band, band ORDER BY t_band, band;

-- Q3b: drag knee, flat-steady Wh/km (base aux p_aux_w removed; HVAC watts are estimates and heater_on rows are excluded) against v_air^2 in 10 km/h bins (dry, low gust only)
WITH e AS (
  SELECT CAST(t.v_kmh/10 AS INTEGER)*10 AS v_bin, t.heater_on AS heater_on,
    t.v_air_ms*t.v_air_ms AS x,
    ((t.p_w-p.p_aux_w)*p.tick_s/3600.0 - p.mass_kg*9.80665*t.sin_phi*t.v_ms*p.tick_s/3600.0/p.eta_dt - p.mass_kg*p.m_eff_k*t.a_ms2*t.v_ms*p.tick_s/3600.0/p.eta_dt) / (t.v_ms*p.tick_s/1000.0) AS y
  FROM temp.tf t, temp.p p
  WHERE t.gate_aero AND t.gear='D' AND t.g_imu AND t.p_w IS NOT NULL AND t.a_ms2 IS NOT NULL AND ABS(t.a_ms2) <= p.a_max_ms2
    AND COALESCE(t.wx_precip,0)=0 AND COALESCE(t.wx_snow,0)=0 AND COALESCE(t.wx_gust,0) <= p.gust_max_kmh)
SELECT v_bin AS v_kmh_bin, COUNT(*) AS n, ROUND(AVG(x),1) AS mean_vair2_m2s2, ROUND(AVG(y),1) AS wh_km_flat_steady, 'ok' AS reliability
FROM e WHERE heater_on=0 GROUP BY v_bin HAVING COUNT(*) >= 5
UNION ALL
SELECT NULL, 0, NULL, NULL, 'insufficient clean data' WHERE (SELECT COUNT(*) FROM e WHERE heater_on=0)=0 AND (SELECT COUNT(*) FROM e)>0
ORDER BY v_kmh_bin;

-- Q3c: two-segment OLS of Wh/km on v_air^2, clean rows only. slope = 0.5*rho*CdA/(3.6*eta) so implied_cda = slope*7.2*eta/rho. HVAC watts are estimates; heater_on rows are excluded, never folded back in. n_clean < 10 is 'insufficient clean data' with a NULL fit.
WITH e AS (
  SELECT CASE WHEN t.v_kmh < 80 THEN 'City' ELSE 'Highway' END AS band, t.heater_on AS heater_on, t.wx_rho AS rho,
    t.v_air_ms*t.v_air_ms AS x,
    ((t.p_w-p.p_aux_w)*p.tick_s/3600.0 - p.mass_kg*9.80665*t.sin_phi*t.v_ms*p.tick_s/3600.0/p.eta_dt - p.mass_kg*p.m_eff_k*t.a_ms2*t.v_ms*p.tick_s/3600.0/p.eta_dt) / (t.v_ms*p.tick_s/1000.0) AS y
  FROM temp.tf t, temp.p p
  WHERE t.gate_aero AND t.gear='D' AND t.g_imu AND t.p_w IS NOT NULL AND t.a_ms2 IS NOT NULL AND ABS(t.a_ms2) <= p.a_max_ms2
    AND COALESCE(t.wx_precip,0)=0 AND COALESCE(t.wx_snow,0)=0 AND COALESCE(t.wx_gust,0) <= p.gust_max_kmh),
s AS (
  SELECT band,
    SUM(CASE WHEN heater_on=0 THEN 1 ELSE 0 END) AS n,
    SUM(heater_on) AS n_heater_excluded,
    SUM(CASE WHEN heater_on=0 THEN x END) AS sx,
    SUM(CASE WHEN heater_on=0 THEN y END) AS sy,
    SUM(CASE WHEN heater_on=0 THEN x*y END) AS sxy,
    SUM(CASE WHEN heater_on=0 THEN x*x END) AS sxx,
    SUM(CASE WHEN heater_on=0 THEN y*y END) AS syy,
    AVG(CASE WHEN heater_on=0 THEN rho END) AS rho,
    MAX(CASE WHEN heater_on=0 THEN x END)-MIN(CASE WHEN heater_on=0 THEN x END) AS x_range
  FROM e GROUP BY band)
SELECT band, n AS n_clean, n_heater_excluded,
  CASE WHEN n>=10 THEN ROUND((n*sxy-sx*sy)/NULLIF(n*sxx-sx*sx,0),4) END AS slope_wh_km_per_m2s2,
  CASE WHEN n>=10 THEN ROUND((sy-(n*sxy-sx*sy)/NULLIF(n*sxx-sx*sx,0)*sx)/n,1) END AS intercept_wh_km_non_aero,
  CASE WHEN n>=10 THEN ROUND((n*sxy-sx*sy)*(n*sxy-sx*sy)/NULLIF((n*sxx-sx*sx)*(n*syy-sy*sy),0),3) END AS r2,
  CASE WHEN n>=10 THEN ROUND((n*sxy-sx*sy)/NULLIF(n*sxx-sx*sx,0)*7.2*(SELECT eta_dt FROM temp.p)/rho,3) END AS implied_cda_m2_if_eta,
  ROUND(x_range,0) AS vair2_range,
  CASE WHEN n<10 THEN 'insufficient clean data' WHEN x_range >= 400 AND n >= 30 THEN 'ok' ELSE 'weak: speed range too narrow or too few ticks' END AS reliability
FROM s;

-- ===== Q5. STEADY-SPEED WINDOW FINDER + GRADE-ADJUSTED CdA / Crr FIT ======================
-- Insight: clean 60 s cruise windows, each with its own CdA, plus a joint (CdA, Crr) least-squares per temperature band. Heater-on rows (HvacPower not Off-equivalent, or BatteryHeaterOn num<>0) are excluded. HVAC watts are estimates. A band with too few clean windows is 'insufficient clean data' and is not fit on the excluded rows.
-- The example config sets PackCurrent minimum_delta to 1 A (about 0.37 kW at 370 V). verify.py still emits 5 A. p_aux_w is the clean-row base aux (BASE_AUX_W), not an HVAC guess.
-- TLC: AeroGate AND gear=D AND KinImuReady AND v >= cda_floor AND quasi-steady AND |grade|<=grade_max AND dry AND gust<=gust_max. >=80 percent of ticks in the window must pass.
-- Force balance: eta*(P-Paux)/v - m g sin(phi) = 0.5*rho*v_air^2*CdA + Crr*m*g*cos(phi).
DROP TABLE IF EXISTS temp.steady_win;
CREATE TEMP TABLE steady_win AS
SELECT x.vin AS vin, x.t0 AS t0, MIN(x.t) AS t_start, MAX(x.t) AS t_end, COUNT(*) AS n,
  AVG(x.v_ms) AS v_ms, AVG(x.wx_rho) AS rho, AVG(x.v_air_ms*x.v_air_ms) AS vair2, AVG(x.sin_phi) AS sin_phi, AVG(x.cos_phi) AS cos_phi,
  AVG(x.grade) AS grade, AVG(x.p_w) AS p_w, AVG(x.wx_temp) AS wx_temp, AVG(x.head_kmh) AS head_kmh, AVG(x.cross_kmh) AS cross_kmh
FROM (SELECT tf.*, (tf.t-tf.t0)/CAST(p.win_s AS INTEGER) AS wi
      FROM temp.tf tf, temp.p p
      WHERE tf.gate_aero AND tf.gear='D' AND tf.g_imu AND tf.p_w IS NOT NULL AND tf.v_kmh >= p.cda_floor_kmh
        AND ABS(tf.a_ms2) <= p.a_max_ms2 AND ABS(tf.grade) <= p.grade_max_pct
        AND COALESCE(tf.wx_precip,0)=0 AND COALESCE(tf.wx_snow,0)=0 AND COALESCE(tf.wx_gust,0) <= p.gust_max_kmh
        AND tf.heater_on=0) x
GROUP BY x.vin, x.t0, x.wi
HAVING COUNT(*) >= (SELECT 0.8*win_s/tick_s FROM temp.p)
   AND (MAX(x.v_kmh)-MIN(x.v_kmh)) <= (SELECT steady_dv_kmh FROM temp.p);

DROP TABLE IF EXISTS temp.steady_xy;
CREATE TEMP TABLE steady_xy AS
SELECT w.*, CASE WHEN w.wx_temp IS NULL THEN 'unknown' WHEN w.wx_temp <= -15 THEN '1: <=-15C' WHEN w.wx_temp <= -5 THEN '2: -15..-5C' WHEN w.wx_temp <= 5 THEN '3: -5..5C' WHEN w.wx_temp <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band,
  COALESCE((SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='RollingResistanceCoefficient' AND s.ts<=w.t_start ORDER BY s.ts DESC LIMIT 1), p.crr_default) AS crr_used,
  p.eta_dt*(w.p_w-p.p_aux_w)/w.v_ms - p.mass_kg*9.80665*w.sin_phi AS y,
  0.5*w.rho*w.vair2 AS x1,
  p.mass_kg*9.80665*w.cos_phi AS x2
FROM temp.steady_win w, temp.p p;

-- Q5a: the windows, cleanest first (lowest |grade|), one CdA estimate each (Crr from the car's own RollingResistanceCoefficient frame, else crr_default)
SELECT datetime(t_start,'unixepoch') AS window_utc, n AS ticks, ROUND(v_ms*3.6,1) AS kmh, ROUND(grade,2) AS grade_pct,
  ROUND(rho,4) AS rho, ROUND(head_kmh,1) AS headwind_kmh, ROUND(cross_kmh,1) AS crosswind_kmh, ROUND(p_w/1000.0,2) AS p_kw,
  t_band, ROUND(crr_used,4) AS crr_used, ROUND((y - crr_used*x2)/x1,3) AS cda_m2_window
FROM temp.steady_xy ORDER BY ABS(grade), t_start LIMIT 200;

-- Q5b: joint 2x2 least squares (CdA, Crr) per temperature band, and ALL, on heater-off windows only. cond < 0.02 or fewer than 6 clean windows => NULL fit and 'insufficient clean data'. Heater ticks are counted and not used.
WITH elig AS (
  SELECT CASE WHEN tf.wx_temp IS NULL THEN 'unknown' WHEN tf.wx_temp <= -15 THEN '1: <=-15C' WHEN tf.wx_temp <= -5 THEN '2: -15..-5C' WHEN tf.wx_temp <= 5 THEN '3: -5..5C' WHEN tf.wx_temp <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band,
         tf.heater_on AS heater_on
  FROM temp.tf tf, temp.p p
  WHERE tf.gate_aero AND tf.gear='D' AND tf.g_imu AND tf.p_w IS NOT NULL AND tf.v_kmh >= p.cda_floor_kmh
    AND tf.a_ms2 IS NOT NULL AND ABS(tf.a_ms2) <= p.a_max_ms2 AND ABS(tf.grade) <= p.grade_max_pct
    AND COALESCE(tf.wx_precip,0)=0 AND COALESCE(tf.wx_snow,0)=0 AND COALESCE(tf.wx_gust,0) <= p.gust_max_kmh),
cnt AS (
  SELECT t_band, SUM(CASE WHEN heater_on=0 THEN 1 ELSE 0 END) AS n_clean_ticks, SUM(heater_on) AS n_heater_ticks FROM elig GROUP BY t_band
  UNION ALL
  SELECT 'ALL', SUM(CASE WHEN heater_on=0 THEN 1 ELSE 0 END), SUM(heater_on) FROM elig),
g AS (
  SELECT t_band, COUNT(*) AS n, SUM(x1*x1) AS a11, SUM(x1*x2) AS a12, SUM(x2*x2) AS a22, SUM(x1*y) AS b1, SUM(x2*y) AS b2 FROM temp.steady_xy GROUP BY t_band
  UNION ALL
  SELECT 'ALL', COUNT(*), SUM(x1*x1), SUM(x1*x2), SUM(x2*x2), SUM(x1*y), SUM(x2*y) FROM temp.steady_xy),
d AS (SELECT *, a11*a22-a12*a12 AS det, (a11*a22-a12*a12)/NULLIF(a11*a22,0) AS cond FROM g)
SELECT c.t_band AS t_band, c.n_clean_ticks AS n_clean_ticks, c.n_heater_ticks AS n_heater_ticks, d.n AS windows, ROUND(d.cond,4) AS conditioning,
  CASE WHEN COALESCE(d.n,0)>=6 AND d.cond>=0.02 THEN ROUND((d.b1*d.a22-d.b2*d.a12)/d.det,3) END AS cda_m2,
  CASE WHEN COALESCE(d.n,0)>=6 AND d.cond>=0.02 THEN ROUND((d.b2*d.a11-d.b1*d.a12)/d.det,5) END AS crr,
  CASE WHEN COALESCE(c.n_clean_ticks,0)=0 OR COALESCE(d.n,0)<6 OR d.cond IS NULL OR d.cond<0.02 THEN 'insufficient clean data' ELSE 'ok' END AS reliability
FROM cnt c LEFT JOIN d ON d.t_band=c.t_band
ORDER BY c.t_band;

-- ===== Q6. NEUTRAL COAST-DOWN WINDOW FINDER + CdA/Crr FIT ============
-- Insight: the cleanest aero test the car allows: Gear=N, no drive power, decel only from drag. Status Ready Today for windows IF samples contain Gear=N.
-- Gear::parse keeps Neutral; the episode machine does not open or close on it. This query reads N from samples. PedalPosition is in the example config; BrakePedalPos is not. This query still uses |V*I| and decel.
-- TLC: AeroGate AND gear=N on this tick and both neighbours AND KinImuReady AND |V*I| <= coast_p_max AND decel in (0, coast_max_decel] AND dry.
-- Balance along the road: m_eff*a = -(0.5*rho*v_air^2*CdA + Crr*m*g*cos(phi)) - m*g*sin(phi).
DROP TABLE IF EXISTS temp.coast_xy;
CREATE TEMP TABLE coast_xy AS
WITH r AS (
  SELECT tf.*, SUM(CASE WHEN tf.gear IS 'N' THEN 0 ELSE 1 END) OVER (PARTITION BY tf.vin, tf.t0 ORDER BY tf.t) AS run FROM temp.tf tf)
SELECT r.vin AS vin, r.t0 AS t0, r.run AS run, r.t AS t, r.v_kmh AS v_kmh, r.a_ms2 AS a_ms2, r.grade AS grade, r.wx_rho AS rho, r.wx_temp AS wx_temp,
  r.head_kmh AS head_kmh, r.p_w AS p_w,
  -p.mass_kg*p.m_eff_k*r.a_ms2 - p.mass_kg*9.80665*r.sin_phi AS y,
  0.5*r.wx_rho*r.v_air_ms*r.v_air_ms AS x1,
  p.mass_kg*9.80665*r.cos_phi AS x2
FROM r, temp.p p
WHERE r.gear='N' AND r.gear_prev='N' AND r.gear_next='N' AND r.gate_aero AND r.g_imu AND r.p_w IS NOT NULL AND ABS(r.p_w) <= p.coast_p_max_w
  AND r.v_kmh >= p.coast_min_kmh AND r.a_ms2 < 0 AND r.a_ms2 >= -p.coast_max_decel AND r.heater_on=0
  AND COALESCE(r.wx_precip,0)=0 AND COALESCE(r.wx_snow,0)=0 AND COALESCE(r.wx_gust,0) <= p.gust_max_kmh;

-- Q6a: coast runs (>= coast_min_ticks, grade swing <= 1 percent), one CdA each with Crr = car value or crr_default
SELECT datetime(MIN(c.t),'unixepoch') AS run_utc, COUNT(*) AS ticks, ROUND(MAX(c.v_kmh),1) AS kmh_start, ROUND(MIN(c.v_kmh),1) AS kmh_end,
  ROUND(AVG(c.a_ms2),3) AS mean_decel_ms2, ROUND(AVG(c.grade),2) AS grade_pct, ROUND(AVG(c.rho),4) AS rho, ROUND(AVG(c.head_kmh),1) AS headwind_kmh,
  ROUND(AVG((c.y - COALESCE((SELECT num FROM samples s WHERE s.vin=c.vin AND s.name='RollingResistanceCoefficient' AND s.ts<=c.t ORDER BY s.ts DESC LIMIT 1),(SELECT crr_default FROM temp.p))*c.x2)/c.x1),3) AS cda_m2_run
FROM temp.coast_xy c
GROUP BY c.vin, c.t0, c.run
HAVING COUNT(*) >= (SELECT coast_min_ticks FROM temp.p) AND MAX(c.grade)-MIN(c.grade) <= 1.0
ORDER BY MIN(c.t);

-- Q6b: pooled joint (CdA, Crr) fit over every tick of qualifying runs, per temperature band and ALL (same conditioning rule as Q5b)
WITH q AS (
  SELECT c.*, CASE WHEN c.wx_temp IS NULL THEN 'unknown' WHEN c.wx_temp <= -15 THEN '1: <=-15C' WHEN c.wx_temp <= -5 THEN '2: -15..-5C' WHEN c.wx_temp <= 5 THEN '3: -5..5C' WHEN c.wx_temp <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band FROM temp.coast_xy c
  WHERE (c.vin,c.t0,c.run) IN (SELECT vin,t0,run FROM temp.coast_xy GROUP BY vin,t0,run HAVING COUNT(*) >= (SELECT coast_min_ticks FROM temp.p) AND MAX(grade)-MIN(grade) <= 1.0)),
g AS (
  SELECT t_band, COUNT(*) AS n, SUM(x1*x1) AS a11, SUM(x1*x2) AS a12, SUM(x2*x2) AS a22, SUM(x1*y) AS b1, SUM(x2*y) AS b2 FROM q GROUP BY t_band
  UNION ALL
  SELECT 'ALL', COUNT(*), SUM(x1*x1), SUM(x1*x2), SUM(x2*x2), SUM(x1*y), SUM(x2*y) FROM q),
d AS (SELECT *, a11*a22-a12*a12 AS det, (a11*a22-a12*a12)/NULLIF(a11*a22,0) AS cond FROM g)
SELECT t_band, n AS ticks, ROUND(cond,4) AS conditioning,
  CASE WHEN n>=6 AND cond>=0.02 THEN ROUND((b1*a22-b2*a12)/det,3) END AS cda_m2,
  CASE WHEN n>=6 AND cond>=0.02 THEN ROUND((b2*a11-b1*a12)/det,5) END AS crr,
  CASE WHEN n>=6 AND cond>=0.02 THEN 'ok' ELSE 'insufficient clean data' END AS reliability
FROM d ORDER BY t_band;

-- ===== Q4. CABIN PREHEAT ROI: plugged vs unplugged vs none, short vs long, per outside-temperature band ==========
-- Insight: does preheating pay once the preheat energy is charged to the trip? Status Ready Today (PreconditioningEnabled is a PROXY for HVAC on, inferred).
-- TLC thermal layer: preheat regime = parked, closed bus, hvac proxy on. Plugged preheat is grid energy (not charged to the battery), unplugged preheat is battery
-- energy (EnergyRemaining drop from preheat start to departure). Trips shorter than min_er_km use integrated V*I because EnergyRemaining minimum_delta is 0.2 kWh.
DROP TABLE IF EXISTS temp.trip_energy;
CREATE TEMP TABLE trip_energy AS
SELECT vin, t0, SUM(p_w)*(SELECT tick_s FROM temp.p)/3600.0 AS wh_int,
  SUM(CASE WHEN t <= t0+600 THEN p_w END)*(SELECT tick_s FROM temp.p)/3600.0 AS first10_wh,
  1.0*COUNT(p_w)/COUNT(*) AS p_cov
FROM temp.tf GROUP BY vin, t0;

DROP TABLE IF EXISTS temp.preheat_trip;
CREATE TEMP TABLE preheat_trip AS
WITH b AS (
  SELECT w.vin AS vin, w.t0 AS t0, w.t1 AS t1,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='Odometer' AND s.ts<=w.t0 ORDER BY s.ts DESC LIMIT 1) AS odo0,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='Odometer' AND s.ts<=w.t1 ORDER BY s.ts DESC LIMIT 1) AS odo1,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t0 ORDER BY s.ts DESC LIMIT 1) AS er0,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='EnergyRemaining' AND s.ts<=w.t1 ORDER BY s.ts DESC LIMIT 1) AS er1,
    (SELECT MIN(s.ts) FROM samples s WHERE s.vin=w.vin AND s.name='PreconditioningEnabled' AND s.num=1 AND s.ts BETWEEN w.t0-(SELECT pre_win_s FROM temp.p) AND w.t0) AS pre_start,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='InsideTemp' AND s.ts<=w.t0 AND s.ts>=w.t0-900 ORDER BY s.ts DESC LIMIT 1) AS ins0,
    (SELECT num FROM samples s WHERE s.vin=w.vin AND s.name='OutsideTemp' AND s.ts<=w.t0 AND s.ts>=w.t0-1800 ORDER BY s.ts DESC LIMIT 1) AS out0
  FROM temp.trip_win w),
c AS (
  SELECT b.*,
    (SELECT replace(replace(txt,'DetailedChargeState',''),'ChargeState','') FROM samples s WHERE s.vin=b.vin AND s.name IN ('DetailedChargeState','ChargeState')
       AND s.ts<=COALESCE(b.pre_start,b.t0) ORDER BY s.ts DESC LIMIT 1) AS plug_state,
    (SELECT num FROM samples s WHERE s.vin=b.vin AND s.name='EnergyRemaining' AND s.ts<=b.pre_start ORDER BY s.ts DESC LIMIT 1) AS er_pre,
    (SELECT MAX(num)-MIN(num) FROM samples s WHERE s.vin=b.vin AND s.name='ACChargingEnergyIn' AND s.ts BETWEEN b.pre_start AND b.t0) AS grid_kwh
  FROM b),
d AS (
  SELECT c.*, (c.odo1-c.odo0)*1.609344 AS dist_km,
    CASE WHEN c.pre_start IS NULL THEN 'none'
         WHEN c.plug_state IS NOT NULL AND c.plug_state <> 'Disconnected' THEN 'plugged_preheat' ELSE 'unplugged_preheat' END AS mode
  FROM c)
SELECT d.vin AS vin, d.t0 AS t0, d.dist_km AS dist_km, d.mode AS mode, d.ins0 AS ins0, d.out0 AS out0,
  CASE WHEN d.out0 IS NULL THEN 'unknown' WHEN d.out0 <= -15 THEN '1: <=-15C' WHEN d.out0 <= -5 THEN '2: -15..-5C' WHEN d.out0 <= 5 THEN '3: -5..5C' WHEN d.out0 <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band,
  CASE WHEN d.dist_km < p.short_km THEN 'short' WHEN d.dist_km >= p.long_km THEN 'long' ELSE 'mid' END AS dist_class,
  CASE WHEN d.dist_km >= p.min_er_km AND d.er0-d.er1 > 0 THEN (d.er0-d.er1)*1000.0 ELSE e.wh_int END AS trip_wh,
  e.first10_wh AS first10_wh,
  CASE WHEN d.mode='unplugged_preheat' AND d.er_pre IS NOT NULL THEN MAX(0,(d.er_pre-d.er0)*1000.0) ELSE 0 END AS pre_batt_wh,
  d.grid_kwh*1000.0 AS grid_wh
FROM d JOIN temp.trip_energy e ON e.vin=d.vin AND e.t0=d.t0, temp.p p
WHERE d.dist_km >= 1.0 AND d.out0 IS NOT NULL;

-- Q4a: groups
SELECT t_band, dist_class, mode, COUNT(*) AS trips, ROUND(AVG(ins0),1) AS cabin_c_at_departure, ROUND(AVG(dist_km),1) AS km,
  ROUND(AVG(trip_wh/dist_km),1) AS trip_wh_km, ROUND(AVG(first10_wh),0) AS first_10min_wh,
  ROUND(AVG(pre_batt_wh),0) AS preheat_battery_wh, ROUND(AVG((trip_wh+pre_batt_wh)/dist_km),1) AS net_wh_km_incl_preheat, ROUND(AVG(grid_wh),0) AS preheat_grid_wh
FROM temp.preheat_trip WHERE trip_wh IS NOT NULL
GROUP BY t_band, dist_class, mode ORDER BY t_band, dist_class, mode;

-- Q4b: the ROI answer per (band, class). Positive saving_* means that preheat mode beats no preheat on net Wh/km (battery view).
WITH g AS (SELECT t_band, dist_class, mode, COUNT(*) AS n, AVG((trip_wh+pre_batt_wh)/dist_km) AS net FROM temp.preheat_trip WHERE trip_wh IS NOT NULL GROUP BY t_band, dist_class, mode)
SELECT t_band, dist_class,
  MAX(CASE WHEN mode='none' THEN n END) AS n_none, ROUND(MAX(CASE WHEN mode='none' THEN net END),1) AS net_wh_km_none,
  MAX(CASE WHEN mode='plugged_preheat' THEN n END) AS n_plugged, ROUND(MAX(CASE WHEN mode='plugged_preheat' THEN net END),1) AS net_wh_km_plugged,
  MAX(CASE WHEN mode='unplugged_preheat' THEN n END) AS n_unplugged, ROUND(MAX(CASE WHEN mode='unplugged_preheat' THEN net END),1) AS net_wh_km_unplugged,
  ROUND(MAX(CASE WHEN mode='none' THEN net END)-MAX(CASE WHEN mode='plugged_preheat' THEN net END),1) AS saving_plugged_wh_km,
  ROUND(MAX(CASE WHEN mode='none' THEN net END)-MAX(CASE WHEN mode='unplugged_preheat' THEN net END),1) AS saving_unplugged_wh_km
FROM g GROUP BY t_band, dist_class ORDER BY t_band, dist_class;

-- ===== Q7. WINTER ROLLING RESISTANCE: does the car's own Crr move with temperature and wet roads? ============
-- Insight: either the car adapts Crr (see n_distinct > 1 and a slope) or it is a constant you must fit yourself with Q5b/Q6b. Status Ready Today
-- (RollingResistanceCoefficient is a configured field, interval 300 s). TpmsPressureFl/Fr/Rl/Rr are in the example config; this query does not read them.
-- TLC: weather uses the same fresh-binding key as the aero gate (hour + 0.1 degree cell of the latest Location). No bus/moving gate: it is the car's own value, not a power sample.
DROP TABLE IF EXISTS temp.crr_obs;
CREATE TEMP TABLE crr_obs AS
WITH c AS (
  SELECT s.vin AS vin, s.ts AS ts, s.num AS crr,
    (SELECT num FROM samples o WHERE o.vin=s.vin AND o.name='OutsideTemp' AND o.ts<=s.ts AND o.ts>=s.ts-1800 ORDER BY o.ts DESC LIMIT 1) AS t_out,
    (SELECT o.lat FROM samples o WHERE o.vin=s.vin AND o.name='Location' AND o.lat IS NOT NULL AND o.ts<=s.ts AND o.ts>=s.ts-3600 ORDER BY o.ts DESC LIMIT 1) AS lat,
    (SELECT o.lon FROM samples o WHERE o.vin=s.vin AND o.name='Location' AND o.lat IS NOT NULL AND o.ts<=s.ts AND o.ts>=s.ts-3600 ORDER BY o.ts DESC LIMIT 1) AS lon
  FROM samples s WHERE s.name='RollingResistanceCoefficient' AND s.num IS NOT NULL
    AND s.vin=(SELECT vin FROM samples GROUP BY vin ORDER BY COUNT(*) DESC LIMIT 1))
SELECT c.*, json_extract(wc.body,'$.precipitation_mm') AS precip, json_extract(wc.body,'$.snowfall_cm') AS snow
FROM c LEFT JOIN weather_cache wc ON wc.obs_id = CASE WHEN c.lat IS NULL OR c.lon IS NULL THEN NULL ELSE
  'OBS-' || printf('%.2f', ROUND(c.lat*10.0)/10.0) || '_' || printf('%.2f', ROUND(c.lon*10.0)/10.0) || '-' ||
  strftime('%Y-%m-%dT%H:00:00+00:00', c.ts - (c.ts % 3600), 'unixepoch') END;

-- Q7a: by temperature band and wet/dry
SELECT CASE WHEN t_out IS NULL THEN 'unknown' WHEN t_out <= -15 THEN '1: <=-15C' WHEN t_out <= -5 THEN '2: -15..-5C' WHEN t_out <= 5 THEN '3: -5..5C' WHEN t_out <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band,
  CASE WHEN precip IS NULL THEN 'wx unknown' WHEN COALESCE(precip,0)>0 OR COALESCE(snow,0)>0 THEN 'wet/snow' ELSE 'dry' END AS surface,
  COUNT(*) AS n, COUNT(DISTINCT crr) AS n_distinct, ROUND(AVG(crr),5) AS crr_mean, ROUND(MIN(crr),5) AS crr_min, ROUND(MAX(crr),5) AS crr_max
FROM temp.crr_obs GROUP BY 1, 2 ORDER BY 1, 2;

-- Q7b: OLS of the car's Crr on outside temperature (Crr change per degree C). NULL when there is no temperature spread.
WITH e AS (SELECT t_out AS x, crr AS y FROM temp.crr_obs WHERE t_out IS NOT NULL),
s AS (SELECT COUNT(*) AS n, SUM(x) AS sx, SUM(y) AS sy, SUM(x*y) AS sxy, SUM(x*x) AS sxx, SUM(y*y) AS syy FROM e)
SELECT n, ROUND((n*sxy-sx*sy)/NULLIF(n*sxx-sx*sx,0),7) AS crr_per_degC,
  ROUND((n*sxy-sx*sy)*(n*sxy-sx*sy)/NULLIF((n*sxx-sx*sx)*(n*syy-sy*sy),0),3) AS r2
FROM s WHERE n >= 10;
