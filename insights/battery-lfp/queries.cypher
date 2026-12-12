// =============================================================================
// Contactor / Tesla Lab -- Battery, LFP pack health and charging forensics (Neo4j 5 Cypher, read-only)
// Schema source of truth: engine/src/engine.rs (close_trip/close_park/close_charge/snapshot, put_node), domain.rs (EpisodeKind),
// ingest_snapshot.py (REST-sourced BatterySnapshot). Nodes: Vehicle, BatterySnapshot, ChargeSession, ParkSession, Trip, WeatherObservation.
// Rels used: (Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(BatterySnapshot), (Vehicle)-[:CHARGED]->(ChargeSession), (Vehicle)-[:PARKED]->(ParkSession),
//            (ParkSession|ChargeSession)-[:EXPERIENCED_WEATHER]->(WeatherObservation).
// Time properties are Neo4j datetimes (started_at, ended_at on episodes, ts on BatterySnapshot).
// Run: cypher-shell -a bolt://127.0.0.1:7687 -u neo4j -p "$NEO4J_PASSWORD" -f queries.cypher   (or paste one query at a time).
// NOTE: not executed against a live Neo4j (none on the box), schema-linted instead, see verify/lint_cypher.py.
//
// TLC validity gates (layers/ARCHITECTURE.md, physics/pitot/README.md):
//   G-BUS   closed bus for any pack voltage / energy read: contactors_open = false AND pack_voltage_v >= 200 (stricter: >= 330 V + BMSState).
//   G-SOAK  passive soak: no active HVAC / BatteryHeaterOn, no active ChargeSession, no Trip.
//   G-CURVE charge-curve avg_kw / peak_kw: exclude BatteryHeaterOn = 1 and DetailedChargeState = 'Starting' preheat samples.
// The graph only stores per-episode rollups, so gates that need raw samples are applied at session level here (conservative) and
// at sample level in queries.sql. Where the graph cannot enforce a gate it says so in a [Needs Schema/Field Addition: ...] tag.
// =============================================================================


// -----------------------------------------------------------------------------
// C1. LFP 100% top-balance calibration drift   (README #1)  measured schema, inferred meaning
// "TopBalance" is not stored anywhere. A top-balance event is inferred as a closed ChargeSession ending at >= 99.5% SoC.
// For each closed-bus snapshot: days since the last such session vs NominalFullPackEnergy / rated range.
// Min data: 2 closed-bus snapshots with nominal_full_pack_kwh and 1 ChargeSession ending at 100%.
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(s:BatterySnapshot)
WHERE s.synthetic IS NULL
  AND s.contactors_open = false   // G-BUS: explicit closed reading only, NULL (no PackVoltage / REST-sourced snapshot) is excluded
  AND s.pack_voltage_v >= 200     // G-BUS: >= 200 V. Tighten to >= 330 once BMSState streams: [Needs Schema/Field Addition: BMSState]
  AND s.nominal_full_pack_kwh IS NOT NULL
CALL {
  WITH v, s
  MATCH (v)-[:CHARGED]->(c:ChargeSession)
  WHERE c.synthetic IS NULL AND c.status = 'closed' AND c.end_soc >= 99.5 AND c.ended_at <= s.ts
  RETURN max(c.ended_at) AS t_full
}
RETURN toString(s.ts) AS at,
       s.nominal_full_pack_kwh AS nominal_full_kwh,
       s.rated_range_km AS rated_range_km,
       CASE WHEN s.soc >= 20 AND s.rated_range_km IS NOT NULL THEN round(s.rated_range_km / (s.soc / 100.0), 1) END AS projected_full_range_km,
       s.soc AS soc,
       CASE WHEN t_full IS NULL THEN null ELSE round(duration.inSeconds(t_full, s.ts).seconds / 86400.0, 2) END AS days_since_100pct
ORDER BY s.ts;


// -----------------------------------------------------------------------------
// C1b. Cadence of 100% charges (days between closed ChargeSessions ending >= 99.5%).   inferred
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:CHARGED]->(c:ChargeSession)
WHERE c.synthetic IS NULL AND c.status = 'closed' AND c.end_soc >= 99.5
WITH v, c ORDER BY c.ended_at
WITH v, collect(c) AS fulls
UNWIND range(1, size(fulls) - 1) AS i
RETURN toString(fulls[i].ended_at) AS full_charge_ended_at,
       round(duration.inSeconds(fulls[i - 1].ended_at, fulls[i].ended_at).seconds / 86400.0, 2) AS days_since_previous_100pct
ORDER BY full_charge_ended_at;


