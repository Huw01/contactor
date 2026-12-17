-- queries.sql — Ops / Cost / Anomaly insights for Contactor's SQLite raw store (READ-ONLY, zero-wake).
-- Schema: engine/src/store.rs SCHEMA_SQL
--   samples(vin, ts, name, num, txt, lat, lon, resend)  PK(vin,ts,name); ts = Fleet Telemetry CreatedAt (unix s); resend = IsResend
--   events(id, vin, ts, kind, body)   kind = metadata.txtype: 'connectivity' | 'errors' | 'alerts'; body = JSON (Python json.dumps layout)
--   state(vin, body)   per-VIN JSON: gear, trip/park/charge {id,start,...}, last_snapshot, charge_state
--   meta(k, v)         'follow:<path>' = log byte offset
-- There is NO received-at column and NO CreatedAt column: ts IS CreatedAt. Resend LATENCY is therefore not computable
--   [Needs Schema/Field Addition: samples.recv_ts]. Outbox backlog is not computable
--   [Needs Schema/Field Addition: outbox table (ARCHITECTURE.md F4)].
-- Claim labels: measured = read from code / run on the temp DB; inferred = follows from it; guess = tunable prior.
-- TLC voltage bands used everywhere (HvContactorPrecharge.tla, BusBand): num < 200 Collapsed/open bus | 200 <= num < 330 Ramping | num >= 330 Nominal.
--   Live code only knows < 200 (domain.rs MIN_PACK_VOLTAGE_V). The 330 line is a Contactor-layer guess until BMSState (field 160) is streamed.
-- Each query starts at a "-- ==== ID | title | status" marker so verify.py can split and run them one by one.
-- Tunable priors are the numbers in the first CTE of each query (all guess).

-- ==== S1a | Monthly Fleet Telemetry signal bill vs the $10 credit (month-end projection) | Ready Today
-- Gate: counts every stored signal row, split live vs IsResend; projects the open month linearly. $/signal is a guess (1 USD per 150,000, pitot README).
WITH p AS (SELECT 1.0/150000.0 AS usd_per_signal, 10.0 AS credit_usd, CAST(strftime('%s','now') AS INTEGER) AS now_ts),
m AS (
  SELECT strftime('%Y-%m', ts, 'unixepoch', 'localtime') AS month,
         COUNT(*) AS signals, COALESCE(SUM(resend),0) AS resend_signals, COUNT(DISTINCT ts) AS frames
  FROM samples GROUP BY 1),
x AS (
  SELECT m.*, p.usd_per_signal, p.credit_usd,
         (p.now_ts - CAST(strftime('%s', m.month || '-01 00:00:00', 'utc') AS INTEGER)) / 86400.0 AS elapsed_days,
         CAST(strftime('%d', date(m.month || '-01', '+1 month', '-1 day')) AS INTEGER) AS days_in_month,
         (m.month = strftime('%Y-%m', p.now_ts, 'unixepoch', 'localtime')) AS is_open_month
  FROM m, p)
SELECT month, signals, resend_signals, frames,
       ROUND(signals * usd_per_signal, 3) AS est_usd_so_far,
       CASE WHEN is_open_month AND elapsed_days >= 0.5 THEN CAST(signals * days_in_month / elapsed_days AS INTEGER) ELSE signals END AS projected_signals,
       ROUND(100.0 * (CASE WHEN is_open_month AND elapsed_days >= 0.5 THEN signals * days_in_month / elapsed_days ELSE signals END) * usd_per_signal / credit_usd, 2) AS projected_pct_of_credit,
       CASE WHEN (CASE WHEN is_open_month AND elapsed_days >= 0.5 THEN signals * days_in_month / elapsed_days ELSE signals END) * usd_per_signal >= 0.8 * credit_usd THEN 'RED'
            WHEN (CASE WHEN is_open_month AND elapsed_days >= 0.5 THEN signals * days_in_month / elapsed_days ELSE signals END) * usd_per_signal >= 0.5 * credit_usd THEN 'AMBER'
            ELSE 'OK' END AS budget_flag
FROM x ORDER BY month DESC;

-- ==== S1b | Which fields cost the most (last 14 days) and what to throttle | Ready Today
-- Gate: none (volume only). Fields above 15% of volume are the first candidates for minimum_delta / longer interval_seconds in vehicle-fields.json.
WITH p AS (SELECT 1.0/150000.0 AS usd_per_signal, 14 AS days, CAST(strftime('%s','now') AS INTEGER) AS now_ts),
t AS (SELECT COUNT(*) AS total FROM samples, p WHERE ts > p.now_ts - p.days*86400)
SELECT s.name, COUNT(*) AS signals, COALESCE(SUM(s.resend),0) AS resend_signals,
       ROUND(100.0 * COUNT(*) / MAX(t.total,1), 1) AS pct_of_volume,
       ROUND(COUNT(*) * 30.0 / p.days * p.usd_per_signal, 3) AS est_usd_per_30d,
       CASE WHEN 100.0 * COUNT(*) / MAX(t.total,1) >= 15 THEN 'THROTTLE_CANDIDATE' ELSE '' END AS hint
FROM samples s, p, t
WHERE s.ts > p.now_ts - p.days*86400
GROUP BY s.name ORDER BY signals DESC LIMIT 15;

-- ==== S1c | Link sessions per local day by interface: CONNECTED -> DISCONNECTED (zero-length blips and short wakes) | Ready Today
-- Gate: events.kind='connectivity' only; ts is CreatedAt (integer seconds, selftest.rs). A CONNECTED with no later DISCONNECTED is an open session.
-- Short = under 120 s (guess). Blip = 5 s or less (fixture line 7/8: CONNECTED+DISCONNECTED at the same second with empty NetworkInterface).
WITH ev AS (
  SELECT id, vin, ts, json_extract(body,'$.Status') AS st, COALESCE(json_extract(body,'$.NetworkInterface'),'') AS ni
  FROM events WHERE kind='connectivity' AND json_valid(body)),
nx AS (
  SELECT vin, ts, st, ni,
         LEAD(st) OVER (PARTITION BY vin ORDER BY ts, id) AS next_st,
         LEAD(ts) OVER (PARTITION BY vin ORDER BY ts, id) AS next_ts
  FROM ev),
