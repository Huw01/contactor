// =============================================================================
// Tesla Lab / Insights team 2: Aerodynamics and cold-climate winter range  (Neo4j Cypher, trip-level)
// Read-only. Run one statement at a time in http://127.0.0.1:7474 on the data host (on the machine that owns the data), or: cypher-shell -f queries.cypher
// Schema used (measured, engine/src/engine.rs + weather.rs, nothing else):
//   (:Vehicle)-[:TOOK_TRIP]->(:Trip)  (:Trip)-[:STARTED_AT|ENDED_AT]->(:Place)  (:Trip)-[:EXPERIENCED_WEATHER]->(:WeatherObservation)
//   (:Trip)-[:PRECEDED_BY]->(:ParkSession)  (the engine chains each new episode to the previous one)
//   Trip: trip_id, started_at, ended_at, status, partial_start, micro, distance_km, duration_min, wh_per_km, avg_speed_kmh, avg_temp_c,
//         avg_air_density_kg_m3, avg_humidity_pct, precipitation_mm, snowfall_cm, avg_headwind_kmh, avg_crosswind_kmh, synthetic
//   ParkSession: duration_min, avg_outside_temp_c, included_charging.  Place: place_id, location (point).  WeatherObservation: temp_c, ...
// Place ids are rounded to 0.001 degrees (about 100 m), so the SAME parking spot can get different Place nodes. These queries cluster Places into
// 0.01 degree cells (about 1 km) and call that cell the OD endpoint.
//
// TLC VALIDITY, trip level (honest limit): Trip.avg_headwind_kmh / avg_crosswind_kmh are built from the DEPARTURE weather hour for the whole trip
// (plus one arrival obs only when start-to-end > 20 km). That is the aero-stale-wx shape (AeroWeatherFresh mutant). So here they are
// DESCRIPTIVE ONLY: never subtracted, never fitted, never used in a CdA. Real CdA/Crr work lives in queries.sql (per-tick gates).
// Claim labels: measured = read from code, inferred = follows from measured, guess = prior to be fitted.
// =============================================================================

// ===== Q1a. AIR-DENSITY-NORMALIZED Wh/km PER TRIP (winter vs summer on the same footing) ===========================
// Insight: how many Wh/km of a cold-day trip are just denser air. Status: Ready Today (needs closed Trips with weather bound).
// Min data: >= 1 closed highway Trip >= 10 km. TLC predicate: Trip closed, not micro, not partial_start (ValidOpenEpisodes), Open-Meteo obs bound to the trip
// (ContextBinding Bound, so avg_air_density_kg_m3 exists), highway-dominated (avg_speed >= 70 km/h so the v^2 aero share is meaningful).
// Method: rho_effect = 0.5 * CdA_prior * v^2 * (rho - rho_ref) / (3.6 * eta). CdA_prior 0.60 m2 and eta 0.90 are guesses used to SUBTRACT a known term,
// never fitted from a trip average. Headwind is shown but NOT subtracted (aero-stale-wx).
WITH 0.60 AS cda_prior, 0.90 AS eta, 1.20 AS rho_ref
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed'
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 10.0 AND t.avg_speed_kmh >= 70.0
  AND t.avg_air_density_kg_m3 IS NOT NULL
WITH t, rho_ref, 0.5 * cda_prior * (t.avg_speed_kmh / 3.6) ^ 2 / (3.6 * eta) AS k_wh_km_per_kg_m3
OPTIONAL MATCH (t)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation)
WITH t, rho_ref, k_wh_km_per_kg_m3, avg(w.temp_c) AS wx_temp_c
RETURN toString(t.started_at) AS started_utc,
       datetime({datetime: t.started_at, timezone: 'America/Toronto'}).month AS month_local,
       round(t.distance_km, 1) AS km, round(t.avg_speed_kmh, 1) AS avg_kmh,
       round(coalesce(wx_temp_c, t.avg_temp_c), 1) AS temp_c,
       t.avg_air_density_kg_m3 AS rho_kg_m3,
       round(t.wh_per_km, 1) AS wh_km_raw,
       round(k_wh_km_per_kg_m3 * (t.avg_air_density_kg_m3 - rho_ref), 1) AS rho_effect_wh_km,
       round(t.wh_per_km - k_wh_km_per_kg_m3 * (t.avg_air_density_kg_m3 - rho_ref), 1) AS wh_km_rho_normalized,
       t.avg_headwind_kmh AS headwind_kmh_DESCRIPTIVE_ONLY, t.avg_crosswind_kmh AS crosswind_kmh_DESCRIPTIVE_ONLY,
       t.precipitation_mm AS precip_mm, t.snowfall_cm AS snow_cm
