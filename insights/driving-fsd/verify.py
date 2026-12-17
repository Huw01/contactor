#!/usr/bin/env python3
import re, sqlite3, sys, tempfile, os, math, random

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
SRC = os.path.join(REPO, "engine", "src", "store.rs")
VIN = "SYNTHETICVIN000001"
MI = 1.609344
random.seed(7)

schema = re.search(r'SCHEMA_SQL: &str = "(.*?)";', open(SRC).read(), re.S).group(1)
path = os.path.join(tempfile.mkdtemp(prefix="drivefsd-"), "synthetic.db")
db = sqlite3.connect(path)
db.executescript(schema)

def put(ts, name, num=None, txt=None):
    db.execute("INSERT OR IGNORE INTO samples(vin,ts,name,num,txt) VALUES (?,?,?,?,?)", (VIN, ts, name, num, txt))

def simulate(t_start, profile, fsd_until, regen_cap_fn, out_c, ms0, sd0):
    put(t_start - 600, "Gear", txt="ShiftStateP"); put(t_start - 600, "PackVoltage", 61.0); put(t_start - 600, "PackCurrent", 0.0)
    put(t_start, "Gear", txt="ShiftStateD"); put(t_start, "OutsideTemp", out_c); put(t_start, "BatteryHeaterOn", 1.0 if out_c < -5 else 0.0)
    put(t_start, "EnergyRemaining", 55.0); put(t_start, "MilesSinceReset", ms0); put(t_start, "SelfDrivingMilesSinceReset", sd0)
    put(t_start, "GradeEstimatePercent", 0.0)
    t, v, dist_mi, used_wh = t_start, 0.0, 0.0, 0.0
    last_ms, last_sd, last_e = ms0, sd0, 55.0
    for dur, target in profile:
        for _ in range(dur // 5):
            t += 5
            dv = max(-9.0, min(6.0, target - v)) * 0.5
            v = max(0.0, v + dv)
            ms = v / 3.6
            a = (dv / 3.6) / 5.0
            p = 0.5 * 1.2 * 0.6 * ms ** 3 + 0.009 * 2000 * 9.81 * ms + 2000 * 1.04 * a * ms + 800.0
            if p < 0:
                p = p * regen_cap_fn((t - t_start) / 60.0)
            volt = 345.0 - 0.01 * p / 10.0
            amp = -p / volt
            put(t, "PackVoltage", round(volt, 1)); put(t, "PackCurrent", round(amp, 1))
            put(t, "VehicleSpeed", round(v / MI, 1))
            used_wh += p * 5 / 3600.0
            d = ms * 5 / 1609.344
            dist_mi += d
            if dist_mi + ms0 - last_ms >= 1.0:
                last_ms = ms0 + dist_mi; put(t, "MilesSinceReset", round(last_ms, 2))
                share = 0.95 if (t - t_start) < fsd_until else 0.0
                last_sd = last_sd + share * 1.0; put(t, "SelfDrivingMilesSinceReset", round(last_sd, 2))
            if abs((55.0 - used_wh / 1000.0) - last_e) >= 0.2:
                last_e = 55.0 - used_wh / 1000.0; put(t, "EnergyRemaining", round(last_e, 2))
    t += 5
    put(t, "Gear", txt="ShiftStateP"); put(t, "EnergyRemaining", round(55.0 - used_wh / 1000.0, 2))
    return t

cold = lambda m: 0.30 if m < 10 else (0.55 if m < 30 else 0.75)
warm = lambda m: 0.80
city = [(60, 40), (50, 0), (40, 45), (45, 0), (45, 50), (45, 0), (40, 45), (50, 0), (50, 50), (45, 0)] * 3
smooth = [(150, 50), (200, 55), (150, 50), (60, 0)]
hwy = [(120, 110), (60, 100), (300, 115), (60, 40), (120, 110)]
t_a = simulate(1_800_000_000, [(120, 45)] + hwy + [(30, 0)], fsd_until=600, regen_cap_fn=cold, out_c=-12.0, ms0=1000.0, sd0=180.0)
t = t_a
ms, sd = 1020.0, 190.0
t = simulate(t + 3600, hwy, fsd_until=10**6, regen_cap_fn=warm, out_c=4.0, ms0=ms, sd0=sd); ms += 20; sd += 19
for k in range(3):
    t = simulate(t + 3600, city, fsd_until=0, regen_cap_fn=warm, out_c=-2.0 + 3 * k, ms0=ms, sd0=sd); ms += 20
for k in range(3):
    t = simulate(t + 3600, smooth, fsd_until=0, regen_cap_fn=warm, out_c=-2.0 + 3 * k, ms0=ms, sd0=sd); ms += 10
rt = t + 3600
put(rt, "Gear", txt="ShiftStateD"); put(rt + 5, "PackVoltage", 350.0); put(rt + 5, "PackCurrent", -30.0); put(rt + 5, "VehicleSpeed", 3.0)
put(rt + 20, "Gear", txt="ShiftStateR"); put(rt + 25, "PackVoltage", 350.0); put(rt + 25, "PackCurrent", -40.0); put(rt + 25, "VehicleSpeed", 5.0)
put(rt + 60, "Gear", txt="ShiftStateP")
t_c = rt + 100
put(t_c + 3600, "Gear", txt="ShiftStateD"); put(t_c + 3605, "VehicleSpeed", 30.0); put(t_c + 3605, "PackVoltage", 60.4); put(t_c + 3605, "PackCurrent", -2.0)
put(t_c + 4000, "Gear", txt="ShiftStateP")
if "--perf" in sys.argv:
    for k in range(150):
        t = simulate(t + 3600, city if k % 2 else hwy, fsd_until=300 * (k % 3), regen_cap_fn=cold if k % 5 == 0 else warm, out_c=-10.0 + (k % 20), ms0=2000.0 + 20 * k, sd0=300.0 + 5 * k)
db.commit(); db.close()

con = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
text = open(os.path.join(HERE, "queries.sql")).read()
stmts, buf = [], ""
for line in text.splitlines(keepends=True):
    buf += line
    if sqlite3.complete_statement(buf):
        stmts.append(buf.strip()); buf = ""
assert not buf.strip(), "trailing text without a terminating semicolon"
show = "--show" in sys.argv
n_sel, results = 0, {}
import time
for s in stmts:
    t_q = time.time()
    ids = re.findall(r"\[([A-Z]\d[a-z]?)\]", s)
    is_sel = re.sub(r"--.*", "", s).lstrip().upper().startswith(("SELECT", "WITH"))
    try:
        cur = con.execute(s, {"vin": VIN} if ":vin" in s else {})
        if is_sel:
            rows = cur.fetchall(); cols = [d[0] for d in cur.description]
            n_sel += 1; qid = ids[0] if ids else "?"
            results[qid] = (cols, rows)
            print(f"OK  {qid:4} rows={len(rows)} {time.time() - t_q:.2f}s")
            if show:
                print("    ", cols)
                for r in rows[:8]: print("    ", r)
    except Exception as e:
        print("FAIL", ids, e); print(s[:300]); sys.exit(1)
print(f"SQLITE PASS: {n_sel} SELECT queries + {len(stmts) - n_sel} setup statements, DB opened read-only, sqlite {sqlite3.sqlite_version}")
def rows(q): return results[q][1]
assert rows("C0a")[0][0] > 0 and rows("C0a")[0][1] < 0 and "matches the measured" in rows("C0a")[0][2]
assert len(rows("C0b")) >= 8 and all(0.8 < r[5] < 1.2 for r in rows("C0b")), rows("C0b")
assert len(rows("I4a")) >= 8, len(rows("I4a"))
cap = {(r[0], r[1]): r[6] for r in rows("I5a")}
cold = [v for (b, e), v in cap.items() if b.startswith(("a)", "b)"))]
mild = [v for (b, e), v in cap.items() if b.startswith(("c)", "d)", "e)"))]
assert cold and mild and max(cold) < min(mild), cap
assert any(r[0] == "FSD" for r in rows("I1c")) and any(r[0] == "Human" for r in rows("I1c")), rows("I1c")
assert rows("I3a") and rows("I3b"), (rows("I3a"), rows("I3b"))
assert rows("I7b") and rows("I7b")[0][1] > 0, rows("I7b")
con2 = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
assert rows("I6b") and not any(r[0] == "Stopped" and r[3] > 0.3 for r in rows("I6b")), "stopped band must not accrue km"
assert rows("I3c") == [] and rows("I5b") == [], "field-addition queries must be empty until the field is streamed"
assert {r[1] for r in rows("I6a")} >= {"Stopped", "City"} and len(rows("I7a")) >= 8
plan_bad = set()
for s in stmts:
    if not re.sub(r"--.*", "", s).lstrip().upper().startswith(("SELECT", "WITH")):
        continue
    plan = con.execute("EXPLAIN QUERY PLAN " + s, {"vin": VIN} if ":vin" in s else {}).fetchall()
    kids = {}
    for node, parent, _, detail in plan:
        kids.setdefault(parent, []).append((node, detail))
    def below(n):
        for c, d in kids.get(n, []):
            yield d
            yield from below(c)
    qid = (re.findall(r"\[([A-Z]\d[a-z]?)\]", s) or ["?"])[0]
    for node, _, _, detail in plan:
        if re.search(r"USING PRIMARY KEY \(vin=\? AND ts[<>]", detail):
            plan_bad.add((qid, "as-of lookup walks the primary key by ts instead of samples_name_ts"))
        if detail.startswith("CORRELATED") and any("v_step" in d for d in below(node)):
            plan_bad.add((qid, "v_step re-evaluated inside a correlated subquery"))
assert not plan_bad, sorted(plan_bad)
print(f"PLAN PASS: {n_sel} SELECT plans use samples_name_ts for as-of lookups and evaluate v_step without correlated re-scans")
print("BEHAVIOUR PASS: calibration ratio ~1, cold early-trip regen capture < warm, FSD/Human classes, handover found, gated open trip ignored")