// -----------------------------------------------------------------------------
// C2. Brick voltage imbalance by SoC band x outside temp x rest/load   (README #2)   measured schema
// BrickVoltageMax/Min are the real streamed signals (there is no per-cell CellVoltage field). Spread = s.brick_v_spread_v (V).
// day-one baseline is 2 mV (from the task brief): avg_delta_vs_dec11_2mv shows drift from it.
// Gate: G-BUS. rest |I| < 2 A, light < 20 A, load >= 20 A (guess thresholds). Min data: ~10 closed-bus snapshots per band.
// Snapshots are sparse (trigger-based), so raw-sample S2 in queries.sql is the high-resolution twin.
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:HAS_BATTERY_SNAPSHOT]->(s:BatterySnapshot)
WHERE s.synthetic IS NULL
  AND s.contactors_open = false   // G-BUS: explicit closed reading only, NULL (no PackVoltage / REST-sourced snapshot) is excluded
  AND s.pack_voltage_v >= 200     // G-BUS: >= 200 V. Tighten to >= 330 once BMSState streams: [Needs Schema/Field Addition: BMSState]
  AND s.brick_v_spread_v IS NOT NULL AND s.brick_v_spread_v >= 0 AND s.soc IS NOT NULL
WITH s,
     toInteger(floor(s.soc / 10.0)) * 10 AS soc_band_floor,
     CASE WHEN s.outside_temp_c IS NULL THEN '9 unknown' WHEN s.outside_temp_c < -15 THEN '1 < -15C' WHEN s.outside_temp_c < -5 THEN '2 -15..-5C' WHEN s.outside_temp_c < 5 THEN '3 -5..5C' WHEN s.outside_temp_c < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
     CASE WHEN s.pack_current_a IS NULL THEN 'unknown' WHEN abs(s.pack_current_a) < 2 THEN 'rest' WHEN abs(s.pack_current_a) < 20 THEN 'light' ELSE 'load' END AS regime
RETURN soc_band_floor, outside_temp_band, regime,
       count(*) AS n,
       round(avg(s.brick_v_spread_v) * 1000, 2) AS avg_spread_mv,
       round(min(s.brick_v_spread_v) * 1000, 2) AS min_spread_mv,
       round(max(s.brick_v_spread_v) * 1000, 2) AS max_spread_mv,
       round(avg(s.brick_v_spread_v) * 1000 - 2.0, 2) AS avg_delta_vs_dec11_2mv
ORDER BY soc_band_floor, outside_temp_band, regime;


// -----------------------------------------------------------------------------
// C3. Vampire-drain SCREENING from ParkSession rollups   (README #3)   measured schema, NOT gate-complete
// close_park() computes energy_drain_kwh from EnergyRemaining at park start/end with only an included_charging guard. It does NOT record
// contactor state, heater, HVAC, or Sentry. So this query is a screening view, the authoritative gate-complete number is S4a/S4b in queries.sql.
// Missing for gate-completeness (Rust change in close_park):
//   TL-17 (contactor 0.2.0) now writes: ParkSession.contactor_closed_start / contactor_closed_end (+ pack_voltage_start_v/_end_v) (G-BUS),
//   ParkSession.heater_seen / hvac_seen (G-SOAK), ParkSession.sentry_seen. Each is null when the signal was never streamed.
//   Gate-complete filter for sessions closed by 0.2.0+: AND p.contactor_closed_start AND p.contactor_closed_end
//     AND p.heater_seen = false AND p.hvac_seen = false AND coalesce(p.sentry_seen, false) = false
// Trips cannot overlap a ParkSession by construction (Driving closes it), included_charging = false drops charge-overlap sessions.
// Weather temp comes from the bound WeatherObservation when the car did not report OutsideTemp.
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:PARKED]->(p:ParkSession)
WHERE p.synthetic IS NULL AND p.status = 'closed' AND p.included_charging = false
  AND p.duration_min >= 60 AND p.energy_drain_kwh IS NOT NULL
OPTIONAL MATCH (p)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation)
WITH p, coalesce(p.avg_outside_temp_c, w.temp_c) AS t
WITH p, CASE WHEN t IS NULL THEN '9 unknown' WHEN t < -15 THEN '1 < -15C' WHEN t < -5 THEN '2 -15..-5C' WHEN t < 5 THEN '3 -5..5C' WHEN t < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band
RETURN outside_temp_band,
       count(*) AS sessions,
       sum(CASE WHEN p.energy_drain_kwh < 0 THEN 1 ELSE 0 END) AS negative_drain_sessions_suspect_unseen_charge,
       round(sum(p.duration_min) / 60.0, 1) AS total_hours,
       round(sum(p.energy_drain_kwh) * 1000.0 / (sum(p.duration_min) / 60.0), 1) AS wh_per_hour,
       round(sum(p.soc_drop_pct) / (sum(p.duration_min) / 60.0) * 24.0, 3) AS soc_pct_per_day
