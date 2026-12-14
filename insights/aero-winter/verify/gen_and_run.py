#!/usr/bin/env python3
import re, math, json, sqlite3, os, sys, random
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
SRC = open("./engine/src/store.rs").read()
SCHEMA = re.search(r'SCHEMA_SQL: &str = "(.*?)";', SRC, re.S).group(1)
VIN = "TESTVIN0000000001"
MI = 1.609344
TRUE = dict(cda=0.58, crr0=0.0095, m=2000.0, meff=1.04, eta=0.90)
def rho_air(t, rh, p):
    tk = t + 273.15
    pv = rh/100.0*6.1078*10**(7.5*t/(t+237.3))*100.0
    pd = p*100.0 - pv
    return pd/(287.058*tk) + pv/(461.495*tk)
def iso_hour(ts):
    h = ts - ts % 3600
    return __import__("datetime").datetime.fromtimestamp(h, __import__("datetime").timezone.utc).strftime("%Y-%m-%dT%H:00:00+00:00")
def cellkey(lat, lon, ts):
    la = round(lat*10)/10.0; lo = round(lon*10)/10.0
    return "OBS-%.2f_%.2f-%s" % (la, lo, iso_hour(ts))
rows = []
def put(ts, name, v):
    if isinstance(v, tuple): rows.append((VIN, int(ts), name, None, None, v[0], v[1]))
    elif isinstance(v, str): rows.append((VIN, int(ts), name, None, v, None, None))
    else: rows.append((VIN, int(ts), name, float(v), None, None, None))
class Emit:
    def __init__(s): s.last = {}
    def __call__(s, ts, name, v, delta):
        l = s.last.get(name)
        if l is None or abs(v-l) >= delta:
            put(ts, name, v); s.last[name] = v
def cache_wx(ts, lat, lon, w):
    key = cellkey(lat, lon, ts)
    if db.execute("SELECT 1 FROM weather_cache WHERE obs_id=?", (key,)).fetchone(): return
    la = round(lat*10)/10.0; lo = round(lon*10)/10.0
    body = {"obs_id": key[4:] if False else "wx-%.2f_%.2f-%s" % (la, lo, iso_hour(ts)), "ts": iso_hour(ts), "lat": la, "lon": lo,
            "temp_c": w["T"], "relative_humidity_pct": w["rh"], "wind_speed_kmh": w["wind"], "wind_direction_deg": w["dir"], "wind_gusts_kmh": w["wind"]*1.3,
            "precipitation_mm": w.get("precip", 0.0), "rain_mm": 0.0, "snowfall_cm": w.get("snow", 0.0), "surface_pressure_hpa": w["p"],
            "air_density_kg_m3": round(rho_air(w["T"], w["rh"], w["p"]), 4), "weather_code": 3}
    db.execute("INSERT INTO weather_cache VALUES (?,?)", (key, json.dumps(body)))

