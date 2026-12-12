// queries.cypher — Ops / Cost / Anomaly insights for Contactor's Neo4j graph (READ-ONLY, zero-wake).
// Run through the local Query API (Neo4jSink, /db/neo4j/query/v2) or Neo4j Browser. Neo4j 5 syntax (CALL { WITH .. }, EXISTS { .. }).
// Schema is exactly what engine.rs writes. Nodes: Vehicle{vin,model,factory,hw_version,created_at}, Trip{trip_id}, ParkSession{park_id}, ChargeSession{session_id},
//   BatterySnapshot{snapshot_id, ts}, Place{place_id,name,kind,location,radius_m}, WeatherObservation{obs_id}, FirmwareVersion{version,first_seen_at}.
// Rels: (Vehicle)-[:TOOK_TRIP|PARKED|CHARGED|HAS_BATTERY_SNAPSHOT|ON_FIRMWARE]->, (Trip)-[:STARTED_AT|ENDED_AT]->(Place), (ParkSession|ChargeSession)-[:AT_PLACE]->(Place),
//   (ChargeSession)-[:DURING]->(ParkSession), (x)-[:PRECEDED_BY]->(y) on Trip/ParkSession, (Trip|ParkSession|ChargeSession|BatterySnapshot)-[:EXPERIENCED_WEATHER]->(WeatherObservation),
//   (BatterySnapshot)-[:ON_FIRMWARE]->(FirmwareVersion).
// The graph has NO CreatedAt, NO IsResend, NO connectivity events and NO wake counts: those live only in SQLite (queries.sql). Cypher here covers HV snapshot health,
//   firmware A/B, graph integrity and the morning efficiency brief.
// TLC bands: pack_voltage_v absent + contactors_open=true = Collapsed (<200 V); 200 <= v < 330 = Ramping (live code let this through as 'closed'); >= 330 = Nominal.
// Synthetic nodes (synthetic-* test data) are filtered with coalesce(x.synthetic,false)=false everywhere.
// Each query starts at a "// ==== ID | title | status" marker so verify.py can lint them one by one. Labels: measured / inferred / guess.