ses AS (
  SELECT vin, ts AS t0, ni, CASE WHEN next_st = 'DISCONNECTED' THEN next_ts END AS t1
  FROM nx WHERE st = 'CONNECTED')
SELECT date(t0,'unixepoch','localtime') AS day, CASE WHEN ni='' THEN '(blank)' ELSE ni END AS interface,
       COUNT(*) AS sessions,
       SUM(t1 IS NULL) AS open_or_unpaired,
       SUM(t1 IS NOT NULL AND t1 - t0 <= 5) AS blips_le_5s,
       SUM(t1 IS NOT NULL AND t1 - t0 > 5 AND t1 - t0 < 120) AS short_lt_120s,
       ROUND(AVG(t1 - t0), 0) AS avg_s, MAX(t1 - t0) AS max_s,
       ROUND(SUM(COALESCE(t1 - t0, 0)) / 60.0, 1) AS connected_min
FROM ses GROUP BY 1, 2 ORDER BY 1 DESC, 2;

-- ==== S1d | Car-side wake audit: open-bus first frame after a silent gap, what the wake was for, and the $0.02 it would cost if it were ours | Ready Today
-- Gate (TLC): a wake = first live frame after >= 30 min silence whose first PackVoltage within 120 s is < 200 V (Collapsed bus, e.g. e.g. 60.46 V -> 359.59 V).
-- purpose: drive (Gear D/R in window) | charge (Charging state) | precondition (PreconditioningEnabled=1) | idle_short_wake (none of those).
-- Contactor makes no Fleet REST calls (the engine calls Open-Meteo only), so wakes_ours = 0 measured; these are car-initiated wakes.
-- [Needs Schema/Field Addition: events kind='api_call' ledger] to split future command/wake REST calls from car-side wakes.
WITH p AS (SELECT 1800 AS gap_s, 120 AS first_v_s, 1200 AS purpose_s, 0.02 AS usd_per_wake),
f AS (SELECT DISTINCT vin, ts FROM samples WHERE resend = 0),
g AS (SELECT f.vin, f.ts,
             CASE WHEN LAG(f.ts) OVER (PARTITION BY f.vin ORDER BY f.ts) IS NULL
                    OR f.ts - LAG(f.ts) OVER (PARTITION BY f.vin ORDER BY f.ts) >= p.gap_s THEN 1 ELSE 0 END AS is_start
      FROM f, p),
a AS (SELECT vin, ts, SUM(is_start) OVER (PARTITION BY vin ORDER BY ts) AS grp FROM g),
aw AS (SELECT vin, grp, MIN(ts) AS t0, MAX(ts) AS t1, COUNT(*) AS frames FROM a GROUP BY vin, grp),
w AS (
  SELECT aw.*,
    (SELECT num FROM samples s WHERE s.vin = aw.vin AND s.name = 'PackVoltage' AND s.ts BETWEEN aw.t0 AND aw.t0 + p.first_v_s ORDER BY s.ts LIMIT 1) AS first_v,
    (SELECT MIN(s.ts) FROM samples s WHERE s.vin = aw.vin AND s.name = 'PackVoltage' AND s.num >= 330 AND s.ts BETWEEN aw.t0 AND aw.t0 + p.purpose_s) AS nominal_ts,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name = 'Gear' AND s.txt IN ('D','R','ShiftStateD','ShiftStateR') AND s.ts BETWEEN aw.t0 AND aw.t1) AS drove,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name IN ('DetailedChargeState','ChargeState') AND s.txt LIKE '%Charging%' AND s.ts BETWEEN aw.t0 AND aw.t1) AS charged,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name = 'PreconditioningEnabled' AND s.num = 1 AND s.ts BETWEEN aw.t0 AND aw.t1) AS preheated
  FROM aw, p)
SELECT date(t0,'unixepoch','localtime') AS day, datetime(t0,'unixepoch','localtime') AS wake_local,
       ROUND(first_v, 2) AS first_pack_v, (nominal_ts - t0) AS s_to_nominal, (t1 - t0) AS awake_s, frames,
       CASE WHEN drove THEN 'drive' WHEN charged THEN 'charge' WHEN preheated THEN 'precondition' ELSE 'idle_short_wake' END AS purpose,
       CASE WHEN NOT drove AND NOT charged AND NOT preheated THEN p.usd_per_wake ELSE 0 END AS if_ours_usd
FROM w, p
WHERE first_v IS NOT NULL AND first_v < 200
ORDER BY t0 DESC LIMIT 100;

-- ==== S1e | Wake-tax roll-up per local day (feeds the monthly summary) | Ready Today
-- Same gate as S1d, aggregated. wakes_ours is hard 0 (no REST client in contactor); idle_short_wakes are the ones to explain (sentry, phone key, app polling, OTA).
WITH p AS (SELECT 1800 AS gap_s, 120 AS first_v_s, 1200 AS purpose_s),
f AS (SELECT DISTINCT vin, ts FROM samples WHERE resend = 0),
g AS (SELECT f.vin, f.ts,
             CASE WHEN LAG(f.ts) OVER (PARTITION BY f.vin ORDER BY f.ts) IS NULL
                    OR f.ts - LAG(f.ts) OVER (PARTITION BY f.vin ORDER BY f.ts) >= p.gap_s THEN 1 ELSE 0 END AS is_start
      FROM f, p),
a AS (SELECT vin, ts, SUM(is_start) OVER (PARTITION BY vin ORDER BY ts) AS grp FROM g),
aw AS (SELECT vin, grp, MIN(ts) AS t0, MAX(ts) AS t1 FROM a GROUP BY vin, grp),
w AS (
  SELECT aw.*,
    (SELECT num FROM samples s WHERE s.vin = aw.vin AND s.name = 'PackVoltage' AND s.ts BETWEEN aw.t0 AND aw.t0 + p.first_v_s ORDER BY s.ts LIMIT 1) AS first_v,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name = 'Gear' AND s.txt IN ('D','R','ShiftStateD','ShiftStateR') AND s.ts BETWEEN aw.t0 AND aw.t1) AS drove,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name IN ('DetailedChargeState','ChargeState') AND s.txt LIKE '%Charging%' AND s.ts BETWEEN aw.t0 AND aw.t1) AS charged,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = aw.vin AND s.name = 'PreconditioningEnabled' AND s.num = 1 AND s.ts BETWEEN aw.t0 AND aw.t1) AS preheated
  FROM aw, p)
