#!/usr/bin/env python3
import re, sqlite3, sys, os, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
STORE = os.path.join(REPO, "engine", "src", "store.rs")
src = open(STORE).read()
schema = re.search(r'SCHEMA_SQL: &str = "(.*?)";', src, re.S).group(1)
db = sqlite3.connect(":memory:")
db.executescript(schema)
queries = {}
cur = None
for line in open(os.path.join(HERE, "queries.sql")):
    m = re.match(r"-- @query (\S+)", line)
    if m:
        cur = m.group(1); queries[cur] = []
    if cur: queries[cur].append(line)
queries = {k: "".join(v) for k, v in queries.items()}
VIN = "TESTVIN0000000001"
P = {"vin": VIN, "t_from": 0, "t_to": 9999999999}

def run(name, sql, params=P):
    cols = None
    try:
        cur = db.execute(sql, params)
        rows = cur.fetchall(); cols = [d[0] for d in cur.description]
        return rows, cols, None
    except Exception as e:
        return None, None, str(e)

bad = 0
for k, s in queries.items():
    rows, cols, err = run(k, s)
    if err: bad += 1
    print(f"[empty] {k}: {'ERROR ' + err if err else 'ok, ' + str(len(rows)) + ' rows, cols=' + str(len(cols))}")
    e2 = None
    try: db.execute("EXPLAIN QUERY PLAN " + s, P).fetchall()
    except Exception as e: e2 = str(e); bad += 1
    if e2: print("   EXPLAIN failed:", e2)
if bad: print("SYNTAX ISSUES:", bad); sys.exit(1)

CUR = [VIN]
def put(ts, name, v):
    if isinstance(v, str): db.execute("INSERT OR IGNORE INTO samples(vin,ts,name,txt) VALUES (?,?,?,?)", (CUR[0], ts, name, v))
    else: db.execute("INSERT OR IGNORE INTO samples(vin,ts,name,num) VALUES (?,?,?,?)", (CUR[0], ts, name, float(v)))
H = 3600; D = 86400; T0 = 1_700_000_000
def frame(ts, er=None, soc=None, v=360.0, gear="ShiftStateP", temp=-8.0, nom=None, **kw):
    if v is not None: put(ts, "PackVoltage", v)
    if er is not None: put(ts, "EnergyRemaining", er)
    if soc is not None: put(ts, "Soc", soc)
    if gear: put(ts, "Gear", gear)
    if temp is not None: put(ts, "OutsideTemp", temp)
    if nom is not None: put(ts, "NominalFullPackEnergyKwh", nom)
    for k, val in kw.items(): put(ts, k, val)
frame(T0, er=60, soc=100, nom=62.8, RatedRange=250)
frame(T0 + 10*D, er=50, soc=80, nom=62.4, RatedRange=200)
frame(T0 + 20*D, er=50, soc=80, nom=62.0, RatedRange=198)
frame(T0 + 21*D, er=10, soc=15, v=60.4, nom=99.0)
for i, (mx, mn, a) in enumerate([(3.300, 3.298, 0.5), (3.320, 3.310, -120.0), (3.31, 3.309, 80.0)]):
    ts = T0 + 30*D + i*30
    frame(ts, soc=55, BrickVoltageMax=mx, BrickVoltageMin=mn, PackCurrent=a)
frame(T0 + 30*D + 200, soc=55, PackCurrent=-10.0)
frame(T0 + 30*D + 210, soc=55, PackCurrent=-110.0, v=352.0)
T1 = T0 + 40*D
def soak(name, er0, er1, extra=None, pre=None):
    CUR[0] = "SOAK-" + name
    a = T1; b = a + 10*H
    frame(a, er=er0, soc=70, temp=-12.0)
    if pre: pre(a)
    frame(b, er=er1, soc=70 - (er0-er1)*1.6, temp=-12.0)
    if extra: extra(a, b)
soak("clean", 50.0, 49.9)
soak("heater", 50.0, 49.8, extra=lambda a, b: put(a + 5*H, "BatteryHeaterOn", 1))
soak("charging", 50.0, 49.7, extra=lambda a, b: put(a + 5*H, "DetailedChargeState", "DetailedChargeStateCharging"))
soak("trip", 50.0, 49.0, extra=lambda a, b: put(a + 5*H, "Gear", "ShiftStateD"))
def open_end(a, b):
    db.execute("DELETE FROM samples WHERE vin=? AND ts=? AND name='PackVoltage'", (CUR[0], b)); put(b, "PackVoltage", 60.46)
soak("openbus", 50.0, 49.9, extra=open_end)
soak("rose", 50.0, 50.4)
soak("latchedprecond", 50.0, 49.95, pre=lambda a: put(a - 60, "PreconditioningEnabled", 1))
soak("defrost", 50.0, 49.9, extra=lambda a, b: put(a + 5*H, "DefrostMode", "DefrostModeStateDefrost"))
CUR[0] = VIN
C = T0 + 60*D
put(C - 3600, "OutsideTemp", -10.0)
put(C - 1800, "BatteryHeaterOn", 1)
for i, (kw, soc, h, st) in enumerate([(2.0, 20, 1, "DetailedChargeStateStarting"), (3.0, 20, 1, "DetailedChargeStateStarting"), (6.0, 21, 1, "DetailedChargeStateCharging")]):
    ts = C + i*300; put(ts, "ACChargingPower", kw); put(ts, "Soc", soc); put(ts, "PackVoltage", 350); put(ts, "DetailedChargeState", st); put(ts, "BatteryHeaterOn", h)
    put(ts, "ACChargingEnergyIn", i*0.5); put(ts, "EnergyRemaining", 12.0 - 0.2*(i == 0))
