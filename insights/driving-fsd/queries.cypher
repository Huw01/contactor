// =============================================================================
// Tesla Lab / Insights team 3: Driving behaviour, FSD, routes, commute, regen proxies (Neo4j Cypher, trip level)
// Read-only. Run these on the machine that owns the Neo4j data (cypher-shell -f queries.cypher, or one statement at a time). Nothing here writes.
// There is no Neo4j on the box, so these are NOT executed: verify/lint_cypher.py checks every label, relationship and
// property against what engine/src/engine.rs (+ domain.rs, weather.rs) and ingest_snapshot.py actually write.
//
// Schema used (measured):
//   (:Vehicle)-[:TOOK_TRIP]->(:Trip)            (:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(:BatterySnapshot)
//   (:Trip)-[:STARTED_AT]->(:Place)             (:Trip)-[:ENDED_AT]->(:Place)
//   (:Trip)-[:EXPERIENCED_WEATHER]->(:WeatherObservation)
//   (newer episode)-[:PRECEDED_BY]->(older episode)   engine.rs put_episode: the NEW Trip points back to the ParkSession before it
//   Trip: trip_id, started_at, ended_at, status ('open'|'closed'), partial_start, partial_end, micro, distance_km, duration_min,
//         start_soc, end_soc, energy_used_kwh, lifetime_energy_used_delta_kwh, wh_per_km, avg_speed_kmh, max_speed_kmh,
//         fsd_miles_delta, total_miles_delta, fsd_share, fsd_counter_reset_suspected, avg_temp_c, avg_headwind_kmh,
//         avg_crosswind_kmh, avg_air_density_kg_m3, precipitation_mm, snowfall_cm, track, track_points, synthetic
//   ParkSession: park_id, started_at, ended_at, status, duration_min, included_charging, avg_outside_temp_c, synthetic
//   BatterySnapshot: snapshot_id, ts, trigger ('periodic'|'trip_end'|'charge_end'), cumulative_fsd_share, contactors_open,
//         pack_voltage_v, source ('fleet_telemetry' | 'fleet_api:vehicle_data_cached'), synthetic
//   Place: place_id (lat/lon rounded to 0.001 deg, about 100 m), location (point).  WeatherObservation: temp_c, snowfall_cm, ...
// Place ids are about 100 m cells, so one parking spot can split across cells. OD queries cluster Places into 0.01 deg cells (about 1 km).
//
// TLC VALIDITY GATE, trip level (MovementKinematics.tla TripIffDriveGear, ValidOpenEpisodes / EpisodeMatchesPhase):
//   t.synthetic IS NULL AND t.status = 'closed' AND coalesce(t.micro,false) = false AND coalesce(t.partial_start,false) = false
//   AND coalesce(t.partial_end,false) = false AND t.ended_at IS NOT NULL
// Honest limit (measured): a Trip node carries NO PackVoltage, so the closed-bus gate (NoMotionOnOpenBus: speed # "Stopped" =>
// contactor = "Closed") cannot be checked on the graph. The step-level closed-bus + forward-drive gate lives in queries.sql (v_step).
// F2 note: live closed-bus test is PackVoltage >= 200 V (MIN_PACK_VOLTAGE_V, domain.rs); the HV layer wants >= 330 V + BMSState
// Support/Active (LegacyVoltageOnly{330} until BMSState is streamed). [Needs Field Addition: BMSState]
// F1 note: Gear::parse (domain.rs:281-297) ignores "N", so a Neutral coast-down never opens/closes a trip by itself; an N that follows
// D/R stays inside the open trip. Trip windows here follow the live gear state machine, not TLC's DriveGears = {"R","N","D"} start rule.
// Claim labels: measured = read from code, inferred = follows from measured, guess = threshold/prior to tune.
// =============================================================================