SELECT date(t0,'unixepoch','localtime') AS day, COUNT(*) AS car_wakes, 0 AS wakes_ours,
       SUM(NOT drove AND NOT charged AND NOT preheated) AS idle_short_wakes,
       ROUND(SUM(t1 - t0) / 60.0, 1) AS awake_min
FROM w WHERE first_v IS NOT NULL AND first_v < 200
GROUP BY 1 ORDER BY 1 DESC;

-- ==== S2a | PackVoltage band histogram per day (Collapsed < 200 / Ramping 200-330 / Nominal >= 330) | Ready Today
-- Gate (TLC bands). ramp_frames are the readings live engine.rs would treat as a CLOSED bus (>= 200 V) but TLC (HvContactorPrecharge) proves are unsafe: live_leak_frames.
WITH b AS (
  SELECT date(ts,'unixepoch','localtime') AS day, num, resend FROM samples WHERE name = 'PackVoltage' AND num IS NOT NULL)
SELECT day, COUNT(*) AS readings,
       SUM(num < 200) AS open_bus_lt200,
       SUM(num >= 200 AND num < 330) AS ramp_200_330,
       SUM(num >= 330) AS nominal_ge330,
       SUM(num >= 200 AND num < 330) AS live_leak_frames,
       SUM(resend) AS resend_readings,
       ROUND(MIN(num), 2) AS min_v, ROUND(MAX(num), 2) AS max_v
FROM b GROUP BY day ORDER BY day DESC LIMIT 30;

-- ==== S2b | Precharge ramp events: open -> (ramp) -> nominal, with duration, ramp frames and verdict | Ready Today
-- Gate (TLC): a closing = first reading >= 330 after a reading < 330. Ramp start = last reading < 200 before it. Ramp frames only count while |PackCurrent| < 20 A
-- (latest PackCurrent in the 10 s before the frame; precharge draws ~0 A; a 200-330 V reading under load is LFP voltage sag, not precharge, inferred). ramp_s is bounded by the PackVoltage streaming interval (v_interval_s).
-- SLOW if ramp_s > 30 s (guess). UNOBSERVED if the bus jumped open -> nominal between two samples (sampling too coarse to see the ramp; normal for slow intervals).
WITH p AS (SELECT 30 AS slow_s, 20.0 AS load_a),
v AS (
  SELECT vin, ts, num, resend,
         LAG(num) OVER w AS prev_num, LAG(ts) OVER w AS prev_ts
  FROM samples WHERE name = 'PackVoltage' AND num IS NOT NULL
  WINDOW w AS (PARTITION BY vin ORDER BY ts)),
c AS (
  SELECT v.*, 
    (SELECT MAX(s.ts) FROM samples s WHERE s.vin = v.vin AND s.name = 'PackVoltage' AND s.ts < v.ts AND s.num < 200) AS open_ts
  FROM v WHERE num >= 330 AND prev_num IS NOT NULL AND prev_num < 330)
SELECT datetime(c.ts,'unixepoch','localtime') AS closed_local, ROUND(c.prev_num, 2) AS prev_v, ROUND(c.num, 2) AS nominal_v,
       c.ts - c.open_ts AS ramp_s, c.ts - c.prev_ts AS v_interval_s,
       (SELECT COUNT(*) FROM samples s WHERE s.vin = c.vin AND s.name = 'PackVoltage' AND s.ts > COALESCE(c.open_ts, 0) AND s.ts < c.ts AND s.num >= 200 AND s.num < 330
          AND ABS(COALESCE((SELECT i.num FROM samples i WHERE i.vin = s.vin AND i.name = 'PackCurrent' AND i.ts BETWEEN s.ts - 10 AND s.ts ORDER BY i.ts DESC LIMIT 1), 0)) < p.load_a) AS ramp_frames,
       c.resend AS from_resend_frame,
       CASE WHEN c.open_ts IS NULL THEN 'NO_OPEN_BEFORE'
            WHEN c.ts - c.open_ts > p.slow_s THEN 'SLOW'
            WHEN c.prev_num < 200 THEN 'UNOBSERVED_RAMP'
            ELSE 'OBSERVED_OK' END AS verdict
FROM c, p ORDER BY c.ts DESC LIMIT 100;

-- ==== S2c | Stuck / aborted precharge: 200-330 V at ~0 A that never reaches 330 V | Ready Today
-- Gate (TLC): Ramping frame (200 <= V < 330, |I| < 20 A) whose NEXT PackVoltage reading is < 200 V or > 10 min later while still < 330 V.
-- Candidate for contactor fault, pre-charge resistor/time-out, or a wake aborted by the car (inferred).
WITH p AS (SELECT 600 AS stale_s, 20.0 AS load_a),
v AS (
  SELECT vin, ts, num,
         LEAD(num) OVER w AS next_num, LEAD(ts) OVER w AS next_ts
  FROM samples WHERE name = 'PackVoltage' AND num IS NOT NULL
  WINDOW w AS (PARTITION BY vin ORDER BY ts))
SELECT datetime(v.ts,'unixepoch','localtime') AS ramp_local, ROUND(v.num, 2) AS ramp_v,
       ROUND(v.next_num, 2) AS next_v, v.next_ts - v.ts AS next_after_s,
       CASE WHEN v.next_num IS NULL THEN 'NO_NEXT_READING' WHEN v.next_num < 200 THEN 'FELL_BACK_TO_OPEN' ELSE 'STALLED_IN_RAMP' END AS verdict
FROM v, p
WHERE v.num >= 200 AND v.num < 330
  AND ABS(COALESCE((SELECT i.num FROM samples i WHERE i.vin = v.vin AND i.name = 'PackCurrent' AND i.ts BETWEEN v.ts - 10 AND v.ts ORDER BY i.ts DESC LIMIT 1), 0)) < p.load_a
  AND (v.next_num IS NULL OR v.next_num < 200 OR (v.next_num < 330 AND v.next_ts - v.ts > p.stale_s))
