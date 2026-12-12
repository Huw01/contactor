#!/usr/bin/env python3
import re, os, sys
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(HERE); SRC = "."
src = {f: (open(os.path.join(SRC, f)).read() if os.path.exists(os.path.join(SRC, f)) else "") for f in ("engine/src/engine.rs", "engine/src/domain.rs", "engine/src/weather.rs", "ingest_snapshot.py")}
code = "".join(src.values())
cy = open(os.path.join(ROOT, "queries.cypher")).read()
if "--mutate" in sys.argv:
    cy = cy.replace("t.wh_per_km IS NOT NULL AND t.distance_km >= 1.0\n  AND t.fsd_share", "t.regen_kwh IS NOT NULL AND t.distance_km >= 1.0\n  AND t.fsd_share", 1)
    cy = cy.replace("[:TOOK_TRIP]", "[:DROVE]", 1).replace("(t:Trip)-[:STARTED_AT]", "(t:Drive)-[:STARTED_AT]", 1)

PROPS = {
 "Vehicle": "vin synthetic",
 "Trip": "trip_id started_at ended_at status partial_start partial_end micro distance_km duration_min start_soc end_soc energy_used_kwh "
         "lifetime_energy_used_delta_kwh wh_per_km avg_speed_kmh max_speed_kmh fsd_miles_delta total_miles_delta fsd_share "
         "fsd_counter_reset_suspected avg_temp_c avg_headwind_kmh avg_crosswind_kmh avg_humidity_pct avg_dew_point_c avg_air_density_kg_m3 "
         "precipitation_mm snowfall_cm track track_points synthetic",
 "ParkSession": "park_id started_at ended_at status partial_start duration_min included_charging avg_outside_temp_c synthetic",
 "BatterySnapshot": "snapshot_id ts trigger source cumulative_fsd_share contactors_open pack_voltage_v synthetic",
 "Place": "place_id location latitude longitude synthetic",
 "WeatherObservation": "obs_id ts temp_c snowfall_cm synthetic",
 "FirmwareVersion": "version synthetic",
}
PROPS = {k: set(v.split()) for k, v in PROPS.items()}
RELS = {
 "TOOK_TRIP": ({"Vehicle"}, {"Trip"}), "STARTED_AT": ({"Trip"}, {"Place"}), "ENDED_AT": ({"Trip"}, {"Place"}),
 "EXPERIENCED_WEATHER": ({"Trip", "ParkSession", "BatterySnapshot"}, {"WeatherObservation"}),
 "PRECEDED_BY": ({"Trip", "ParkSession", "ChargeSession"}, {"Trip", "ParkSession", "ChargeSession"}),
 "HAS_BATTERY_SNAPSHOT": ({"Vehicle"}, {"BatterySnapshot"}), "ON_FIRMWARE": ({"BatterySnapshot", "Vehicle"}, {"FirmwareVersion"}),
}
PROPOSED = {"Trip": {"planned_arrival_energy_pct", "destination_name", "autopilot_engaged_share", "pedal_override_count", "brake_override_count"}}
NON_NODE_VARS = {"local_start"}
problems = []
for lab in PROPS:
    if lab not in code: problems.append("allow-list label not in source: " + lab)
for lab, ps in PROPS.items():
    for p in ps:
        if not (f'"{p}"' in code or f".{p}" in code or p in ("latitude", "longitude")):
            problems.append(f"allow-list prop not in source: {lab}.{p}")
for r in RELS:
    if r not in code: problems.append("allow-list relationship not in source: " + r)
for lab, ps in PROPOSED.items():
    for p in ps:
        if f'"{p}"' in src["engine/src/engine.rs"]: problems.append(f"PROPOSED {lab}.{p} is actually written now: move it to PROPS")