ORDER BY t.started_at;

// ===== Q1b. SAME, ROLLED UP: month x temperature band ================================================================
// Insight: the winter-vs-summer gap before and after removing air density. Compare wh_km_rho_normalized across bands: what is left is heater, tyres,
// battery and snow. Status: Ready Today. Same TLC predicate as Q1a.
WITH 0.60 AS cda_prior, 0.90 AS eta, 1.20 AS rho_ref
MATCH (:Vehicle)-[:TOOK_TRIP]->(t:Trip)
WHERE t.synthetic IS NULL AND t.status = 'closed'
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 10.0 AND t.avg_speed_kmh >= 70.0
  AND t.avg_air_density_kg_m3 IS NOT NULL
WITH t, rho_ref, 0.5 * cda_prior * (t.avg_speed_kmh / 3.6) ^ 2 / (3.6 * eta) AS k
OPTIONAL MATCH (t)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation)
WITH t, rho_ref, k, coalesce(avg(w.temp_c), t.avg_temp_c) AS temp_c
WHERE temp_c IS NOT NULL
WITH t, k, rho_ref, temp_c,
     CASE WHEN temp_c <= -15 THEN '1: <=-15C' WHEN temp_c <= -5 THEN '2: -15..-5C' WHEN temp_c <= 5 THEN '3: -5..5C'
          WHEN temp_c <= 15 THEN '4: 5..15C' ELSE '5: >15C' END AS t_band
RETURN t_band, count(*) AS trips, round(sum(t.distance_km), 0) AS km,
       round(avg(t.wh_per_km), 1) AS wh_km_raw,
       round(avg(k * (t.avg_air_density_kg_m3 - rho_ref)), 1) AS rho_effect_wh_km,
       round(avg(t.wh_per_km - k * (t.avg_air_density_kg_m3 - rho_ref)), 1) AS wh_km_rho_normalized,
       round(avg(t.avg_air_density_kg_m3), 4) AS mean_rho
ORDER BY t_band;

// ===== Q2a. REPEATABLE OD PAIR: COLD / SOAK / PRECIP / WIND PENALTY, PER ROUTE =======================================
// Insight: on the SAME route (same ~1 km origin and destination cells) what a cold day costs in Wh/km, and how much extra comes from a long cold soak,
// rain or snow, and wind. Status: Ready Today once an OD pair has >= 4 trips with >= 8 C temperature spread.
// TLC predicate: closed, non-micro, non-partial Trip with both STARTED_AT and ENDED_AT Place (context bound), weather bound, distance >= 5 km.
// Penalties are differences of cohort means (cold = temp <= 0 C, warm = temp >= 12 C). wet = precipitation_mm > 0 or snowfall_cm > 0.
// soaked = the ParkSession before the trip lasted >= 180 min (cold-soak, ThermalLayer PassiveSoakIsPassive regime). windy is DESCRIPTIVE ONLY
// (trip-level headwind/crosswind, aero-stale-wx shape): treat 'cold_windy' as a hint, never as a drag measurement.
// slope = within-OD OLS of Wh/km on max(0, 15 - temp_c): Wh/km per degree C below 15 (OD fixed effect, so route and speed profile cancel).
MATCH (p1:Place)<-[:STARTED_AT]-(t:Trip)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed'
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 5.0
OPTIONAL MATCH (t)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation)
OPTIONAL MATCH (t)-[:PRECEDED_BY]->(pk:ParkSession)
WITH t, p1, p2, avg(w.temp_c) AS wx_temp_c, max(pk.duration_min) AS soak_min
WITH t, soak_min, coalesce(wx_temp_c, t.avg_temp_c) AS temp_c,
     toString(round(p1.location.latitude * 100) / 100.0) + ',' + toString(round(p1.location.longitude * 100) / 100.0) AS o,
     toString(round(p2.location.latitude * 100) / 100.0) + ',' + toString(round(p2.location.longitude * 100) / 100.0) AS d
WHERE temp_c IS NOT NULL AND o <> d
WITH o + ' -> ' + d AS od, temp_c, t.wh_per_km AS y,
     CASE WHEN temp_c < 15.0 THEN 15.0 - temp_c ELSE 0.0 END AS x,
     (coalesce(t.precipitation_mm, 0.0) > 0 OR coalesce(t.snowfall_cm, 0.0) > 0) AS wet,
     (coalesce(t.avg_crosswind_kmh, 0.0) >= 15.0 OR abs(coalesce(t.avg_headwind_kmh, 0.0)) >= 15.0) AS windy,
     coalesce(soak_min, 0.0) >= 180.0 AS soaked