// ==== C2a | HV band of every BatterySnapshot by trigger (30 d): how many snapshots were taken on an open or ramping bus | Ready Today
// Gate (TLC SnapshotClosedBus): only >= 330 V snapshots may feed brick spread / capacity trends. RAMP_200_330_LEAK = snapshots live code recorded as closed-bus that the TLC HV layer rejects (measured rule, inferred impact).
MATCH (:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(s:BatterySnapshot)
WHERE coalesce(s.synthetic, false) = false AND s.ts >= datetime() - duration('P30D')
WITH s,
     CASE WHEN s.contactors_open = true THEN 'OPEN_BUS_LT_200V'
          WHEN s.pack_voltage_v IS NULL THEN 'NO_VOLTAGE'
          WHEN s.pack_voltage_v < 330 THEN 'RAMP_200_330_LEAK'
          ELSE 'NOMINAL_GE_330V' END AS band
RETURN s.trigger AS trigger, band, count(s) AS snapshots,
       round(avg(s.brick_v_spread_v), 4) AS avg_brick_spread_v,
       collect(s.snapshot_id)[0..3] AS examples
ORDER BY trigger, band;

// ==== C2b | Snapshots that RECORDED a brick spread on a non-nominal bus (contaminated A/B inputs) | Ready Today
// Gate (TLC): brick_v_spread_v is trustworthy only with pack_voltage_v >= 330. Any row here must be excluded from firmware/health trends (C4c already does).
MATCH (s:BatterySnapshot)
WHERE coalesce(s.synthetic, false) = false AND s.brick_v_spread_v IS NOT NULL
  AND (s.contactors_open = true OR (s.pack_voltage_v IS NOT NULL AND s.pack_voltage_v < 330))
RETURN s.snapshot_id, s.ts, s.trigger, s.contactors_open, s.pack_voltage_v, s.brick_v_spread_v
ORDER BY s.ts DESC LIMIT 50;

// ==== C2c | BMSState fault / weld snapshots | Needs Field Addition
// [Needs Schema/Field Addition: BatterySnapshot.bms_state] (needs BMSState, Fleet Telemetry field 160, streamed AND copied into snapshot props). Returns 0 rows until then.
MATCH (s:BatterySnapshot)
WHERE coalesce(s.synthetic, false) = false AND s.bms_state IN ['BMSStateFault', 'BMSStateWeld']
RETURN s.snapshot_id, s.ts, s.bms_state, s.pack_voltage_v
ORDER BY s.ts DESC LIMIT 50;

// ==== C3a | Enrich the S3b disconnect hotspots with Place and parking context | Ready Today
// Feed the place_id column of S3b as $place_ids (same 'loc-%.3f_%.3f' key, measured domain.rs). Shows whether drops cluster at home / charging spots.
MATCH (p:Place)
WHERE p.place_id IN $place_ids AND coalesce(p.synthetic, false) = false
OPTIONAL MATCH (ps:ParkSession)-[:AT_PLACE]->(p)
OPTIONAL MATCH (cs:ChargeSession)-[:AT_PLACE]->(p)
RETURN p.place_id AS place_id, p.name AS name, p.kind AS kind,
       count(DISTINCT ps) AS park_sessions, count(DISTINCT cs) AS charge_sessions,
       round(sum(DISTINCT ps.duration_min) / 60.0, 1) AS parked_hours
ORDER BY park_sessions DESC;

// ==== C3b | Episodes stuck without Place or Weather binding (weather/GPS outage, deferred-context backlog) | Ready Today
// Gate (TLC EpisodeContextValid): an open episode may be Pending only for WX_RETRY_S (300 s) after GPS appears. Open > 15 min with no Place or no weather = backlog.
MATCH (e)
WHERE (e:Trip OR e:ParkSession OR e:ChargeSession) AND e.status = 'open' AND coalesce(e.synthetic, false) = false
  AND e.started_at < datetime() - duration('PT15M')
WITH e, labels(e)[0] AS kind,
     EXISTS { (e)-[:AT_PLACE|STARTED_AT]->(:Place) } AS has_place,
     EXISTS { (e)-[:EXPERIENCED_WEATHER]->(:WeatherObservation) } AS has_weather
WHERE NOT has_place OR NOT has_weather
RETURN kind, coalesce(e.trip_id, e.park_id, e.session_id) AS id, e.started_at, has_place, has_weather
ORDER BY e.started_at;

// ==== C6a | Open-episode legality and age (TLC ValidOpenEpisodes) | Ready Today
// Gate (TLC): never Trip and ParkSession open together; ChargeSession open only with a ParkSession open; any open Trip older than 12 h (guess) is stuck.
OPTIONAL MATCH (t:Trip {status: 'open'}) WHERE coalesce(t.synthetic, false) = false
WITH collect(t) AS open_trips
OPTIONAL MATCH (p:ParkSession {status: 'open'}) WHERE coalesce(p.synthetic, false) = false
WITH open_trips, collect(p) AS open_parks
OPTIONAL MATCH (c:ChargeSession {status: 'open'}) WHERE coalesce(c.synthetic, false) = false
WITH open_trips, open_parks, collect(c) AS open_charges
RETURN size(open_trips) AS open_trips, size(open_parks) AS open_parks, size(open_charges) AS open_charges,
       size(open_trips) > 0 AND size(open_parks) > 0 AS illegal_trip_and_park,
       size(open_charges) > 0 AND size(open_parks) = 0 AS orphan_charge,
       any(x IN open_trips WHERE x.started_at < datetime() - duration('PT12H')) AS trip_stuck_over_12h;

// ==== C6b | Closed-episode overlaps (a Trip overlapping a ParkSession = lost or late write) | Ready Today
// Gate (TLC EpisodeMatchesPhase): closed Trip and ParkSession intervals must not overlap; ChargeSession may overlap only its ParkSession. 30 d window keeps it cheap.
MATCH (t:Trip), (p:ParkSession)
WHERE t.status = 'closed' AND p.status = 'closed' AND coalesce(t.synthetic, false) = false AND coalesce(p.synthetic, false) = false
  AND t.started_at >= datetime() - duration('P30D') AND p.started_at >= datetime() - duration('P30D')
  AND t.started_at < p.ended_at AND p.started_at < t.ended_at
RETURN t.trip_id, t.started_at, t.ended_at, p.park_id, p.started_at, p.ended_at
ORDER BY t.started_at DESC LIMIT 50;

// ==== C6c | Charge sessions never linked DURING a ParkSession | Ready Today
// Gate (TLC): every ChargeSession has exactly one DURING -> ParkSession (cold-start fix, engine.rs). Older than 10 min and still unlinked = dropped LinkDuring write (un-flushed graph write proxy).
MATCH (c:ChargeSession)
WHERE coalesce(c.synthetic, false) = false AND c.started_at < datetime() - duration('PT10M')
  AND NOT EXISTS { (c)-[:DURING]->(:ParkSession) }
RETURN c.session_id, c.started_at, c.status, c.end_state
ORDER BY c.started_at DESC LIMIT 50;

// ==== C6d | Broken PRECEDED_BY chain (Trip/ParkSession with no predecessor except the very first) | Ready Today
// Gate: put_episode chains every new Trip/ParkSession to the previous one. More than one head = a write was lost or state reset (inferred). Expect exactly 1 row (the oldest).
MATCH (e) WHERE (e:Trip OR e:ParkSession) AND coalesce(e.synthetic, false) = false
  AND NOT EXISTS { (e)-[:PRECEDED_BY]->() }
RETURN labels(e)[0] AS kind, coalesce(e.trip_id, e.park_id) AS id, e.started_at
ORDER BY e.started_at;

// ==== C4a | Firmware timeline: first seen, snapshots, trips and park sessions per OTA window | Ready Today
// Gate: FirmwareVersion.first_seen_at is the first SNAPSHOT that carried the version, so it lags the real install by <= 6 h (inferred). Exact moment: S4a in queries.sql.
// Window = [first_seen_at, next version's first_seen_at). Windows with < 10 closed trips are 'underpowered' (guess).
MATCH (fw:FirmwareVersion) WHERE coalesce(fw.synthetic, false) = false
WITH fw ORDER BY fw.first_seen_at
WITH collect(fw) AS fws
UNWIND range(0, size(fws) - 1) AS i
WITH fws[i] AS fw, fws[i].first_seen_at AS t_from, CASE WHEN i + 1 < size(fws) THEN fws[i + 1].first_seen_at ELSE datetime() END AS t_to
OPTIONAL MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
  WHERE t.status = 'closed' AND coalesce(t.micro, false) = false AND t.started_at >= t_from AND t.started_at < t_to
WITH fw, t_from, t_to, count(t) AS trips, sum(t.distance_km) AS km
OPTIONAL MATCH (s:BatterySnapshot)-[:ON_FIRMWARE]->(fw)
RETURN fw.version AS version, t_from AS from_ts, t_to AS to_ts, trips, round(km, 1) AS km, count(s) AS snapshots,
       CASE WHEN trips < 10 THEN 'underpowered' ELSE 'ok' END AS power;

// ==== C4b | Wh/km per firmware x 5 C temperature band (distance-weighted) | Ready Today
// Gate: temperature is the dominant Wh/km driver (winter), so firmware is only comparable inside the SAME band (inferred). Excludes micro trips, partial starts, dist < 1 km (wh_per_km is null there),
// precipitation and snow. avg_headwind_kmh is NOT used (aero-stale-wx: departure weather reused across the trip; descriptive only, AeroWeatherFresh).
MATCH (fw:FirmwareVersion) WHERE coalesce(fw.synthetic, false) = false
WITH fw ORDER BY fw.first_seen_at
WITH collect(fw) AS fws
UNWIND range(0, size(fws) - 1) AS i
WITH fws[i] AS fw, fws[i].first_seen_at AS t_from, CASE WHEN i + 1 < size(fws) THEN fws[i + 1].first_seen_at ELSE datetime() END AS t_to
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.status = 'closed' AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.energy_used_kwh IS NOT NULL AND t.distance_km >= 1.0 AND t.avg_temp_c IS NOT NULL
  AND coalesce(t.precipitation_mm, 0) = 0 AND coalesce(t.snowfall_cm, 0) = 0
  AND t.started_at >= t_from AND t.started_at < t_to
WITH fw, toInteger(floor(t.avg_temp_c / 5.0)) * 5 AS temp_band_c, count(t) AS trips, sum(t.distance_km) AS km, sum(t.energy_used_kwh) AS kwh
RETURN fw.version AS version, temp_band_c, trips, round(km, 1) AS km, round(kwh * 1000.0 / km, 1) AS wh_per_km,
       CASE WHEN trips < 5 THEN 'underpowered' ELSE 'ok' END AS power
ORDER BY temp_band_c, version;

// ==== C4c | OTA delta: latest firmware vs the one before, per temperature band (Wh/km) | Ready Today
// Same gates as C4b. Negative delta = more efficient after the update. Only bands where BOTH versions have >= 5 trips are returned (guess).
MATCH (fw:FirmwareVersion) WHERE coalesce(fw.synthetic, false) = false
WITH fw ORDER BY fw.first_seen_at
WITH collect(fw) AS fws
UNWIND range(0, size(fws) - 1) AS i
WITH fws[i] AS fw, fws[i].first_seen_at AS t_from, CASE WHEN i + 1 < size(fws) THEN fws[i + 1].first_seen_at ELSE datetime() END AS t_to
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.status = 'closed' AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.energy_used_kwh IS NOT NULL AND t.distance_km >= 1.0 AND t.avg_temp_c IS NOT NULL
  AND coalesce(t.precipitation_mm, 0) = 0 AND coalesce(t.snowfall_cm, 0) = 0
  AND t.started_at >= t_from AND t.started_at < t_to
WITH fw, t_from, toInteger(floor(t.avg_temp_c / 5.0)) * 5 AS temp_band_c, count(t) AS trips, sum(t.distance_km) AS km, sum(t.energy_used_kwh) AS kwh
WHERE trips >= 5
WITH temp_band_c, fw, t_from, trips, kwh * 1000.0 / km AS wh ORDER BY temp_band_c, t_from
WITH temp_band_c, collect({version: fw.version, trips: trips, wh: wh}) AS rows
WHERE size(rows) >= 2
RETURN temp_band_c, rows[-2].version AS before_version, rows[-1].version AS after_version,
       round(rows[-2].wh, 1) AS before_wh_per_km, round(rows[-1].wh, 1) AS after_wh_per_km,
       round(100.0 * (rows[-1].wh / rows[-2].wh - 1.0), 1) AS delta_pct, rows[-2].trips AS before_trips, rows[-1].trips AS after_trips
ORDER BY temp_band_c;

// ==== C4d | Phantom drain per firmware x outside-temperature band (kWh/day, closed passive sessions only) | Ready Today
// Gate (TLC PassiveSoakIsPassive): only ParkSessions with included_charging = false, >= 1 h (phantom_drain_kwh_per_day is null below 1 h, measured), no partial start. Weighted by hours.
MATCH (fw:FirmwareVersion) WHERE coalesce(fw.synthetic, false) = false
WITH fw ORDER BY fw.first_seen_at
WITH collect(fw) AS fws
UNWIND range(0, size(fws) - 1) AS i
WITH fws[i] AS fw, fws[i].first_seen_at AS t_from, CASE WHEN i + 1 < size(fws) THEN fws[i + 1].first_seen_at ELSE datetime() END AS t_to
MATCH (:Vehicle)-[:PARKED]->(p:ParkSession)
WHERE p.status = 'closed' AND p.included_charging = false AND p.energy_drain_kwh IS NOT NULL AND p.phantom_drain_kwh_per_day IS NOT NULL
  AND coalesce(p.partial_start, false) = false AND p.avg_outside_temp_c IS NOT NULL AND p.started_at >= t_from AND p.started_at < t_to
WITH fw, toInteger(floor(p.avg_outside_temp_c / 5.0)) * 5 AS temp_band_c, count(p) AS sessions, sum(p.energy_drain_kwh) AS kwh, sum(p.duration_min) / 60.0 AS hours
RETURN fw.version AS version, temp_band_c, sessions, round(hours, 1) AS hours, round(kwh / hours * 24.0, 3) AS phantom_kwh_per_day,
       CASE WHEN sessions < 5 THEN 'underpowered' ELSE 'ok' END AS power
ORDER BY temp_band_c, version;

// ==== C4e | Brick voltage spread and reported capacity per firmware (rest, nominal bus only) | Ready Today
// Gate (TLC SnapshotClosedBus): pack_voltage_v >= 330 (ramp and open-bus snapshots excluded), |pack_current_a| < 5 A (rest-ish), SoC band 20 % wide because LFP is flat mid-range and
// spread explodes at the ends (inferred). nominal_full_pack_kwh jumps after an OTA would be a BMS recalibration (inferred).
MATCH (s:BatterySnapshot)-[:ON_FIRMWARE]->(fw:FirmwareVersion)
WHERE coalesce(s.synthetic, false) = false AND coalesce(fw.synthetic, false) = false
  AND s.pack_voltage_v >= 330 AND abs(coalesce(s.pack_current_a, 0.0)) < 5.0 AND s.brick_v_spread_v IS NOT NULL AND s.soc IS NOT NULL
RETURN fw.version AS version, toInteger(floor(s.soc / 20.0)) * 20 AS soc_band, count(s) AS snapshots,
       round(avg(s.brick_v_spread_v), 4) AS avg_spread_v, round(max(s.brick_v_spread_v), 4) AS max_spread_v,
       round(avg(s.nominal_full_pack_kwh), 3) AS avg_nominal_full_kwh
ORDER BY soc_band, version;

// ==== C4f | FSD share per firmware (counter-reset-safe) | Ready Today
// Gate: only trips with fsd_counter_reset_suspected = false and total_miles_delta > 0 (engine.rs close_trip). Share = sum(fsd_miles_delta) / sum(total_miles_delta). Can be all 0 if FSD is not enabled (inferred).
MATCH (fw:FirmwareVersion) WHERE coalesce(fw.synthetic, false) = false
WITH fw ORDER BY fw.first_seen_at
WITH collect(fw) AS fws
UNWIND range(0, size(fws) - 1) AS i
WITH fws[i] AS fw, fws[i].first_seen_at AS t_from, CASE WHEN i + 1 < size(fws) THEN fws[i + 1].first_seen_at ELSE datetime() END AS t_to
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.status = 'closed' AND coalesce(t.fsd_counter_reset_suspected, false) = false AND t.total_miles_delta > 0 AND t.started_at >= t_from AND t.started_at < t_to
RETURN fw.version AS version, count(t) AS trips, round(sum(t.total_miles_delta), 1) AS total_miles, round(sum(t.fsd_miles_delta), 1) AS fsd_miles,
       round(sum(t.fsd_miles_delta) / sum(t.total_miles_delta), 4) AS fsd_share
ORDER BY version;

// ==== B2b | MORNING BRIEF 2b - baseline phantom drain (30 d) and the open overnight ParkSession | Ready Today
// Pair with SQLite B2. Baseline: closed passive sessions >= 1 h (same gate as C4d). open_park shows which ParkSession is still open (its own drain is only written on close_park, measured).
CALL {
  MATCH (:Vehicle)-[:PARKED]->(p:ParkSession)
  WHERE p.status = 'closed' AND p.included_charging = false AND p.phantom_drain_kwh_per_day IS NOT NULL
    AND coalesce(p.synthetic, false) = false AND p.started_at >= datetime() - duration('P30D')
  RETURN count(p) AS n, round(avg(p.phantom_drain_kwh_per_day), 3) AS avg_kwh_day,
         percentileCont(p.phantom_drain_kwh_per_day, 0.5) AS median_kwh_day, percentileCont(p.phantom_drain_kwh_per_day, 0.9) AS p90_kwh_day
}
CALL {
  OPTIONAL MATCH (o:ParkSession {status: 'open'}) WHERE coalesce(o.synthetic, false) = false
  RETURN o.park_id AS open_park_id, o.started_at AS open_since
  ORDER BY o.started_at DESC LIMIT 1
}
RETURN n, avg_kwh_day, round(median_kwh_day, 3) AS median_kwh_day, round(p90_kwh_day, 3) AS p90_kwh_day, open_park_id, open_since;

// ==== B3 | MORNING BRIEF 3/4 - yesterday's trips vs route and temperature baseline (Wh/km) | Ready Today
// Zero wake. "Yesterday" = previous calendar day in America/Toronto. Route baseline = prior closed trips with the same STARTED_AT and ENDED_AT Place (~110 m grid, domain.rs place_id), within 5 C, last 60 d, >= 3.
// Fallback band baseline = any prior trip within 5 C (>= 5). Gates: closed, not micro, no partial start, wh_per_km present (needs dist >= 1 km). avg_headwind_kmh shown as context only (departure weather reused: aero-stale-wx, never a fit input).
WITH datetime({timezone: 'America/Toronto'}) AS now_local
WITH datetime({year: now_local.year, month: now_local.month, day: now_local.day, timezone: 'America/Toronto'}) AS today0
WITH today0 - duration('P1D') AS y0, today0 AS y1
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.status = 'closed' AND t.started_at >= y0 AND t.started_at < y1 AND coalesce(t.synthetic, false) = false
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND t.wh_per_km IS NOT NULL
OPTIONAL MATCH (t)-[:STARTED_AT]->(a:Place)
OPTIONAL MATCH (t)-[:ENDED_AT]->(b:Place)
CALL {
  WITH t, a, b
  OPTIONAL MATCH (u:Trip)
  WHERE a IS NOT NULL AND b IS NOT NULL AND u <> t AND u.status = 'closed' AND u.wh_per_km IS NOT NULL AND coalesce(u.micro, false) = false
    AND u.started_at < t.started_at AND u.started_at >= t.started_at - duration('P60D')
    AND (u)-[:STARTED_AT]->(a) AND (u)-[:ENDED_AT]->(b)
    AND t.avg_temp_c IS NOT NULL AND u.avg_temp_c IS NOT NULL AND abs(u.avg_temp_c - t.avg_temp_c) <= 5.0
  RETURN count(u) AS route_n, avg(u.wh_per_km) AS route_wh
}
CALL {
  WITH t
  OPTIONAL MATCH (u:Trip)
  WHERE u <> t AND u.status = 'closed' AND u.wh_per_km IS NOT NULL AND coalesce(u.micro, false) = false
    AND u.started_at < t.started_at AND u.started_at >= t.started_at - duration('P60D')
    AND t.avg_temp_c IS NOT NULL AND u.avg_temp_c IS NOT NULL AND abs(u.avg_temp_c - t.avg_temp_c) <= 5.0
  RETURN count(u) AS band_n, avg(u.wh_per_km) AS band_wh
}
RETURN t.trip_id AS trip, t.started_at AS started_at, round(t.distance_km, 1) AS km, t.wh_per_km AS wh_per_km, t.avg_temp_c AS avg_temp_c,
       t.avg_headwind_kmh AS headwind_kmh_descriptive_only,
       route_n, round(route_wh, 1) AS route_baseline_wh_per_km,
       CASE WHEN route_n >= 3 THEN round(100.0 * (t.wh_per_km / route_wh - 1.0), 1) END AS vs_route_pct,
       band_n, round(band_wh, 1) AS band_baseline_wh_per_km,
       CASE WHEN band_n >= 5 THEN round(100.0 * (t.wh_per_km / band_wh - 1.0), 1) END AS vs_temp_band_pct
ORDER BY t.started_at;