ORDER BY v.ts DESC LIMIT 100;

-- ==== S2d | Impossible-state frames: open bus (< 200 V) while moving or charging | Ready Today
-- Gate (TLC ContactorMatchesPhase / NoStaleContactorVoltage): Collapsed bus cannot coexist with VehicleSpeed > 1 or Charging power > 0. Uses the latest value within 30 s / 60 s.
-- Either a bad frame, stale latched speed/power (the latching the pitot layer warns about), or a real contactor event. Triage by resend flag.
WITH p AS (SELECT 30 AS speed_s, 60 AS chg_s)
SELECT datetime(v.ts,'unixepoch','localtime') AS at_local, ROUND(v.num, 2) AS pack_v, v.resend,
       (SELECT s.num FROM samples s WHERE s.vin = v.vin AND s.name = 'VehicleSpeed' AND s.ts BETWEEN v.ts - p.speed_s AND v.ts ORDER BY s.ts DESC LIMIT 1) AS speed_mph,
       (SELECT MAX(s.num) FROM samples s WHERE s.vin = v.vin AND s.name IN ('DCChargingPower','ACChargingPower') AND s.ts BETWEEN v.ts - p.chg_s AND v.ts) AS charge_kw,
       CASE WHEN (SELECT s.num FROM samples s WHERE s.vin = v.vin AND s.name = 'VehicleSpeed' AND s.ts BETWEEN v.ts - p.speed_s AND v.ts ORDER BY s.ts DESC LIMIT 1) > 1 THEN 'OPEN_BUS_WHILE_MOVING' ELSE 'OPEN_BUS_WHILE_CHARGING' END AS verdict
FROM samples v, p
WHERE v.name = 'PackVoltage' AND v.num < 200
  AND (  COALESCE((SELECT s.num FROM samples s WHERE s.vin = v.vin AND s.name = 'VehicleSpeed' AND s.ts BETWEEN v.ts - p.speed_s AND v.ts ORDER BY s.ts DESC LIMIT 1), 0) > 1
      OR COALESCE((SELECT MAX(s.num) FROM samples s WHERE s.vin = v.vin AND s.name IN ('DCChargingPower','ACChargingPower') AND s.ts BETWEEN v.ts - p.chg_s AND v.ts), 0) > 0)
ORDER BY v.ts DESC LIMIT 100;

-- ==== S2e | BMSState fault / weld flags | Needs Field Addition
-- [Needs Schema/Field Addition: BMSState] (Fleet Telemetry field 160, not in the 47 configured fields; ~$0.07/mo guess per ARCHITECTURE.md).
-- Returns 0 rows today (measured: the name does not exist). Value strings are inferred from the proto enum; LIKE keeps it tolerant of the prefix.
-- Gate: a Fault/Weld BMSState overrides any voltage reading (HvVerdict: (Weld|Fault, _) -> Fault).
SELECT datetime(ts,'unixepoch','localtime') AS at_local, txt AS bms_state,
       (SELECT s.num FROM samples s WHERE s.vin = b.vin AND s.name = 'PackVoltage' AND s.ts <= b.ts ORDER BY s.ts DESC LIMIT 1) AS last_pack_v
FROM samples b WHERE b.name = 'BMSState' AND (b.txt LIKE '%Fault%' OR b.txt LIKE '%Weld%')
ORDER BY ts DESC LIMIT 100;

-- ==== S3a | Link quality per local day by interface, with open sessions | Ready Today
-- Same gate as S1c; additionally the fraction of the day the link was up per interface (connected_min / 1440).
WITH ev AS (
  SELECT id, vin, ts, json_extract(body,'$.Status') AS st, COALESCE(json_extract(body,'$.NetworkInterface'),'') AS ni
  FROM events WHERE kind='connectivity' AND json_valid(body)),
nx AS (
  SELECT vin, ts, st, ni, LEAD(st) OVER (PARTITION BY vin ORDER BY ts, id) AS next_st, LEAD(ts) OVER (PARTITION BY vin ORDER BY ts, id) AS next_ts FROM ev),
ses AS (SELECT vin, ts AS t0, ni, CASE WHEN next_st='DISCONNECTED' THEN next_ts END AS t1 FROM nx WHERE st='CONNECTED')
SELECT date(t0,'unixepoch','localtime') AS day,
       SUM(ni='cellular') AS cellular_sessions, SUM(ni='wifi') AS wifi_sessions, SUM(ni NOT IN ('cellular','wifi')) AS other_or_blank,
       ROUND(SUM(CASE WHEN ni='cellular' THEN COALESCE(t1-t0,0) ELSE 0 END)/60.0,1) AS cellular_min,
       ROUND(SUM(CASE WHEN ni='wifi' THEN COALESCE(t1-t0,0) ELSE 0 END)/60.0,1) AS wifi_min,
       ROUND(100.0*SUM(COALESCE(t1-t0,0))/86400.0,2) AS pct_day_connected
FROM ses GROUP BY 1 ORDER BY 1 DESC LIMIT 30;

-- ==== S3b | Disconnect hotspots: where the link drops (Place grid) and on which interface | Ready Today
-- Gate: each DISCONNECTED is placed at the last Location sample within 15 min before it (never an old latched fix). place_id uses the exact engine format
-- place_id is 'loc-%.3f_%.3f' (domain.rs place_id), the same id contactor serve puts on Location nodes. Interface = the interface of the CONNECTED that opened the session (blank on DISCONNECTED rows).
-- Need >= 3 drops per cell before reading anything into it (guess).
WITH ev AS (
  SELECT id, vin, ts, json_extract(body,'$.Status') AS st, COALESCE(json_extract(body,'$.NetworkInterface'),'') AS ni
  FROM events WHERE kind='connectivity' AND json_valid(body)),
nx AS (
  SELECT vin, ts, st, ni, LAG(st) OVER (PARTITION BY vin ORDER BY ts, id) AS prev_st, LAG(ni) OVER (PARTITION BY vin ORDER BY ts, id) AS prev_ni FROM ev),