// ===== [D1a] FSD vs HUMAN EFFICIENCY BY SPEED BAND AND TEMPERATURE ===============================================
// Insight: does FSD use more or less Wh/km than you do, at the same kind of trip and temperature? Trip-level fsd_share.
// Status: Ready Today. Min data: >= 1 FSD-dominant and >= 1 human-dominant closed trip of >= 1 km per band (a real answer needs ~20).
// TLC predicate: trip-level gate above; fsd_counter_reset_suspected = false (a reset makes fsd_share = lifetime counter since reset).
// Classes (guess): FSD >= 0.8, Human <= 0.05, else Mixed.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 1.0
  AND t.fsd_share IS NOT NULL AND coalesce(t.fsd_counter_reset_suspected, false) = false
WITH t,
     CASE WHEN t.fsd_share >= 0.8 THEN 'FSD' WHEN t.fsd_share <= 0.05 THEN 'Human' ELSE 'Mixed' END AS drive_class,
     CASE WHEN t.avg_speed_kmh < 50 THEN 'urban (<50 km/h avg)' WHEN t.avg_speed_kmh < 80 THEN 'mixed (50-80)' ELSE 'highway (>=80)' END AS speed_band,
     CASE WHEN t.avg_temp_c IS NULL THEN 'unknown' WHEN t.avg_temp_c < -5 THEN 'cold (< -5 C)' WHEN t.avg_temp_c < 10 THEN 'cool (-5..10 C)' ELSE 'mild (>= 10 C)' END AS temp_band
RETURN speed_band, temp_band, drive_class, count(*) AS trips,
       round(sum(t.distance_km), 1) AS km,
       round(sum(t.wh_per_km * t.distance_km) / sum(t.distance_km), 1) AS wh_per_km_distance_weighted,
       round(avg(t.fsd_share), 3) AS avg_fsd_share
ORDER BY speed_band, temp_band, drive_class;