ORDER BY outside_temp_band;


// -----------------------------------------------------------------------------
// C4. True charge curve by kind x temp band x SoC bin (session-level preheat exclusion)   (README #4)   measured schema, inferred meaning
// ChargeSession.curve_soc / curve_kw are ~60 downsampled points over the WHOLE session, preheat included, and avg_kw / peak_kw are
// computed from the same points (the F3 finding). G-CURVE at session level: keep only preconditioned = false sessions, i.e. no
// BatteryHeaterOn = 1 or PreconditioningEnabled = 1 sample in the session window. 'Starting' samples carry no power (> 0 kW is the
// curve filter), so they cannot enter curve_kw (inferred). Sample-level exclusion is S5a/S5b in queries.sql.
// Min data: 1 session per kind, 5+ per temp band.
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:CHARGED]->(c:ChargeSession)
WHERE c.synthetic IS NULL AND c.status = 'closed' AND c.preconditioned = false
  AND c.charger_kind IN ['AC', 'DC'] AND size(c.curve_soc) > 0 AND size(c.curve_soc) = size(c.curve_kw)
UNWIND range(0, size(c.curve_soc) - 1) AS i
WITH c, c.curve_soc[i] AS soc, c.curve_kw[i] AS kw
WITH c.charger_kind AS kind,
     CASE WHEN c.outside_temp_c IS NULL THEN '9 unknown' WHEN c.outside_temp_c < -15 THEN '1 < -15C' WHEN c.outside_temp_c < -5 THEN '2 -15..-5C' WHEN c.outside_temp_c < 5 THEN '3 -5..5C' WHEN c.outside_temp_c < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band,
     toInteger(floor(soc / 5.0)) * 5 AS soc_bin_floor, kw
RETURN kind, outside_temp_band, soc_bin_floor,
       count(*) AS n, round(avg(kw), 2) AS avg_kw, round(max(kw), 2) AS max_kw
ORDER BY kind, outside_temp_band, soc_bin_floor;


// -----------------------------------------------------------------------------
// C5. Cold-pack preheat tax by temp band: preconditioned vs clean sessions   (README #5)   inferred
// Deliberately returns NO avg_kw / peak_kw for the preconditioned group (G-CURVE: those fields include heater samples).
// Tax proxy = extra minutes per SoC point a preconditioned session takes vs an unheated one in the same band (duration_min starts at
// the first charge-state frame, so it includes the heater ramp). Sample-level kWh and minutes are S7 in queries.sql.
// Min data: 3+ sessions in both groups for a band.
// -----------------------------------------------------------------------------
MATCH (v:Vehicle)-[:CHARGED]->(c:ChargeSession)
WHERE c.synthetic IS NULL AND c.status = 'closed' AND c.preconditioned IS NOT NULL
  AND c.start_soc IS NOT NULL AND c.end_soc IS NOT NULL AND c.end_soc > c.start_soc AND c.duration_min > 0
WITH c, CASE WHEN c.outside_temp_c IS NULL THEN '9 unknown' WHEN c.outside_temp_c < -15 THEN '1 < -15C' WHEN c.outside_temp_c < -5 THEN '2 -15..-5C' WHEN c.outside_temp_c < 5 THEN '3 -5..5C' WHEN c.outside_temp_c < 15 THEN '4 5..15C' ELSE '5 >= 15C' END AS outside_temp_band
RETURN outside_temp_band, c.charger_kind AS kind, c.preconditioned AS preconditioned,
       count(*) AS sessions,
       round(avg(c.duration_min / (c.end_soc - c.start_soc)), 2) AS minutes_per_soc_point,
       round(avg(c.energy_added_kwh), 2) AS avg_energy_added_kwh,
       round(avg(c.duration_min), 1) AS avg_duration_min
ORDER BY outside_temp_band, kind, preconditioned;


// -----------------------------------------------------------------------------
// C6. Gate funnel for BatterySnapshot: how much of the battery history survives G-BUS   (data-quality canary)   measured schema
// contactors_open is NULL on REST-sourced snapshots (ingest_snapshot.py) and on any Rust snapshot taken with no PackVoltage sample.
// -----------------------------------------------------------------------------
MATCH (s:BatterySnapshot)
WHERE s.synthetic IS NULL
RETURN CASE WHEN s.contactors_open IS NULL THEN 'no_hv_reading (REST or no PackVoltage)'
            WHEN s.contactors_open = true THEN 'open (<200 V, waking)'
            WHEN s.pack_voltage_v >= 330 THEN 'closed >= 330 V'
            ELSE 'closed 200..330 V (ramping/precharge suspect, tighten with BMSState)' END AS gate_class,
       s.source AS source, count(*) AS snapshots
ORDER BY gate_class, source;