d AS (SELECT vin, ts, CASE WHEN ni <> '' THEN ni WHEN prev_st='CONNECTED' THEN prev_ni ELSE '' END AS ni FROM nx WHERE st='DISCONNECTED'),
loc AS (
  SELECT d.vin, d.ts, d.ni,
         (SELECT s.lat FROM samples s WHERE s.vin=d.vin AND s.name='Location' AND s.ts BETWEEN d.ts-900 AND d.ts ORDER BY s.ts DESC LIMIT 1) AS lat,
         (SELECT s.lon FROM samples s WHERE s.vin=d.vin AND s.name='Location' AND s.ts BETWEEN d.ts-900 AND d.ts ORDER BY s.ts DESC LIMIT 1) AS lon
  FROM d)
SELECT 'loc-' || printf('%.3f', lat) || '_' || printf('%.3f', lon) AS place_id,
       COUNT(*) AS drops, SUM(ni='cellular') AS on_cellular, SUM(ni='wifi') AS on_wifi, SUM(ni NOT IN ('cellular','wifi')) AS on_blank,
       datetime(MAX(ts),'unixepoch','localtime') AS last_drop_local,
       CASE WHEN COUNT(*) >= 3 THEN 'HOTSPOT' ELSE 'watch' END AS verdict
FROM loc WHERE lat IS NOT NULL GROUP BY 1 ORDER BY drops DESC LIMIT 25;

-- ==== S3c | CreatedAt gap detector: silent holes vs sleep vs recovered-by-resend | Ready Today
-- Gate (TLC): gaps measured on LIVE frames (resend=0). sleep = latest PackVoltage before the gap < 200 V (Collapsed bus, car asleep: expected silence).
-- recovered = IsResend rows with CreatedAt inside the gap cover >= 80% of it. partial_overflow_suspect = a DISCONNECTED inside the gap but resend covers < 80% (buffer overflow proxy).
-- silent_hole = bus was Nominal (>= 330 V) at gap start, no DISCONNECTED inside, no resends: link looked up but data vanished (logger/consumer outage or Tesla-side loss).
-- Min gap 300 s (guess). Caveat (inferred): Fleet Telemetry sends on change, so a parked static car has natural quiet; the bus gate removes most of it.
WITH p AS (SELECT 300 AS min_gap_s, 0.8 AS cover),
f AS (SELECT DISTINCT vin, ts FROM samples WHERE resend = 0),
gp AS (SELECT vin, LAG(ts) OVER (PARTITION BY vin ORDER BY ts) AS g0, ts AS g1 FROM f),
gaps AS (SELECT gp.vin, g0, g1, g1 - g0 AS len_s FROM gp, p WHERE g0 IS NOT NULL AND g1 - g0 >= p.min_gap_s),
x AS (
  SELECT gaps.*,
    (SELECT num FROM samples s WHERE s.vin = gaps.vin AND s.name = 'PackVoltage' AND s.ts <= gaps.g0 ORDER BY s.ts DESC LIMIT 1) AS bus_v,
    (SELECT COUNT(*) FROM samples s WHERE s.vin = gaps.vin AND s.resend = 1 AND s.ts > gaps.g0 AND s.ts < gaps.g1) AS resend_rows,
    (SELECT MAX(s.ts) - MIN(s.ts) FROM samples s WHERE s.vin = gaps.vin AND s.resend = 1 AND s.ts > gaps.g0 AND s.ts < gaps.g1) AS resend_span_s,
    (SELECT COUNT(*) FROM events e WHERE e.vin = gaps.vin AND e.kind = 'connectivity' AND e.ts BETWEEN gaps.g0 AND gaps.g1 AND json_extract(e.body,'$.Status') = 'DISCONNECTED') AS disconnects
  FROM gaps)
SELECT datetime(g0,'unixepoch','localtime') AS gap_start_local, len_s, ROUND(bus_v, 1) AS bus_v_at_start, disconnects, resend_rows,
       ROUND(COALESCE(resend_span_s, 0) * 1.0 / len_s, 2) AS resend_cover,
       CASE WHEN bus_v IS NOT NULL AND bus_v < 200 THEN 'sleep'
            WHEN COALESCE(resend_span_s, 0) >= p.cover * len_s THEN 'recovered_by_resend'
            WHEN disconnects > 0 AND resend_rows > 0 THEN 'partial_overflow_suspect'
            WHEN disconnects > 0 THEN 'overflow_or_no_buffer'
            WHEN bus_v >= 330 THEN 'silent_hole'
            ELSE 'static_or_unknown' END AS verdict
FROM x, p ORDER BY g0 DESC LIMIT 100;

-- ==== S3d | IsResend bursts: how much of each hour is buffered backfill | Ready Today
-- Gate: resend=1 rows grouped by the hour of their CreatedAt (ts). A burst is >= 200 resend rows in an hour (guess). No arrival time is stored, so latency is unknown
-- [Needs Schema/Field Addition: samples.recv_ts]. dup_ignored cannot be counted either (INSERT OR IGNORE drops dup rows silently, measured store.rs).
SELECT strftime('%Y-%m-%d %H:00', ts, 'unixepoch', 'localtime') AS hour_local,
       COUNT(*) AS resend_rows, COUNT(DISTINCT ts) AS distinct_frames, COUNT(DISTINCT name) AS fields,
       MAX(ts) - MIN(ts) AS span_s,
       CASE WHEN COUNT(*) >= 200 THEN 'BURST' ELSE '' END AS verdict
FROM samples WHERE resend = 1 GROUP BY 1 ORDER BY 1 DESC LIMIT 72;