// ===== [D1b] FSD SHARE TREND FROM BATTERY SNAPSHOTS (zero extra car traffic) =====================================
// Insight: the long-run share of miles driven on FSD since the trip counters were reset, and whether it climbs after software updates.
// Status: Ready Today. Min data: 2 snapshots with cumulative_fsd_share.
// Predicate: cumulative_fsd_share is a ratio of the car's own counters (no bus dependency), but REST-cached snapshots
// (source = 'fleet_api:vehicle_data_cached') always store it NULL, so only fleet_telemetry snapshots can contribute.
MATCH (:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(s:BatterySnapshot)
WHERE s.synthetic IS NULL AND s.cumulative_fsd_share IS NOT NULL
OPTIONAL MATCH (s)-[:ON_FIRMWARE]->(fw:FirmwareVersion)
WITH s, fw.version AS firmware
RETURN date(datetime({datetime: s.ts, timezone: 'America/Toronto'})) AS local_day,
       count(*) AS snapshots, round(avg(s.cumulative_fsd_share), 4) AS avg_cumulative_fsd_share,
       collect(DISTINCT firmware) AS firmware
ORDER BY local_day;

// ===== [D2a] COMMUTE FINGERPRINT: REPEATED ORIGIN -> DESTINATION PAIRS ============================================
// Insight: your real recurring routes (home <-> work, gym, parents), how long they take, what they cost, and their FSD share.
// Status: Ready Today. Min data: >= 2 closed trips on the same OD pair.
// TLC predicate: trip-level gate. OD cells are 0.01 deg (~1 km) Place clusters.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)-[:STARTED_AT]->(p1:Place)
MATCH (t)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND p1.location IS NOT NULL AND p2.location IS NOT NULL AND t.distance_km >= 1.0
WITH t,
     round(p1.location.latitude, 2) + '_' + round(p1.location.longitude, 2) AS origin_cell,
     round(p2.location.latitude, 2) + '_' + round(p2.location.longitude, 2) AS dest_cell
WITH origin_cell, dest_cell, count(*) AS trips,
     avg(t.distance_km) AS avg_km, avg(t.duration_min) AS avg_min, stDev(t.duration_min) AS sd_min,
     sum(CASE WHEN t.wh_per_km IS NULL THEN 0.0 ELSE t.wh_per_km * t.distance_km END) AS wh_sum,
     sum(CASE WHEN t.wh_per_km IS NULL THEN 0.0 ELSE t.distance_km END) AS km_with_energy,
     avg(CASE WHEN coalesce(t.fsd_counter_reset_suspected, false) THEN NULL ELSE t.fsd_share END) AS avg_fsd_share
WHERE trips >= 2 AND origin_cell <> dest_cell
RETURN origin_cell, dest_cell, trips,
       round(avg_km, 1) AS avg_km, round(avg_min, 1) AS avg_duration_min, round(sd_min, 1) AS sd_duration_min,
       CASE WHEN km_with_energy > 0 THEN round(wh_sum / km_with_energy, 1) END AS wh_per_km,
       round(avg_fsd_share, 3) AS avg_fsd_share
ORDER BY trips DESC, avg_km DESC;

// ===== [D2b] DEPARTURE-TIME HABITS AND COMMUTE RUSH PENALTY ========================================================
// Insight: when each recurring route is driven, and how much slower / more expensive the same route is at rush hour.
// Status: Ready Today. Min data: >= 3 trips on one OD pair across different hours.
// TLC predicate: trip-level gate. Rush hour (guess): local weekday 07-09 and 16-18.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)-[:STARTED_AT]->(p1:Place)
MATCH (t)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND p1.location IS NOT NULL AND p2.location IS NOT NULL AND t.distance_km >= 1.0
WITH t,
     round(p1.location.latitude, 2) + '_' + round(p1.location.longitude, 2) + ' -> ' + round(p2.location.latitude, 2) + '_' + round(p2.location.longitude, 2) AS od,
     datetime({datetime: t.started_at, timezone: 'America/Toronto'}) AS local_start
WITH od, t, local_start.hour AS hour_local, local_start.dayOfWeek AS dow,
     (local_start.dayOfWeek <= 5 AND ((local_start.hour >= 7 AND local_start.hour < 9) OR (local_start.hour >= 16 AND local_start.hour < 18))) AS rush
RETURN od,
       CASE WHEN rush THEN 'rush (weekday 07-09 / 16-18)' ELSE 'off-peak' END AS period,
       count(*) AS trips, min(hour_local) AS earliest_hour, max(hour_local) AS latest_hour,
       round(avg(t.duration_min), 1) AS avg_duration_min,
       round(avg(t.avg_speed_kmh), 1) AS avg_speed_kmh,
       round(avg(t.wh_per_km), 1) AS avg_wh_per_km
ORDER BY od, period;

// ===== [D3a] ROUTE CHOICE: SAME OD PAIR, DIFFERENT DISTANCE OR TRACK ===============================================
// Insight: for one OD pair, do you (or FSD) pick different roads? Clusters trips of a pair by distance (+/- 5 %) and compares
// duration, Wh/km and FSD share per cluster. track_points is shown as a shape hint (downsampled to >= 150 m steps, max 300 points).
// Status: Ready Today (coarse). Min data: >= 4 trips on one OD pair.
// TLC predicate: trip-level gate.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)-[:STARTED_AT]->(p1:Place)
MATCH (t)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND p1.location IS NOT NULL AND p2.location IS NOT NULL AND t.distance_km >= 1.0
WITH t,
     round(p1.location.latitude, 2) + '_' + round(p1.location.longitude, 2) + ' -> ' + round(p2.location.latitude, 2) + '_' + round(p2.location.longitude, 2) AS od
WITH od, count(*) AS pair_trips, min(t.distance_km) AS min_km, collect(t) AS ts_
WHERE pair_trips >= 4
UNWIND ts_ AS t
WITH od, t, toInteger(round(log(t.distance_km / min_km) / log(1.05))) AS distance_cluster
RETURN od, distance_cluster, count(*) AS trips,
       round(min(t.distance_km), 1) AS min_km, round(max(t.distance_km), 1) AS max_km,
       round(avg(t.duration_min), 1) AS avg_duration_min, round(avg(t.wh_per_km), 1) AS avg_wh_per_km,
       round(avg(CASE WHEN coalesce(t.fsd_counter_reset_suspected, false) THEN NULL ELSE t.fsd_share END), 3) AS avg_fsd_share,
       round(avg(t.track_points), 0) AS avg_track_points
ORDER BY od, distance_cluster;

// ===== [D3b] NAVIGATION PLAN vs REALITY (planned arrival energy / distance) ========================================
// Insight: how optimistic the car's trip planner is: planned arrival energy vs energy actually used, by temperature.
// TL-17 (contactor 0.2.0): close_trip copies the streamed nav signals onto Trip: planned_arrival_energy_pct (first
// ExpectedEnergyPercentAtTripArrival), last_arrival_energy_pct, planned_distance_km, planned_duration_min, destination_name, route_line.
// Trips closed before 0.2.0 have none of these and are skipped by the IS NOT NULL filter.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND t.planned_arrival_energy_pct IS NOT NULL AND t.end_soc IS NOT NULL
RETURN t.destination_name AS destination,
       count(*) AS trips,
       round(avg(t.end_soc - t.planned_arrival_energy_pct), 1) AS avg_actual_minus_planned_pct,
       round(avg(t.avg_temp_c), 1) AS avg_temp_c
ORDER BY trips DESC;

// ===== [D4a] REGEN / EFFICIENCY PROXY BY TEMPERATURE ON THE SAME ROUTE ==============================================
// Insight: winter penalty per recurring route: same road, same distance, extra Wh/km when cold. Regen loss is one part of it,
// mixed with heater, tyres and air density. The graph has no PackCurrent, so real regen capture is SQL only ([I4a], [I5a]).
// Status: Ready Today as a proxy. Min data: >= 2 trips on one OD pair in 2 temperature bands.
// TLC predicate: trip-level gate.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)-[:STARTED_AT]->(p1:Place)
MATCH (t)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND p1.location IS NOT NULL AND p2.location IS NOT NULL AND t.wh_per_km IS NOT NULL AND t.avg_temp_c IS NOT NULL
WITH round(p1.location.latitude, 2) + '_' + round(p1.location.longitude, 2) + ' -> ' + round(p2.location.latitude, 2) + '_' + round(p2.location.longitude, 2) AS od,
     CASE WHEN t.avg_temp_c < -15 THEN 'a) < -15 C' WHEN t.avg_temp_c < -5 THEN 'b) -15..-5 C' WHEN t.avg_temp_c < 5 THEN 'c) -5..5 C' ELSE 'd) >= 5 C' END AS temp_band,
     t
WITH od, temp_band, count(*) AS trips, avg(t.wh_per_km) AS wh_km, avg(t.distance_km) AS km, avg(t.snowfall_cm) AS snow
RETURN od, temp_band, trips, round(km, 1) AS avg_km, round(wh_km, 1) AS avg_wh_per_km, round(snow, 2) AS avg_snowfall_cm
ORDER BY od, temp_band;

// ===== [D5a] STOP-AND-GO vs SMOOTH: SPEED SPREAD AS AN AGGRESSIVENESS PROXY ========================================
// Insight: max_speed_kmh / avg_speed_kmh well above 1 means lots of stops or bursts. Paired with Wh/km this hints at the
// stop-start penalty per speed band (SQL [I7a]/[I7b] measure stops directly).
// Status: Ready Today. Min data: >= 5 closed trips.
// TLC predicate: trip-level gate.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND t.max_speed_kmh IS NOT NULL AND t.avg_speed_kmh > 5.0 AND t.wh_per_km IS NOT NULL
WITH t, t.max_speed_kmh / t.avg_speed_kmh AS spread,
     CASE WHEN t.avg_speed_kmh < 50 THEN 'urban (<50 km/h avg)' WHEN t.avg_speed_kmh < 80 THEN 'mixed (50-80)' ELSE 'highway (>=80)' END AS speed_band
WITH speed_band, CASE WHEN spread < 1.5 THEN '1) smooth (<1.5)' WHEN spread < 2.5 THEN '2) mixed (1.5-2.5)' ELSE '3) stop-go (>=2.5)' END AS spread_class,
     t
RETURN speed_band, spread_class, count(*) AS trips, round(avg(spread), 2) AS avg_spread,
       round(avg(t.wh_per_km), 1) AS avg_wh_per_km
ORDER BY speed_band, spread_class;

// ===== [D5b] PRE-TRIP SOAK: DOES A LONG COLD PARK COST THE NEXT TRIP? =============================================
// Insight: trips that start after a long cold park pay a warm-up tax (cabin + pack + cold tyres). Uses the ParkSession that
// the Trip points back to via PRECEDED_BY.
// Status: Ready Today. Min data: >= 5 trips with a preceding closed ParkSession.
// TLC predicate: trip-level gate, plus preceding ParkSession closed (ValidOpenEpisodes: the park closed when the trip opened).
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)-[:PRECEDED_BY]->(pk:ParkSession)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND pk.status = 'closed' AND pk.duration_min IS NOT NULL
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 1.0 AND t.distance_km < 15.0
WITH t, pk,
     CASE WHEN pk.duration_min < 60 THEN 'a) < 1 h' WHEN pk.duration_min < 480 THEN 'b) 1-8 h' ELSE 'c) 8 h+' END AS soak,
     CASE WHEN coalesce(pk.avg_outside_temp_c, t.avg_temp_c) < -5 THEN 'cold (< -5 C)' ELSE 'mild (>= -5 C)' END AS temp_band