blocks = re.split(r"\n(?=// ===== \[)", cy)
stmts_total = 0; used = {"labels": set(), "rels": set(), "props": set()}; proposed_seen = []
for blk in blocks:
    ids = re.findall(r"// ===== \[(D\d[a-z]?)\]", blk)
    body_lines = [l for l in blk.splitlines() if not l.strip().startswith("//")]
    body = "\n".join(body_lines)
    if not body.strip(): continue
    for stmt in [s for s in body.split(";") if s.strip()]:
        stmts_total += 1
        sid = ids[0] if ids else f"stmt{stmts_total}(no id)"
        if not ids: problems.append(f"{sid}: statement without [D#] id")
        vmap = {}
        for var, lab in re.findall(r"\((\w*)\s*:\s*(\w+)", stmt):
            used["labels"].add(lab)
            if lab not in PROPS: problems.append(f"{sid}: unknown label {lab}")
            if var: vmap[var] = lab
        chained = []
        for m in re.finditer(r"\[\s*:\s*(\w+)[^\]]*\]", stmt):
            left = re.search(r"\(([^()]*)\)\s*(<-|-)$", stmt[:m.start()])
            right = re.match(r"\s*(->|-)\s*\(([^()]*)\)", stmt[m.end():])
            lnode = left.group(1) if left else None; rnode = right.group(2) if right else None
            if left and right and left.group(2) == "<-": lnode, rnode = rnode, lnode
            def lab_of(n):
                if n is None: return None
                mm = re.search(r":\s*(\w+)", n)
                return mm.group(1) if mm else vmap.get(n.strip())
            chained.append((lab_of(lnode), m.group(1), lab_of(rnode), lnode is not None and rnode is not None))
        for la, r, lb, ok_ends in chained:
            used["rels"].add(r)
            if r not in RELS: problems.append(f"{sid}: unknown relationship {r}"); continue
            if not ok_ends: problems.append(f"{sid}: relationship {r} without node patterns on both sides")
            if la is None or lb is None: problems.append(f"{sid}: relationship {r} endpoint label unknown ({la})->({lb})")
            if la and la not in RELS[r][0]: problems.append(f"{sid}: ({la})-[:{r}]-> start label not written by engine")
            if lb and lb not in RELS[r][1]: problems.append(f"{sid}: -[:{r}]->({lb}) end label not written by engine")
        if len(chained) != len(re.findall(r"\[\s*:\s*\w+", stmt)): problems.append(f"{sid}: relationship scan mismatch")
        for var, p in re.findall(r"(?<![\w.])([A-Za-z_]\w*)\.([a-z_][a-z_0-9]*)\b(?!\s*\()", stmt):
            lab = vmap.get(var)
            if lab is None and var in NON_NODE_VARS: continue
            if lab is None: problems.append(f"{sid}: {var}.{p}: variable {var} has no known label"); continue
            used["props"].add(f"{lab}.{p}")
            if p in PROPS.get(lab, set()): continue
            if p in PROPOSED.get(lab, set()):
                proposed_seen.append(f"{sid}:{lab}.{p}")
                if "[Needs Field Addition" not in blk: problems.append(f"{sid}: {lab}.{p} not written and statement lacks [Needs Field Addition] tag")
                continue
            problems.append(f"{sid}: {lab}.{p} is not a property engine.rs / ingest_snapshot.py writes")
        bare = re.sub(r"'[^']*'", "''", stmt)
        for x, y in ("()", "[]", "{}"):
            if bare.count(x) != bare.count(y): problems.append(f"{sid}: unbalanced {x}{y}")
        if stmt.count("'") % 2: problems.append(f"{sid}: odd quotes")
        if not re.search(r"\bRETURN\b", stmt): problems.append(f"{sid}: no RETURN")
        for w in ("CREATE", "MERGE", "DELETE", "DETACH", "SET", "REMOVE", "DROP", "LOAD"):
            if re.search(r"\b" + w + r"\b", stmt): problems.append(f"{sid}: write keyword {w} in read-only query")
        if ":Trip" in stmt:
            for gate in ("t.synthetic IS NULL", "t.status = 'closed'", "t.ended_at IS NOT NULL", "t.micro, false) = false"):
                if gate not in stmt: problems.append(f"{sid}: Trip statement missing trip-level gate '{gate}'")
print("cypher statements:", stmts_total)
print("labels:", sorted(used["labels"])); print("relationships:", sorted(used["rels"]))
print("properties:", len(used["props"]), sorted(used["props"]))
print("proposed (tagged Needs Field Addition):", proposed_seen)
print("LINT:", "ISSUES" if problems else "PASS (static schema + hygiene + gates; Cypher not executed, no Neo4j on this box)")
for p in problems: print(" -", p)
sys.exit(1 if problems else 0)