-- ==== S3e | Open-episode and un-flushed-write proxies from the state table | Ready Today
-- Gate (TLC ValidOpenEpisodes / EpisodeMatchesPhase): Trip and Park may never be open together; a Charge needs an open Park (cold-start fix); a Trip open > 12 h (guess) is stuck.
-- snapshot_overdue: NominalFullPackEnergyKwh frames kept arriving >= 7 h after state.last_snapshot yet last_snapshot did not move: the graph write failed (engine.rs handle():
-- graph error is logged, state saved, snapshot not stamped) = un-flushed graph writes proxy. A true outbox backlog needs [Needs Schema/Field Addition: outbox table].
WITH p AS (SELECT CAST(strftime('%s','now') AS INTEGER) AS now_ts, 12*3600 AS trip_stuck_s, 7*3600 AS snap_s),
s AS (
  SELECT vin,
    json_extract(body,'$.gear') AS gear, json_extract(body,'$.charge_state') AS charge_state,
    json_extract(body,'$.trip.id') AS trip_id, json_extract(body,'$.trip.start') AS trip_start,
    json_extract(body,'$.park.id') AS park_id, json_extract(body,'$.park.start') AS park_start,
    json_extract(body,'$.charge.id') AS charge_id, json_extract(body,'$.charge.start') AS charge_start,
    json_extract(body,'$.last_snapshot') AS last_snapshot
  FROM state WHERE json_valid(body))
SELECT s.vin, s.gear, s.charge_state, s.trip_id IS NOT NULL AS trip_open, s.park_id IS NOT NULL AS park_open, s.charge_id IS NOT NULL AS charge_open,
       CASE WHEN s.trip_start IS NULL THEN NULL ELSE ROUND((p.now_ts - s.trip_start) / 3600.0, 1) END AS trip_age_h,
       CASE WHEN s.park_start IS NULL THEN NULL ELSE ROUND((p.now_ts - s.park_start) / 3600.0, 1) END AS park_age_h,
       ROUND((p.now_ts - s.last_snapshot) / 3600.0, 1) AS snapshot_age_h,
       CASE
         WHEN s.trip_id IS NOT NULL AND s.park_id IS NOT NULL THEN 'ILLEGAL_TRIP_AND_PARK_OPEN'
         WHEN s.charge_id IS NOT NULL AND s.park_id IS NULL THEN 'ORPHAN_CHARGE_NO_PARK'
         WHEN s.trip_id IS NOT NULL AND p.now_ts - s.trip_start > p.trip_stuck_s THEN 'TRIP_STUCK_OPEN'
         WHEN EXISTS (SELECT 1 FROM samples n WHERE n.vin = s.vin AND n.name = 'NominalFullPackEnergyKwh' AND n.ts > s.last_snapshot + p.snap_s) THEN 'SNAPSHOT_OVERDUE_GRAPH_WRITE_SUSPECT'
         ELSE 'OK' END AS verdict
FROM s, p;

-- ==== S3f | Log-follow cursor (cold-start / rotation exposure) | Ready Today
-- Gate: meta 'follow:<path>' stores a bare byte offset (main.rs:126-154, measured). Compare with "stat -f %z <path>" on the Mac mini: offset > size or a far-behind offset
-- after rotation = the F4 FollowCursor{dev,ino,offset} bug (cold-start rotation skips lines). Read-only here; the file check is yours.
SELECT k AS cursor_key, v AS offset_bytes FROM meta WHERE k LIKE 'follow:%';

-- ==== S4a | Firmware timeline from raw Version samples (exact OTA moment, not 6 h snapshot lag) | Ready Today
-- Gate: Version txt first token (same split as engine.rs snapshot: text before the first space). A change = first sample whose token differs from the previous one.
WITH v AS (
  SELECT vin, ts, CASE WHEN instr(txt,' ') > 0 THEN substr(txt, 1, instr(txt,' ') - 1) ELSE txt END AS fw
  FROM samples WHERE name = 'Version' AND txt IS NOT NULL AND txt <> ''),
c AS (SELECT vin, ts, fw, LAG(fw) OVER (PARTITION BY vin ORDER BY ts) AS prev_fw FROM v)
SELECT datetime(ts,'unixepoch','localtime') AS changed_local, prev_fw AS from_version, fw AS to_version, vin
FROM c WHERE prev_fw IS NULL OR prev_fw <> fw ORDER BY ts DESC;

-- ==== S4b | OTA cost / noise A/B: signal volume and car wakes 7 days before vs after each update | Ready Today
-- Gate: same window rule as S1d for wakes (open-bus first frame after >= 30 min silence). Only compares complete 7-day windows (after_days >= 7), otherwise 'incomplete'.
WITH p AS (SELECT 7*86400 AS win_s, CAST(strftime('%s','now') AS INTEGER) AS now_ts),
v AS (
  SELECT vin, ts, CASE WHEN instr(txt,' ') > 0 THEN substr(txt, 1, instr(txt,' ') - 1) ELSE txt END AS fw
  FROM samples WHERE name = 'Version' AND txt IS NOT NULL AND txt <> ''),
c AS (SELECT vin, ts, fw, LAG(fw) OVER (PARTITION BY vin ORDER BY ts) AS prev_fw FROM v),
ch AS (SELECT vin, ts, prev_fw, fw FROM c WHERE prev_fw IS NOT NULL AND prev_fw <> fw)
SELECT datetime(ch.ts,'unixepoch','localtime') AS ota_local, ch.prev_fw AS from_version, ch.fw AS to_version,
  (SELECT COUNT(*) FROM samples s WHERE s.vin = ch.vin AND s.ts >= ch.ts - p.win_s AND s.ts < ch.ts) AS signals_before_7d,
  (SELECT COUNT(*) FROM samples s WHERE s.vin = ch.vin AND s.ts >= ch.ts AND s.ts < ch.ts + p.win_s) AS signals_after_7d,
  (SELECT COUNT(*) FROM samples s WHERE s.vin = ch.vin AND s.name = 'PackVoltage' AND s.num < 200 AND s.ts >= ch.ts - p.win_s AND s.ts < ch.ts) AS open_bus_readings_before,
  (SELECT COUNT(*) FROM samples s WHERE s.vin = ch.vin AND s.name = 'PackVoltage' AND s.num < 200 AND s.ts >= ch.ts AND s.ts < ch.ts + p.win_s) AS open_bus_readings_after,
  CASE WHEN p.now_ts - ch.ts >= p.win_s THEN 'complete' ELSE 'incomplete' END AS window_status
FROM ch, p ORDER BY ch.ts DESC;