put(C + 1000, "BatteryHeaterOn", 0)
for i in range(1, 9):
    ts = C + 1000 + i*600
    put(ts, "ACChargingPower", 11.0 - (0.3 if i > 6 else 0)); put(ts, "Soc", 22 + i*3); put(ts, "PackVoltage", 352); put(ts, "DetailedChargeState", "DetailedChargeStateCharging")
    put(ts, "ACChargingEnergyIn", 1.5 + i*1.8); put(ts, "EnergyRemaining", 12.4 + i*1.6); put(ts, "OutsideTemp", -10.0)
DC = T0 + 70*D
for i, (kw, soc) in enumerate([(60, 20), (140, 30), (150, 40), (100, 55), (60, 70), (30, 85)]):
    ts = DC + i*300; put(ts, "DCChargingPower", kw); put(ts, "Soc", soc); put(ts, "PackVoltage", 400); put(ts, "OutsideTemp", 5.0)
    put(ts, "DetailedChargeState", "DetailedChargeStateCharging"); put(ts, "DCChargingEnergyIn", i*6.0); put(ts, "EnergyRemaining", 15 + i*5.0)
db.commit()

out = {}
for k, s in queries.items():
    rows, cols, err = run(k, s)
    if err: print("RUNTIME ERROR", k, err); sys.exit(1)
    out[k] = (cols, rows)
def show(k, n=8):
    cols, rows = out[k]; print(f"--- {k} ({len(rows)} rows) {cols}")
    for r in rows[:n]: print("   ", r)
for k in queries: show(k, 4)

fail = []
def chk(name, cond): 
    print(("PASS " if cond else "FAIL ") + name)
    if not cond: fail.append(name)
cols, rows = out["S1"]; chk("S1 drops the open-bus sample, keeps 3 closed", len(rows) == 3)
chk("S1 days_since_100pct = 0,10,20", [r[4] for r in rows] == [0.0, 10.0, 20.0])
def funnel(name):
    P2 = dict(P, vin="SOAK-" + name)
    rows, cols, err = run("S4c", queries["S4c"], P2); assert not err, err
    return dict(zip(cols, rows[0]))
exp = {"clean": "clean_soak_windows", "heater": "rejected_heater_or_hvac", "charging": "rejected_charging", "trip": "rejected_not_parked_or_trip",
       "openbus": "rejected_open_or_unknown_bus", "rose": "rejected_energy_rose", "latchedprecond": "rejected_heater_or_hvac", "defrost": "rejected_heater_or_hvac"}
for name, col in exp.items():
    f = funnel(name)
    chk(f"S4c scenario '{name}': 1 candidate, lands only in {col}", f["candidate_windows"] == 1 and f[col] == 1 and sum(f[c] for c in ("rejected_open_or_unknown_bus","rejected_not_parked_or_trip","rejected_charging","rejected_heater_or_hvac","rejected_energy_rose","clean_soak_windows")) == 1)
for name in exp:
    rows, cols, err = run("S4a", queries["S4a"], dict(P, vin="SOAK-" + name))
    want = 1 if name == "clean" else 0
    chk(f"S4a scenario '{name}' returns {want} row(s)", len(rows) == want)
    if name == "clean": chk("S4a clean = 10.0 Wh/h", abs(rows[0][4] - 10.0) < 0.01)
rows, cols, err = run("S4b", queries["S4b"], dict(P, vin="SOAK-clean")); chk("S4b rollup 10 Wh/h, band -15..-5", rows[0][3] == 10.0 and rows[0][0].startswith("2"))
cols, rows = out["S2"]; chk("S2 has rest + load regimes, gated", {x[2] for x in rows} >= {"rest", "load"})
cols, rows = out["S3"]; chk("S3 recovers ~80 mOhm, no wrong sign", any(x[4] and 70 <= x[4] <= 90 and x[3] == 0 for x in rows))
cols, rows = out["S5a"]; ac = [x for x in rows if x[0] == "AC"]; chk("S5a AC bins exclude preheat samples (max kW of the 20-bin is not 2/3/6)", all(x[5] >= 10 for x in ac))
cols, rows = out["S5b"]; dcr = [x for x in rows if x[1] == "DC"]; chk("S5b DC: peak 150, knee found below 0.8*peak", dcr and dcr[0][3] == 150.0 and dcr[0][6] is not None)
chk("S5b AC avg_kw_gated >= 10 (heater ramp removed)", [x for x in rows if x[1] == "AC"][0][4] >= 10)
cols, rows = out["S6"]; chk("S6 AC efficiency computed and < 1", any(x[1] == "AC" and x[5] and 0.5 < x[5] < 1.05 for x in rows))
cols, rows = out["S7"]; ac = [x for x in rows if x[1] == "AC"]; chk("S7 AC preheat takes >15 min, cleared, tax>0", ac and ac[0][4] > 15 and ac[0][5] == "cleared" and ac[0][8] > 0)
print("RESULT:", "ISSUES " + str(fail) if fail else "ALL PASS", f"({len(queries)} sql statements)")
sys.exit(1 if fail else 0)