def sim_trip(t0, w, heading, segs, aux_fn, grade_fn=lambda s: 0.0, wx_mode="all", bus_open_ticks=(), stop_s=30, preheat=None, odo0=1000.0, er0=55.0, hvac=None, batt=None):
    em = Emit()
    lat, lon = 12.30, -67.90
    v = 0.0; t = t0; odo = odo0; er = er0; wh_cum = 0.0
    rho = rho_air(w["T"], w["rh"], w["p"]); hs = 0.0
    gear = "D"
    put(t0, "Gear", "ShiftStateD")
    if hvac: put(t0, "HvacPower", hvac)
    if batt: put(t0, "BatteryHeaterOn", 1.0)
    hdg_true = heading
    hdg_latched = 30.0
    put(t0, "GpsHeading", hdg_latched)
    put(t0, "EnergyRemaining", er0); put(t0, "Odometer", odo0); em.last["EnergyRemaining"] = er0; em.last["Odometer"] = odo0
    em.last["GpsHeading"] = hdg_latched
    seq = [("cruise", 0.0, stop_s)] + segs
    sim_t = 0
    moving_since = None
    wh_er_last = er
    next10 = 0
    def step(vn, dt, Pw):
        nonlocal v, lat, lon, odo, er, hs
    for seg in seq:
        kind = seg[0]
        if kind == "cruise":
            target, dur = seg[1]/3.6, seg[2]
            for _ in range(int(dur)):
                vn = v + max(-1.0, min(1.0, target - v)); a = vn - v
                Pw = emit_step = None
                va = (v+vn)/2
                head = w["wind"]*math.cos(math.radians(w["dir"]-hdg_true))/3.6
                vair = va + 0.75*head
                phi = math.atan(grade_fn(sim_t)/100.0)
                F = TRUE["meff"]*TRUE["m"]*a + 0.5*rho*TRUE["cda"]*vair*abs(vair) + (TRUE["crr0"]+0.00005*max(0,15-w["T"]))*TRUE["m"]*9.80665*math.cos(phi) + TRUE["m"]*9.80665*math.sin(phi)
                P = (F*va/TRUE["eta"] if F > 0 else F*va*TRUE["eta"]) + aux_fn(sim_t)
                v = vn; sim_t += 1; t = t0 + sim_t
                odo += va/1609.344; er -= P/3.6e6
                if sim_t % 10 == 0:
                    if v*3.6 >= 15 and moving_since is None: moving_since = sim_t
                    if v*3.6 < 15: moving_since = None
                    latd = va*10*math.cos(math.radians(hdg_true))/111320.0; lond = va*10*math.sin(math.radians(hdg_true))/(111320.0*math.cos(math.radians(lat)))
                    lat += latd; lon += lond
                    V = 375.0 - 0.02*(P/375.0)
                    if sim_t // 10 in bus_open_ticks: V = 60.46
                    I = P/V if V > 200 else 0.2
                    em(t, "VehicleSpeed", v*3.6/MI, 2.0)
                    em(t, "PackVoltage", V, 1.0); em(t, "PackCurrent", I, 5.0)
                    em(t, "GradeEstimatePercent", grade_fn(sim_t), 0.5)
                    put(t, "Location", (lat, lon))
                    if moving_since is not None and sim_t - moving_since >= 10: em(t, "GpsHeading", hdg_true, 5.0)
                    if sim_t % 30 == 0: em(t, "Odometer", odo, 0.05)
                    if sim_t % 60 == 0: em(t, "EnergyRemaining", er, 0.2)
                    if sim_t % 120 == 0: em(t, "InsideTemp", w["T"]+15, 0.5); em(t, "OutsideTemp", w["T"], 0.5)
                    if sim_t % 300 == 0: put(t, "RollingResistanceCoefficient", TRUE["crr0"]+0.00005*max(0,15-w["T"]))
                    if wx_mode == "all" or sim_t == 10:
                        cache_wx(t, lat, lon, w)
        else:
            end = seg[1]/3.6
            put(t0+sim_t, "Gear", "ShiftStateN")
            guard = 0
            while v > end and guard < 600:
                guard += 1
                head = w["wind"]*math.cos(math.radians(w["dir"]-hdg_true))/3.6
                vair = v + 0.75*head
                phi = math.atan(grade_fn(sim_t)/100.0)
                F = 0.5*rho*TRUE["cda"]*vair*abs(vair) + (TRUE["crr0"]+0.00005*max(0,15-w["T"]))*TRUE["m"]*9.80665*math.cos(phi) + TRUE["m"]*9.80665*math.sin(phi)
                a = -F/(TRUE["meff"]*TRUE["m"]); vn = max(end, v + a); va = (v+vn)/2
                P = 500.0
                v = vn; sim_t += 1; t = t0 + sim_t
                odo += va/1609.344; er -= P/3.6e6
                if sim_t % 10 == 0:
                    latd = va*10*math.cos(math.radians(hdg_true))/111320.0; lond = va*10*math.sin(math.radians(hdg_true))/(111320.0*math.cos(math.radians(lat)))
                    lat += latd; lon += lond
                    V = 375.0 - 0.02*(P/375.0)
                    em(t, "VehicleSpeed", v*3.6/MI, 2.0); em(t, "PackVoltage", V, 1.0); em(t, "PackCurrent", P/V, 5.0)
                    em(t, "GradeEstimatePercent", grade_fn(sim_t), 0.5); put(t, "Location", (lat, lon))
                    em(t, "GpsHeading", hdg_true, 5.0)
                    if sim_t % 30 == 0: em(t, "Odometer", odo, 0.05)
                    if wx_mode == "all": cache_wx(t, lat, lon, w)
            put(t0+sim_t, "Gear", "ShiftStateD")
    sim_t += 1; t = t0 + sim_t
    put(t, "Gear", "ShiftStateP"); put(t, "VehicleSpeed", 0.0); put(t, "Odometer", odo); put(t, "EnergyRemaining", er)
    return t, odo, er

