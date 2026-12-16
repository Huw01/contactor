#!/usr/bin/env python3
import re, sys, os
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
text = open(os.path.join(ROOT, "queries.cypher")).read()
SRC = "."
engine = open(f"{SRC}/engine/src/engine.rs").read(); domain = open(f"{SRC}/engine/src/domain.rs").read(); ing = open(f"{SRC}/ingest_snapshot.py").read() if os.path.exists(f"{SRC}/ingest_snapshot.py") else ""
PROPS = {
 "Vehicle": "vin created_at model factory hw_version synthetic trim display_name",
 "BatterySnapshot": "snapshot_id ts started_at ended_at synthetic odometer_km battery_level soc usable_battery_level energy_remaining_kwh nominal_full_pack_kwh rated_range_km ideal_range_km projected_full_rated_range_km pack_voltage_v contactors_open pack_current_a brick_v_max brick_v_min brick_v_spread_v num_brick_v_max num_brick_v_min brick_soc_min_pct inside_temp_c outside_temp_c charging_state charge_limit_soc lifetime_dc_kwh lifetime_charged_kwh lifetime_ac_kwh dc_fast_charge_ratio cumulative_fsd_share trigger source charge_energy_added_kwh climate_on locked estimated_soh_pct",
 "ChargeSession": "session_id started_at ended_at synthetic status end_state charger_kind fast_charger_type duration_min plugged_until start_soc end_soc energy_added_kwh energy_source rated_range_added_km peak_kw avg_kw preconditioned charge_limit_soc curve_soc curve_kw outside_temp_c",
 "ParkSession": "park_id started_at ended_at synthetic status duration_min start_soc end_soc included_charging energy_drain_kwh phantom_drain_kwh_per_day soc_drop_pct avg_outside_temp_c",
 "WeatherObservation": "obs_id ts lat lon elevation_m temp_c apparent_temp_c relative_humidity_pct dew_point_c wind_speed_kmh wind_direction_deg wind_gusts_kmh precipitation_mm rain_mm snowfall_cm surface_pressure_hpa weather_code air_density_kg_m3 freezing_risk frost_defrost_risk source synthetic",
}
PROPS = {k: set(v.split()) for k, v in PROPS.items()}
RELS = {"HAS_BATTERY_SNAPSHOT", "CHARGED", "PARKED", "EXPERIENCED_WEATHER"}
VARMAP = {"v": "Vehicle", "s": "BatterySnapshot", "c": "ChargeSession", "p": "ParkSession", "w": "WeatherObservation", "fulls": "ChargeSession"}
problems = []
for lab, ps in PROPS.items():
    for pr in ps:
        if f'"{pr}"' not in engine and f"'{pr}'" not in ing and f'"{pr}"' not in ing and f"{pr} =" not in engine and f"{pr}:" not in engine and f".{pr}" not in engine and f"w.{pr}" not in ing and f'"{pr}"' not in open(f"{SRC}/engine/src/weather.rs").read():
            problems.append(f"allow-list prop not found in source: {lab}.{pr}")
for lab in PROPS:
    if lab not in engine and lab not in ing: problems.append("label not in source: " + lab)
for r in RELS:
    if r not in engine and r not in ing and r not in domain: problems.append("rel not in source: " + r)
for lab, mapping in [("Trip", "Trip")]: pass
stmts = [s for s in re.split(r";\s*\n", re.sub(r"//[^\n]*", "", text)) if s.strip()]
print("cypher statements:", len(stmts))
for i, st in enumerate(stmts, 1):
    for lab in re.findall(r"\(\w*:(\w+)", st):
        if lab not in PROPS and lab != "Trip": problems.append(f"stmt {i}: unknown label {lab}")
    for rel in re.findall(r"\[:(\w+)", st):
        if rel not in RELS: problems.append(f"stmt {i}: unknown relationship {rel}")
    for var, pr in re.findall(r"(?<![\w.])([a-z]+)(?:\[[^\]]*\])?\.([a-z_]+)\b(?!\()", st):
        if var in VARMAP and pr not in PROPS[VARMAP[var]]: problems.append(f"stmt {i}: {var}.{pr} is not a {VARMAP[var]} property")
    for a, b in ["()", "[]", "{}"]:
        if st.count(a) != st.count(b): problems.append(f"stmt {i}: unbalanced {a}{b}")
    if st.count("'") % 2: problems.append(f"stmt {i}: odd number of quotes")
    if "BatterySnapshot" in st and "contactors_open" in st and "synthetic IS NULL" in st and "C6" not in st:
        if "contactors_open = false" not in st and "gate_class" not in st: problems.append(f"stmt {i}: pack-voltage query without closed-bus gate")
need = {"C1": ["contactors_open = false", "pack_voltage_v >= 200"], "C2": ["contactors_open = false", "pack_voltage_v >= 200"],
        "C4": ["preconditioned = false"], "C3": ["included_charging = false"]}
for k, toks in need.items():
    m = re.search(r"// " + k + r"\. .*?(?=\n// -{20,}\n// C\d|\Z)", text, re.S)
    blk = m.group(0) if m else ""
    for t in toks:
        if t not in blk: problems.append(f"{k}: missing gate {t}")
print("LINT:", "ISSUES" if problems else "PASS"); [print(" -", p) for p in problems]
sys.exit(1 if problems else 0)