-- ==== B1 | MORNING BRIEF 1/4 - live state: SoC, range, cabin and outside temp, HV band, charge, with age | Ready Today
-- Zero wake: reads the latest stored sample per field (val_at semantics). age_min shows how stale each value is; a car asleep keeps its last frame, so read age first.
-- hv_band uses the TLC bands on the latest PackVoltage; rated_range_km = RatedRange (miles) x 1.609344 as in engine.rs.
WITH p AS (SELECT CAST(strftime('%s','now') AS INTEGER) AS now_ts, (SELECT vin FROM samples ORDER BY ts DESC LIMIT 1) AS vin),
names(n) AS (VALUES ('Soc'),('BatteryLevel'),('EnergyRemaining'),('RatedRange'),('InsideTemp'),('OutsideTemp'),('PackVoltage'),('PackCurrent'),
                   ('Gear'),('DetailedChargeState'),('ChargeLimitSoc'),('Odometer'),('Version')),
latest AS (
  SELECT n AS name,
    (SELECT s.num FROM samples s WHERE s.vin = p.vin AND s.name = n ORDER BY s.ts DESC LIMIT 1) AS num,
    (SELECT s.txt FROM samples s WHERE s.vin = p.vin AND s.name = n ORDER BY s.ts DESC LIMIT 1) AS txt,
    (SELECT s.ts  FROM samples s WHERE s.vin = p.vin AND s.name = n ORDER BY s.ts DESC LIMIT 1) AS ts,
    p.now_ts AS now_ts
  FROM names, p)
SELECT name, num, txt, datetime(ts,'unixepoch','localtime') AS at_local, ROUND((now_ts - ts) / 60.0, 0) AS age_min FROM latest
UNION ALL
SELECT 'rated_range_km', ROUND(num * 1.609344, 1), NULL, datetime(ts,'unixepoch','localtime'), ROUND((now_ts - ts) / 60.0, 0) FROM latest WHERE name = 'RatedRange' AND num IS NOT NULL
UNION ALL
SELECT 'hv_band', ROUND(num, 1),
       CASE WHEN num < 200 THEN 'OPEN_BUS (<200V, car asleep/parked)' WHEN num < 330 THEN 'RAMPING (200-330V)' ELSE 'NOMINAL (>=330V)' END,
       datetime(ts,'unixepoch','localtime'), ROUND((now_ts - ts) / 60.0, 0)
FROM latest WHERE name = 'PackVoltage' AND num IS NOT NULL;

-- ==== B2 | MORNING BRIEF 2/4 - overnight passive soak drain (last local 21:00 -> now) | Ready Today
-- Zero wake. Mirrors close_park (engine.rs): drain = EnergyRemaining(start) - EnergyRemaining(now), valid only if no charging and no drive in the window.
-- Why not the graph: ParkSession stays status='open' all night and only gets energy_drain_kwh / phantom_drain_kwh_per_day when you drive away (close_park), so the morning
-- answer must come from SQLite. e0_age_min / e1_age_min show how old the two readings are (telemetry is silent while asleep). Window start 21:00 local is a guess.
WITH p AS (SELECT CAST(strftime('%s','now') AS INTEGER) AS now_ts, '21:00:00' AS from_hhmm, (SELECT vin FROM samples ORDER BY ts DESC LIMIT 1) AS vin),
w AS (
  SELECT p.vin, p.now_ts,
         CAST(strftime('%s', date('now','localtime', CASE WHEN time('now','localtime') >= p.from_hhmm THEN '+0 day' ELSE '-1 day' END) || ' ' || p.from_hhmm, 'utc') AS INTEGER) AS t0
  FROM p),
r AS (
  SELECT w.*,
    (SELECT s.num FROM samples s WHERE s.vin = w.vin AND s.name = 'EnergyRemaining' AND s.ts <= w.t0 ORDER BY s.ts DESC LIMIT 1) AS e0,
    (SELECT s.ts  FROM samples s WHERE s.vin = w.vin AND s.name = 'EnergyRemaining' AND s.ts <= w.t0 ORDER BY s.ts DESC LIMIT 1) AS e0_ts,
    (SELECT s.num FROM samples s WHERE s.vin = w.vin AND s.name = 'EnergyRemaining' AND s.ts <= w.now_ts ORDER BY s.ts DESC LIMIT 1) AS e1,
    (SELECT s.ts  FROM samples s WHERE s.vin = w.vin AND s.name = 'EnergyRemaining' AND s.ts <= w.now_ts ORDER BY s.ts DESC LIMIT 1) AS e1_ts,
    (SELECT s.num FROM samples s WHERE s.vin = w.vin AND s.name = 'Soc' AND s.ts <= w.t0 ORDER BY s.ts DESC LIMIT 1) AS soc0,
    (SELECT s.num FROM samples s WHERE s.vin = w.vin AND s.name = 'Soc' AND s.ts <= w.now_ts ORDER BY s.ts DESC LIMIT 1) AS soc1,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = w.vin AND s.name IN ('DetailedChargeState','ChargeState') AND s.txt LIKE '%Charging%' AND s.ts BETWEEN w.t0 AND w.now_ts) AS charged,
    EXISTS (SELECT 1 FROM samples s WHERE s.vin = w.vin AND s.name = 'Gear' AND s.txt IN ('D','R','ShiftStateD','ShiftStateR') AND s.ts BETWEEN w.t0 AND w.now_ts) AS drove,
    (SELECT AVG(s.num) FROM samples s WHERE s.vin = w.vin AND s.name = 'OutsideTemp' AND s.ts BETWEEN w.t0 AND w.now_ts) AS avg_outside_c,
    (SELECT s.num FROM samples s WHERE s.vin = w.vin AND s.name = 'PackVoltage' AND s.ts <= w.now_ts ORDER BY s.ts DESC LIMIT 1) AS bus_v
  FROM w)