def day(base_hour_offset):
    return ((1800000000 // 3600) + base_hour_offset) * 3600

def build(path, parts):
    global db, rows
    if os.path.exists(path): os.remove(path)
    db = sqlite3.connect(path); db.executescript(SCHEMA); rows = []
    profile = [("cruise", 60, 120), ("cruise", 90, 180), ("cruise", 110, 180), ("coast", 55), ("cruise", 100, 120), ("cruise", 80, 120), ("cruise", 110, 120), ("coast", 50), ("cruise", 90, 120)]
    days = {
      "W": dict(off=0,  w=dict(T=-12, rh=80, p=1018, wind=22, dir=90),  head=90,  aux=2000),
      "C": dict(off=24, w=dict(T=-3,  rh=85, p=1010, wind=20, dir=270), head=90,  aux=500),
      "M": dict(off=48, w=dict(T=8,   rh=70, p=1005, wind=15, dir=0),   head=90,  aux=500),
      "S": dict(off=72, w=dict(T=18,  rh=60, p=1012, wind=0,  dir=0),   head=90,  aux=500),
      "S2": dict(off=96, w=dict(T=22, rh=60, p=1010, wind=10, dir=90),  head=90,  aux=500),
    }
    for k, d in (days.items() if 'phys' in parts or 'physclean' in parts else []):
        if k == 'W' and 'physclean' in parts: continue
        b = day(d["off"]) + 600
        sim_trip(b, d["w"], d["head"], profile, lambda s, a=d["aux"]: a, grade_fn=lambda s: 0.0, hvac="HvacPowerStateOff" if k == "S" else None)
    if 'phys' in parts:
        sim_trip(day(192)+600, dict(T=-20, rh=80, p=1018, wind=5, dir=90), 90, [("cruise", 90, 400), ("cruise", 110, 400)], lambda s: 3500.0, hvac="HvacPowerStatePrecondition", batt=True)
    if 'phys' in parts or 'physclean' in parts: sim_trip(day(120)+600, dict(T=5, rh=75, p=1008, wind=10, dir=90), 90, [("cruise", 90, 600)], lambda s: 500.0, grade_fn=lambda s: 2.0*math.sin(s/60.0))
    if 'phys' in parts: sim_trip(day(144)+600, dict(T=2, rh=80, p=1012, wind=25, dir=90), 90, [("cruise", 100, 900)], lambda s: 500.0, wx_mode="start_only")
    if 'phys' in parts: sim_trip(day(168)+600, dict(T=2, rh=80, p=1012, wind=25, dir=90), 90, [("cruise", 90, 300)], lambda s: 500.0, bus_open_ticks=range(12, 20))
    
    def preheat_trip(slot, T, mode, dist_km, kmh, wind=5):
        t0 = day(200 + slot*3) + 3600
        w = dict(T=T, rh=75, p=1010, wind=wind, dir=90)
        pre = mode != "none"
        if pre:
            for s in range(1200, 0, -60): put(t0 - s, "PreconditioningEnabled", 1)
            put(t0 - 1500, "DetailedChargeState", "DetailedChargeStateCharging" if mode == "plugged" else "DetailedChargeStateDisconnected")
            er_pre = 55.0
            put(t0 - 1200, "EnergyRemaining", er_pre)
            if mode == "unplugged":
                for i, s in enumerate((900, 600, 300)): put(t0 - s, "EnergyRemaining", er_pre - 0.2*(i+1)*1.6)
                er0 = er_pre - 1.0
            else:
                put(t0 - 1200, "ACChargingEnergyIn", 10.0); put(t0, "ACChargingEnergyIn", 11.0)
                er0 = er_pre
            put(t0 - 5, "EnergyRemaining", er0)
        else:
            put(t0 - 1500, "DetailedChargeState", "DetailedChargeStateDisconnected"); er0 = 55.0; put(t0 - 5, "EnergyRemaining", er0)
        put(t0 - 5, "Odometer", 1000.0); put(t0 - 60, "InsideTemp", T if not pre else 20.0); put(t0 - 60, "OutsideTemp", T)
        aux = (lambda s: 1500.0) if pre else (lambda s: 3500.0 if s < 600 else 1500.0)
        dur = int(dist_km/kmh*3600) - 30
        sim_trip(t0, w, 90, [("cruise", kmh, max(dur, 60))], aux, odo0=1000.0, er0=er0)
    slot = 0
    for T in ((-12, 5) if 'preheat' in parts else ()):
        for dist, kmh in ((5, 50), (40, 100)):
            for mode in ("none", "plugged", "unplugged"):
                for rep in range(2):
                    preheat_trip(slot, T, mode, dist, kmh); slot += 1
    db.executemany("INSERT OR IGNORE INTO samples(vin,ts,name,num,txt,lat,lon) VALUES (?,?,?,?,?,?,?)", rows)
    db.commit()
    print("samples:", db.execute("SELECT COUNT(*) FROM samples").fetchone()[0], "weather_cache:", db.execute("SELECT COUNT(*) FROM weather_cache").fetchone()[0])
    
    
    db.executemany("INSERT OR IGNORE INTO samples(vin,ts,name,num,txt,lat,lon) VALUES (?,?,?,?,?,?,?)", rows)
    db.commit()
    return db

sql = open(os.path.join(ROOT, "queries.sql")).read()
stmts, cur = [], ""
for line in sql.splitlines(True):
    cur += line
    if sqlite3.complete_statement(cur):
        stmts.append(cur); cur = ""
assert all(l.strip().startswith("--") or not l.strip() for l in cur.splitlines()), "dangling text after last statement"
N_SQL = len(stmts)

def run_all(conn, name):
    results, errors, sel, label = {}, 0, 0, None
    for s in stmts:
        body = "\n".join(l for l in s.splitlines() if not l.strip().startswith("--")).strip()
        for m in re.findall(r"^-- (?:=+ )?(Q\d[a-z]?)[:. ]", s, re.M): label = m
        if not body: continue
        try:
            c = conn.execute(body)
            if body.upper().startswith(("SELECT", "WITH")):
                cols = [d[0] for d in c.description]; rs = c.fetchall(); sel += 1
                results.setdefault(label, []).append((cols, rs))
        except Exception as e:
            errors += 1; print("  ERROR", name, label, e, "|", body[:160].replace("\n", " "))
    print("[%s] statements=%d result_sets=%d errors=%d" % (name, len(stmts), sel, errors))
    return results, errors

def rs(results, lbl, i=0):
    cols, rows_ = results[lbl][i]
    return [dict(zip(cols, r)) for r in rows_]
def show(results, lbl, n=8):
    for cols, r in results.get(lbl, []):
        print("  --", lbl, "rows=%d" % len(r), cols)
        for x in r[:n]: print("    ", x)

fails = []
def check(name, ok, detail=""):
    print(("  PASS " if ok else "  FAIL ") + name + (" :: " + str(detail) if detail != "" else ""))
    if not ok: fails.append(name)

total_errors = 0
conn = build(os.path.join(HERE, "t_empty.db"), set())
res, e = run_all(conn, "empty"); total_errors += e
check("empty db: Q0a returns one all-zero row", rs(res, "Q0a")[0]["ticks_in_trips"] == 0)

conn = build(os.path.join(HERE, "t_clean.db"), {"physclean"})
res, e = run_all(conn, "physclean"); total_errors += e
for l in ("Q0a", "Q0b", "Q3a", "Q3c", "Q5b", "Q6a", "Q6b"): show(res, l, 6)
q5 = {r["t_band"]: r for r in rs(res, "Q5b")}
for band in ("3: -5..5C", "4: 5..15C", "5: >15C"):
    r = q5.get(band)
    check("Q5b CdA recovered in band %s (truth %.2f)" % (band, TRUE["cda"]), bool(r and r["cda_m2"] and abs(r["cda_m2"] - TRUE["cda"]) < 0.05), r and r["cda_m2"])
q5a = rs(res, "Q5a")
med = sorted(r["cda_m2_window"] for r in q5a if r["kmh"] >= 90)
check("Q5a windows >= 90 km/h: median per-window CdA within 0.04 of truth", bool(med) and abs(med[len(med)//2] - TRUE["cda"]) < 0.04, med[len(med)//2] if med else None)
q6a = rs(res, "Q6a")
check("Q6a coast runs found and each CdA within 0.04 of truth", len(q6a) >= 3 and all(abs(r["cda_m2_run"] - TRUE["cda"]) < 0.04 for r in q6a), [r["cda_m2_run"] for r in q6a])
q6 = {r["t_band"]: r for r in rs(res, "Q6b")}
check("Q6b pooled ALL CdA within 0.06 of truth", bool(q6.get("ALL") and q6["ALL"]["cda_m2"] and abs(q6["ALL"]["cda_m2"] - TRUE["cda"]) < 0.06), q6.get("ALL"))
q3c = {r["band"]: r for r in rs(res, "Q3c")}
check("Q3c Highway implied CdA within 0.10 of truth (aux subtracted)", bool(q3c.get("Highway") and abs(q3c["Highway"]["implied_cda_m2_if_eta"] - TRUE["cda"]) < 0.10), q3c.get("Highway"))
q0b = rs(res, "Q0b")
check("Q0b: integrated V*I over EnergyRemaining drop is ~1 (cur_sign=+1 is right for the generator)", len(q0b) >= 3 and all(r["ratio_vi_over_er"] and 0.85 < r["ratio_vi_over_er"] < 1.2 for r in q0b), [r["ratio_vi_over_er"] for r in q0b])
q7b = rs(res, "Q7b")
check("Q7b Crr-vs-T slope near -5e-5 per degC (generator truth)", bool(q7b) and -8e-5 < q7b[0]["crr_per_degC"] < -3e-5, q7b)

conn = build(os.path.join(HERE, "t_all.db"), {"phys"})
res, e = run_all(conn, "phys"); total_errors += e
for l in ("Q0a", "Q3a", "Q5b"): show(res, l, 10)
f = rs(res, "Q0a")[0]
check("Q0a funnel: stale-weather trip is dropped at wx gate", f["and_heading_fresh"] > f["and_wx_fresh_AEROGATE"] > 0, f)
bad = conn.execute("SELECT COUNT(*) FROM tf WHERE gate_aero=1 AND (volt<330 OR hdg=30.0 OR v_kmh<15 OR gear NOT IN ('D','N'))").fetchone()[0]
check("no gate_aero tick has open bus, the latched 30 deg heading, creep speed, or gear R/P", bad == 0, bad)
stale = conn.execute("SELECT COUNT(*) FROM tf WHERE g_gear=1 AND g_bus=1 AND g_moving=1 AND hdg=30.0").fetchone()[0]
check("moving ticks riding the latched 30 deg heading exist in raw and ALL are rejected by g_hdg", stale > 0 and conn.execute("SELECT COUNT(*) FROM tf WHERE hdg=30.0 AND g_moving=1 AND g_hdg=1").fetchone()[0] == 0, stale)
q5 = {r["t_band"]: r for r in rs(res, "Q5b")}
crr_true_w = TRUE["crr0"] + 0.00005*27
check("Q5b winter day with no HvacPower sample (NULL is off; aux 2000 W vs p_aux 350 W) still inflates Crr by > 0.003", bool(q5.get("2: -15..-5C") and q5["2: -15..-5C"]["crr"] and q5["2: -15..-5C"]["crr"] > crr_true_w + 0.003), (q5.get("2: -15..-5C"), "true crr %.5f" % crr_true_w))
gated = q5.get("1: <=-15C")
check("Q5b heater-on band (HvacPowerStatePrecondition + BatteryHeaterOn) is insufficient clean data, not a fit", bool(gated and gated.get("reliability") == "insufficient clean data" and gated.get("crr") is None and gated.get("cda_m2") is None and (gated.get("n_heater_ticks") or 0) > 0 and (gated.get("n_clean_ticks") or 0) == 0), gated)
offband = q5.get("5: >15C")
check("Q5b HvacPowerStateOff is clean (not counted as heater)", bool(offband and (offband.get("n_heater_ticks") or 0) == 0 and (offband.get("n_clean_ticks") or 0) > 0), offband)
q3a = {(r["t_band"], r["band"]): r for r in rs(res, "Q3a")}
q3h = q3a.get(("1: <=-15C", "Highway"))
check("Q3a heater-on highway band is insufficient clean data and has no Wh/km", bool(q3h and q3h["reliability"] == "insufficient clean data" and q3h["wh_km_normalized"] is None and q3h["n_heater_excluded"] > 0 and q3h["n_ticks"] == 0), q3h)
w_, s_ = q3a.get(("2: -15..-5C", "Highway")), q3a.get(("5: >15C", "Highway"))
if w_ and s_:
    cond = "gate_aero=1 AND gear='D' AND g_imu=1 AND p_w IS NOT NULL AND a_ms2 IS NOT NULL AND ABS(a_ms2)<=0.15 AND v_kmh>=80"
    n, dsum = conn.execute("SELECT COUNT(*), SUM(v_ms)*10/1000.0 FROM tf WHERE %s AND wx_temp<=-5 AND wx_temp>-15" % cond).fetchone()
    aux_part = 1500.0*n*10/3600.0/dsum
    crr_part = (TRUE["crr0"] + 0.00005*27 - TRUE["crr0"])*TRUE["m"]*9.80665/3.6/TRUE["eta"]
    exp = aux_part + crr_part
    diff_norm = w_["wh_km_normalized"] - s_["wh_km_normalized"]; diff_raw = w_["wh_km_raw"] - s_["wh_km_raw"]
    check("Q3a: normalized W-vs-S gap equals the non-aero winter penalty (aux+Crr=%.1f Wh/km) within 4" % exp, abs(diff_norm - exp) < 4.0, "norm gap %.1f, raw gap %.1f" % (diff_norm, diff_raw))
    check("Q3a: raw gap is larger than the normalized gap (aero density+wind stripped)", diff_raw - diff_norm > 8, round(diff_raw - diff_norm, 1))
else:
    check("Q3a has W and S highway rows", False, (w_, s_))

conn = build(os.path.join(HERE, "t_pre.db"), {"preheat"})
res, e = run_all(conn, "preheat"); total_errors += e
for l in ("Q4a", "Q4b"): show(res, l, 12)
q4 = {(r["t_band"], r["dist_class"]): r for r in rs(res, "Q4b")}
ok = bool(q4) and all(r["saving_plugged_wh_km"] is not None and r["saving_plugged_wh_km"] > 0 and r["saving_unplugged_wh_km"] < 0 for r in q4.values())
check("Q4b: plugged preheat saves, unplugged preheat loses (generator truth), every band x class", ok, [(k, r["saving_plugged_wh_km"], r["saving_unplugged_wh_km"]) for k, r in q4.items()])
sh, lg = q4.get(("2: -15..-5C", "short")), q4.get(("2: -15..-5C", "long"))
check("Q4b: unplugged preheat hurts MORE on short trips than long", bool(sh and lg and sh["saving_unplugged_wh_km"] < lg["saving_unplugged_wh_km"]))

for p_ in ("t_empty.db", "t_clean.db", "t_all.db", "t_pre.db"):
    try: os.remove(os.path.join(HERE, p_))
    except OSError: pass
print("\nSQL statements in queries.sql: %d | statement errors: %d | physics checks failed: %d" % (N_SQL, total_errors, len(fails)))
sys.exit(1 if (total_errors or fails) else 0)