WITH od, count(*) AS n, sum(x) AS sx, sum(y) AS sy, sum(x * y) AS sxy, sum(x * x) AS sxx, max(x) - min(x) AS span_c,
     avg(CASE WHEN temp_c >= 12.0 AND NOT wet AND NOT windy THEN y END) AS warm_dry_calm,
     avg(CASE WHEN temp_c <= 0.0 AND NOT wet AND NOT windy AND NOT soaked THEN y END) AS cold_dry_calm,
     avg(CASE WHEN temp_c <= 0.0 AND NOT wet AND NOT windy AND soaked THEN y END) AS cold_soaked,
     avg(CASE WHEN temp_c <= 0.0 AND wet AND NOT windy THEN y END) AS cold_wet,
     avg(CASE WHEN temp_c <= 0.0 AND NOT wet AND windy THEN y END) AS cold_windy_DESCRIPTIVE,
     avg(CASE WHEN temp_c <= 0.0 THEN 15.0 - temp_c END) AS cold_mean_degC_below_15
WHERE n >= 4 AND span_c >= 8.0 AND (sxx - sx * sx / n) > 0
RETURN od, n AS trips, round(span_c, 1) AS temp_spread_c,
       round((sxy - sx * sy / n) / (sxx - sx * sx / n), 2) AS wh_km_per_degC_below_15,
       round(warm_dry_calm, 1) AS warm_dry_calm_wh_km,
       round(cold_dry_calm - warm_dry_calm, 1) AS cold_penalty_wh_km,
       round(cold_soaked - cold_dry_calm, 1) AS extra_for_cold_soak_wh_km,
       round(cold_wet - cold_dry_calm, 1) AS extra_for_rain_or_snow_wh_km,
       round(cold_windy_DESCRIPTIVE - cold_dry_calm, 1) AS extra_when_windy_DESCRIPTIVE_wh_km,
       round(cold_mean_degC_below_15, 1) AS cold_cohort_mean_degC_below_15
ORDER BY n DESC;

// ===== Q2b. POOLED SLOPE ACROSS ALL OD PAIRS, DRY vs RAIN/SNOW ====================================================
// Insight: one number for the car: Wh/km per degree C below 15, and how much steeper it gets on wet/snowy roads. Status: Ready Today after a few OD pairs.
// Same TLC predicate as Q2a. Within-OD demeaned OLS pooled over pairs (sum of cross products / sum of squares), grouped by wet.
MATCH (p1:Place)<-[:STARTED_AT]-(t:Trip)-[:ENDED_AT]->(p2:Place)
WHERE t.synthetic IS NULL AND t.status = 'closed'
  AND coalesce(t.micro, false) = false AND coalesce(t.partial_start, false) = false
  AND t.wh_per_km IS NOT NULL AND t.distance_km >= 5.0
OPTIONAL MATCH (t)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation)
WITH t, p1, p2, avg(w.temp_c) AS wx_temp_c
WITH t, coalesce(wx_temp_c, t.avg_temp_c) AS temp_c,
     toString(round(p1.location.latitude * 100) / 100.0) + ',' + toString(round(p1.location.longitude * 100) / 100.0) AS o,
     toString(round(p2.location.latitude * 100) / 100.0) + ',' + toString(round(p2.location.longitude * 100) / 100.0) AS d
WHERE temp_c IS NOT NULL AND o <> d
WITH o + ' -> ' + d AS od, t.wh_per_km AS y,
     CASE WHEN temp_c < 15.0 THEN 15.0 - temp_c ELSE 0.0 END AS x,
     (coalesce(t.precipitation_mm, 0.0) > 0 OR coalesce(t.snowfall_cm, 0.0) > 0) AS wet
WITH od, wet, count(*) AS n, sum(x) AS sx, sum(y) AS sy, sum(x * y) AS sxy, sum(x * x) AS sxx
WHERE n >= 3 AND (sxx - sx * sx / n) > 0
WITH wet, count(*) AS od_pairs, sum(n) AS trips, sum(sxy - sx * sy / n) AS cxy, sum(sxx - sx * sx / n) AS cxx
RETURN CASE WHEN wet THEN 'rain/snow' ELSE 'dry' END AS surface, od_pairs, trips,
       round(cxy / cxx, 3) AS pooled_wh_km_per_degC_below_15
ORDER BY surface;