SELECT datetime(t0,'unixepoch','localtime') AS window_start_local, ROUND((now_ts - t0) / 3600.0, 1) AS window_h,
       ROUND(e0, 3) AS kwh_start, ROUND(e1, 3) AS kwh_now, ROUND((now_ts - e0_ts) / 60.0, 0) AS e0_age_min, ROUND((now_ts - e1_ts) / 60.0, 0) AS e1_age_min,
       ROUND(soc0, 1) AS soc_start, ROUND(soc1, 1) AS soc_now,
       ROUND(e0 - e1, 3) AS drain_kwh, ROUND((e0 - e1) / ((now_ts - t0) / 3600.0) * 24.0, 3) AS drain_kwh_per_day_equiv,
       ROUND(avg_outside_c, 1) AS avg_outside_c, charged, drove,
       CASE WHEN e0 IS NULL OR e1 IS NULL THEN 'NO_DATA'
            WHEN charged THEN 'INVALID_CHARGED_IN_WINDOW'
            WHEN drove THEN 'INVALID_DROVE_IN_WINDOW'
            WHEN now_ts - t0 < 3600 THEN 'WINDOW_UNDER_1H'
            WHEN bus_v >= 200 THEN 'BUS_CLOSED_NOW_CAR_AWAKE'
            ELSE 'VALID_PASSIVE_SOAK' END AS verdict
FROM r;

-- ==== B4 | MORNING BRIEF 4/4 - telemetry + HV anomaly sweep (last 24 h), one row per finding | Ready Today
-- Zero wake. Compact versions of S2b/S2c/S2d/S3c/S3d/S3e/S1d plus the cost line; returns a single OK row when nothing fired.
-- Thresholds (all guess): slow ramp 30 s, stall 10 min, resend burst 200 rows, daily signal budget 50% of credit/30 at 1 USD per 150,000 signals.
WITH p AS (SELECT CAST(strftime('%s','now') AS INTEGER) AS now_ts, 86400 AS win_s, (10.0 / 30.0 * 0.5) * 150000.0 AS daily_signal_budget),
a AS (
  SELECT 'WARN' AS sev, 'open_bus_while_moving' AS code, COUNT(*) AS n, 'PackVoltage < 200 V within 30 s of VehicleSpeed > 1' AS detail
  FROM samples v, p WHERE v.name = 'PackVoltage' AND v.num < 200 AND v.ts > p.now_ts - p.win_s
    AND COALESCE((SELECT s.num FROM samples s WHERE s.vin = v.vin AND s.name = 'VehicleSpeed' AND s.ts BETWEEN v.ts - 30 AND v.ts ORDER BY s.ts DESC LIMIT 1), 0) > 1
  GROUP BY 1
  UNION ALL
  SELECT 'WARN', 'ramp_not_reaching_nominal', COUNT(*), '200-330 V frame whose next reading fell back < 200 V or stalled > 10 min'
  FROM (SELECT v.ts, v.num, LEAD(v.num) OVER (PARTITION BY v.vin ORDER BY v.ts) AS nn, LEAD(v.ts) OVER (PARTITION BY v.vin ORDER BY v.ts) AS nt
        FROM samples v WHERE v.name = 'PackVoltage' AND v.num IS NOT NULL) q, p
  WHERE q.ts > p.now_ts - p.win_s AND q.num >= 200 AND q.num < 330 AND (q.nn IS NULL OR q.nn < 200 OR (q.nn < 330 AND q.nt - q.ts > 600))
  GROUP BY 1
  UNION ALL
  SELECT 'WARN', 'resend_burst', COUNT(*), 'IsResend rows with CreatedAt in the last 24 h (buffered backfill after a link loss)'
  FROM samples s, p WHERE s.resend = 1 AND s.ts > p.now_ts - p.win_s
  GROUP BY 1 HAVING COUNT(*) >= 200
  UNION ALL
  SELECT 'WARN', 'link_blips_le_5s', COUNT(*), 'CONNECTED+DISCONNECTED pairs closed within 5 s'
  FROM (SELECT ts, json_extract(body,'$.Status') AS st, LEAD(json_extract(body,'$.Status')) OVER (PARTITION BY vin ORDER BY ts, id) AS nst,
               LEAD(ts) OVER (PARTITION BY vin ORDER BY ts, id) AS nts FROM events WHERE kind = 'connectivity' AND json_valid(body)) e, p
  WHERE e.ts > p.now_ts - p.win_s AND e.st = 'CONNECTED' AND e.nst = 'DISCONNECTED' AND e.nts - e.ts <= 5
  GROUP BY 1
  UNION ALL
  SELECT 'INFO', 'unsupported_field_errors', COUNT(*), 'events kind=errors mentioning unsupported_field (field not accepted by this vehicle)'
  FROM events e, p WHERE e.kind = 'errors' AND e.ts > p.now_ts - p.win_s AND e.body LIKE '%unsupported_field%'
  GROUP BY 1
  UNION ALL
  SELECT CASE WHEN COUNT(*) > p2.daily_signal_budget THEN 'WARN' ELSE 'INFO' END, 'signals_24h', COUNT(*),
         'stored signals in 24 h vs budget ' || CAST(p2.daily_signal_budget AS INTEGER)
  FROM samples s, (SELECT * FROM p) p2 WHERE s.ts > p2.now_ts - p2.win_s
  UNION ALL
  SELECT 'WARN', 'open_episode_state', COUNT(*), 'state table: ' || GROUP_CONCAT(CASE
      WHEN json_extract(body,'$.trip.id') IS NOT NULL AND json_extract(body,'$.park.id') IS NOT NULL THEN 'trip+park both open'
      WHEN json_extract(body,'$.charge.id') IS NOT NULL AND json_extract(body,'$.park.id') IS NULL THEN 'charge without park'
      WHEN json_extract(body,'$.trip.id') IS NOT NULL AND (SELECT now_ts FROM p) - json_extract(body,'$.trip.start') > 43200 THEN 'trip open > 12 h' END)
  FROM state WHERE json_valid(body) AND (
      (json_extract(body,'$.trip.id') IS NOT NULL AND json_extract(body,'$.park.id') IS NOT NULL)
   OR (json_extract(body,'$.charge.id') IS NOT NULL AND json_extract(body,'$.park.id') IS NULL)
   OR (json_extract(body,'$.trip.id') IS NOT NULL AND (SELECT now_ts FROM p) - json_extract(body,'$.trip.start') > 43200))
  GROUP BY 1)
SELECT sev, code, n, detail FROM a
UNION ALL
SELECT 'OK', 'all_clear', 0, 'no HV/telemetry anomaly in the last 24 h' WHERE NOT EXISTS (SELECT 1 FROM a WHERE sev = 'WARN');