RETURN temp_band, soak, count(*) AS trips,
       round(avg(t.wh_per_km), 1) AS avg_wh_per_km, round(avg(t.distance_km), 1) AS avg_km,
       sum(CASE WHEN pk.included_charging THEN 1 ELSE 0 END) AS parks_with_charging
ORDER BY temp_band, soak;

// ===== [D6a] TRIP-END BUS CHECK (graph-side closed-bus proxy) ======================================================
// Insight: data-quality canary: trips whose trip_end BatterySnapshot shows an open or low bus, which would make trip energy
// suspect. Status: Ready Today. Min data: 1 trip_end snapshot.
// Predicate: snapshot at trip end should be closed bus: contactors_open = false AND pack_voltage_v >= 200 (live rule);
// also reports the stricter HV-layer band pack_voltage_v >= 330 (F2). Trips without a trip_end snapshot are counted as unknown.
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false
OPTIONAL MATCH (:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(s:BatterySnapshot)
  WHERE s.synthetic IS NULL AND s.trigger = 'trip_end' AND s.ts = t.ended_at
RETURN CASE WHEN s IS NULL THEN 'unknown (no trip_end snapshot)'
            WHEN s.contactors_open = false AND s.pack_voltage_v >= 330 THEN 'closed, nominal (>= 330 V)'
            WHEN s.contactors_open = false AND s.pack_voltage_v >= 200 THEN 'closed by live rule, ramping band (200-330 V)'
            ELSE 'open / low bus at trip end' END AS bus_at_trip_end,
       count(*) AS trips
ORDER BY bus_at_trip_end;

// ===== [D7a] FSD ENGAGEMENT vs PEDAL / AUTOPILOT STATE ==============================================================
// Insight: exact FSD engagement, disengagement and pedal overrides per trip, instead of the whole-mile counter resolution.
// [Needs Field Addition: AutopilotState] [Needs Field Addition: PedalPosition] [Needs Field Addition: BrakePedalPos]
// None of these is configured in vehicle-fields.json and none is written to the graph. Returns 0 rows until they are streamed
// AND copied onto Trip by close_trip (proposed props: autopilot_engaged_share, pedal_override_count, brake_override_count).
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed' AND t.ended_at IS NOT NULL
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false AND coalesce(t.partial_end, false) = false
  AND t.autopilot_engaged_share IS NOT NULL
RETURN toString(t.started_at) AS started_utc, t.autopilot_engaged_share AS autopilot_engaged_share,
       t.pedal_override_count AS pedal_overrides, t.brake_override_count AS brake_overrides
ORDER BY t.started_at;
