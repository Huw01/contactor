#!/usr/bin/env python3
import json, re, sqlite3, sys, tempfile, os, time, pathlib

HERE = pathlib.Path(__file__).resolve().parent
SRC = HERE.parents[1] / "engine" / "src"
VIN = "5YJ-TEST-VIN"

def schema():
    t = (SRC / "store.rs").read_text()
    m = re.search(r'SCHEMA_SQL: &str = "(.*?)";', t, re.S)
    return m.group(1)

def blocks(path, marker):
    out, cur = [], None
    for line in pathlib.Path(path).read_text().splitlines():
        if line.startswith(marker):
            cur = {"head": line[len(marker):].strip(), "lines": []}
            out.append(cur)
        elif cur is not None:
            cur["lines"].append(line)
    for b in out:
        b["id"] = b["head"].split("|")[0].strip()
        b["status"] = b["head"].split("|")[-1].strip()
        b["sql"] = "\n".join(b["lines"]).strip()
    return out

def mkdb(path):
    db = sqlite3.connect(path)
    db.executescript(schema())
    return db

def fit_hour(ts, span):
    rem = ts % 3600
    if rem + span < 3600:
        return ts
    return ts - rem + 3600 - span - 1

def seed(db):
    N = int(time.time())
    def s(ts, name, num=None, txt=None, lat=None, lon=None, resend=0):
        db.execute("INSERT OR IGNORE INTO samples(vin,ts,name,num,txt,lat,lon,resend) VALUES (?,?,?,?,?,?,?,?)", (VIN, ts, name, num, txt, lat, lon, resend))
    def ev(ts, status, ni):
        body = json.dumps({"ConnectionID": "x", "NetworkInterface": ni, "Status": status})
        db.execute("INSERT INTO events(vin,ts,kind,body) VALUES (?,?,?,?)", (VIN, ts, "connectivity", body))
    D = 86400
    HOME = (12.345, -67.890)
    s(N - 12*D, "Version", txt="2026.44.1 abc123")
    s(N - 8*D, "Version", txt="2026.44.25 def456")
    t = N - 3*D
    s(t, "PackVoltage", 60.46); s(t+2, "PackVoltage", 250.0); s(t+2, "PackCurrent", 0.4); s(t+4, "PackVoltage", 359.59)
    s(t+10, "Gear", txt="ShiftStateD"); s(t+20, "VehicleSpeed", 20.0); s(t+60, "VehicleSpeed", 31.0); s(t+90, "Soc", 80.0)
    s(t+100, "Location", lat=HOME[0], lon=HOME[1])
    t = N - 2*D
    s(t, "PackVoltage", 60.1); s(t+20, "PackVoltage", 250.0); s(t+20, "PackCurrent", 0.0); s(t+40, "PackVoltage", 280.0); s(t+40, "PackCurrent", 0.0); s(t+50, "PackVoltage", 355.0)
    s(t+55, "Gear", txt="ShiftStateD")
    t = N - 2*D + 7200
    s(t, "PackVoltage", 61.0); s(t+5, "PackVoltage", 260.0); s(t+5, "PackCurrent", 0.1); s(t+300, "PackVoltage", 60.2)
    t = N - 2*D + 40000
    s(t, "PackVoltage", 60.9); s(t+3, "PackVoltage", 352.0); s(t+10, "DetailedChargeState", txt="DetailedChargeStateCharging"); s(t+20, "DCChargingPower", 7.0)
    base = fit_hour(N - 2*D + 20000, 99 * 20)
    for i in range(100):
        for nm in ("Soc", "PackCurrent", "InsideTemp"):
            s(base + i*20, nm, 50.0 + i*0.01, resend=1)
    t = N - D + 600
    s(t, "VehicleSpeed", 30.0); s(t+5, "PackVoltage", 60.2)
    t = N - D + 5000
    s(t, "PackVoltage", 61.4); s(t+30, "Soc", 70.0); s(t+120, "OutsideTemp", -9.0); s(t+180, "Soc", 70.0)
    t = N - 36*3600
    s(t, "PackVoltage", 352.0); s(t+10, "PackCurrent", 3.0); s(t+1210, "Soc", 60.0)
    t2 = N - 34*3600
    s(t2, "PackVoltage", 60.3); s(t2+3600, "Soc", 60.0)
    t3 = N - 30*3600
    s(t3, "PackVoltage", 351.0); ev(t3+60, "DISCONNECTED", "cellular"); s(t3+900, "Soc", 55.0)
    for i in range(0, 880, 20): s(t3+10+i, "Soc", 56.0, resend=1)
    t4 = N - 28*3600
    s(t4, "PackVoltage", 351.0); ev(t4+60, "DISCONNECTED", "cellular"); s(t4+900, "Soc", 54.0)
    for i in range(0, 200, 20): s(t4+10+i, "Soc", 56.5, resend=1)
    base2 = fit_hour(N - 5*3600, 99 * 20)
    for i in range(100):
        for nm in ("Soc", "PackCurrent", "InsideTemp"):
            s(base2 + i*20, nm, 50.0 + i*0.01, resend=1)
    for k in range(3):
        c0 = N - (20 - k)*3600
        s(c0 - 30, "Location", lat=HOME[0], lon=HOME[1])
        ev(c0, "CONNECTED", "cellular"); ev(c0 + 300 + k, "DISCONNECTED", "")
    w0 = N - 12*3600; ev(w0, "CONNECTED", "wifi"); ev(w0 + 4000, "DISCONNECTED", "wifi")
    ev(N - 6*3600, "CONNECTED", ""); ev(N - 6*3600, "DISCONNECTED", "")
    ev(N - 600, "CONNECTED", "cellular")
    db.execute("INSERT INTO events(vin,ts,kind,body) VALUES (?,?,?,?)", (VIN, N - 3600, "errors", '{"_list": [{"Name": "unsupported_field"}]}'))
    t0 = db.execute("SELECT CAST(strftime('%s', date('now','localtime', CASE WHEN time('now','localtime') >= '21:00:00' THEN '+0 day' ELSE '-1 day' END) || ' 21:00:00', 'utc') AS INTEGER)").fetchone()[0]
    s(t0 - 1800, "EnergyRemaining", 50.0); s(t0 - 1800, "Soc", 80.0); s(t0 - 1800, "Gear", txt="ShiftStateP")
    s(N - 600, "EnergyRemaining", 49.6); s(N - 600, "Soc", 79.2); s(N - 600, "PackVoltage", 60.8)
    s(N - 600, "InsideTemp", 12.0); s(N - 600, "OutsideTemp", -8.0); s(N - 600, "RatedRange", 200.0); s(N - 600, "DetailedChargeState", txt="DetailedChargeStateDisconnected")
    s(t0 + 3600, "OutsideTemp", -7.0)
    db.execute("INSERT OR REPLACE INTO state VALUES (?,?)", (VIN, json.dumps({"gear": "D", "trip": {"id": "trip-x", "start": N - 20*3600}, "park": {"id": "park-x", "start": N - 21*3600},
        "charge": None, "prev": None, "last_snapshot": N - 9*3600, "loc": [12.345, -67.890], "charge_state": "Disconnected"})))
    s(N - 3600, "NominalFullPackEnergyKwh", 62.78)
    db.execute("INSERT OR REPLACE INTO meta VALUES ('follow:/var/log/server.log', '12345')")
    db.commit()
    return N

def run(db, blks, label):
    res = {}
    for b in blks:
        try:
            cur = db.execute(b["sql"])
            cols = [c[0] for c in cur.description]
            rows = cur.fetchall()
            res[b["id"]] = [dict(zip(cols, r)) for r in rows]
            print(f"  {label} {b['id']:<4} OK  rows={len(rows):<4} cols={len(cols)}  [{b['status']}]")
        except Exception as e:
            print(f"  {label} {b['id']:<4} FAIL {e}")
            res[b["id"]] = None
    return res

failures = []
def check(name, ok):
    print(("  PASS " if ok else "  FAIL ") + name)
    if not ok: failures.append(name)

def main():
    sql = blocks(HERE / "queries.sql", "-- ==== ")
    print(f"SQLite {sqlite3.sqlite_version}; {len(sql)} SQL queries; schema from {SRC/'store.rs'}")
    td = tempfile.mkdtemp(prefix="ops-anomalies-")
    empty = mkdb(os.path.join(td, "empty.db"))
    r0 = run(empty, sql, "empty")
    check("all SQL queries execute on an empty DB", all(v is not None for v in r0.values()))
    check("B4 on an empty DB: all_clear and no WARN", r0["B4"] and any(x["code"] == "all_clear" for x in r0["B4"]) and not any(x["sev"] == "WARN" for x in r0["B4"]))
    db = mkdb(os.path.join(td, "seed.db")); N = seed(db)
    r = run(db, sql, "seed ")
    check("all SQL queries execute on the seeded DB", all(v is not None for v in r.values()))
    g = lambda q: r[q] or []
    check("S1a projects the open month and flags a budget state", any(x["budget_flag"] in ("OK", "AMBER", "RED") for x in g("S1a")))
    check("S1b ranks fields by signal volume", len(g("S1b")) >= 5 and g("S1b")[0]["signals"] >= g("S1b")[-1]["signals"])
    check("S1c counts a wifi session, a blip and an open session", any(x["interface"] == "wifi" for x in g("S1c")) and sum(x["blips_le_5s"] for x in g("S1c")) >= 1 and sum(x["open_or_unpaired"] for x in g("S1c")) >= 1)
    purposes = {x["purpose"] for x in g("S1d")}
    check("S1d classifies drive, charge and idle_short_wake wakes", {"drive", "charge", "idle_short_wake"} <= purposes)
    check("S1d prices only idle short wakes at 0.02", all((x["if_ours_usd"] == 0.02) == (x["purpose"] == "idle_short_wake") for x in g("S1d")))
    check("S1e rolls up wakes with wakes_ours = 0", g("S1e") and all(x["wakes_ours"] == 0 for x in g("S1e")) and sum(x["idle_short_wakes"] for x in g("S1e")) >= 1)
    a = g("S2a"); check("S2a splits the three voltage bands", sum(x["open_bus_lt200"] for x in a) >= 4 and sum(x["ramp_200_330"] for x in a) >= 3 and sum(x["nominal_ge330"] for x in a) >= 3)
    verd = {x["verdict"] for x in g("S2b")}
    check("S2b finds an OBSERVED_OK ramp and a SLOW ramp", {"OBSERVED_OK", "SLOW"} <= verd)
    check("S2b measures the day -3 ramp as 4 s (60.46 -> 359.59)", any(x["ramp_s"] == 4 and abs(x["nominal_v"] - 359.59) < 1e-6 for x in g("S2b")))
    check("S2c flags the aborted precharge FELL_BACK_TO_OPEN", any(x["verdict"] == "FELL_BACK_TO_OPEN" for x in g("S2c")))
    check("S2d flags OPEN_BUS_WHILE_MOVING and not the day -3 closed-bus drive", any(x["verdict"] == "OPEN_BUS_WHILE_MOVING" for x in g("S2d")) and all(x["pack_v"] < 200 for x in g("S2d")))
    check("S2e returns 0 rows today (BMSState not streamed)", g("S2e") == [])
    db.execute("INSERT INTO samples(vin,ts,name,num,txt,lat,lon,resend) VALUES (?,?,?,?,?,?,?,0)", (VIN, N - 5, "BMSState", None, "BMSStateFault", None, None))
    check("S2e fires once BMSState=Fault exists", len(db.execute(sql[[b['id'] for b in sql].index('S2e')]['sql']).fetchall()) == 1)
    db.execute("DELETE FROM samples WHERE name='BMSState'")
    check("S3a reports cellular and wifi minutes", any(x["wifi_min"] > 0 for x in g("S3a")) and any(x["cellular_min"] > 0 for x in g("S3a")))
    hs = g("S3b"); check("S3b finds the HOME grid cell as a HOTSPOT with the engine place_id format", any(x["place_id"] == "loc-12.345_-67.890" and x["verdict"] == "HOTSPOT" and x["drops"] >= 3 for x in hs))
    gv = {x["verdict"] for x in g("S3c")}
    check("S3c separates sleep / silent_hole / recovered / partial overflow", {"sleep", "silent_hole", "recovered_by_resend", "partial_overflow_suspect"} <= gv)
    check("S3d marks the 300-row resend hour as BURST", any(x["verdict"] == "BURST" and x["resend_rows"] >= 300 for x in g("S3d")))
    check("S3e flags trip+park both open", any(x["verdict"] == "ILLEGAL_TRIP_AND_PARK_OPEN" for x in g("S3e")))
    check("S3f lists the follow cursor", g("S3f") and g("S3f")[0]["offset_bytes"] == "12345")
    check("S4a finds both firmware versions and the change", [x["to_version"] for x in g("S4a")] == ["2026.44.25", "2026.44.1"] and g("S4a")[0]["from_version"] == "2026.44.1")
    check("S4b reports a complete 7-day OTA window", g("S4b") and g("S4b")[0]["window_status"] == "complete" and g("S4b")[0]["signals_after_7d"] > 0)
    names = {x["name"] for x in g("B1")}
    check("B1 returns SoC, range km and the HV band", {"Soc", "rated_range_km", "hv_band"} <= names)
    km = [x for x in g("B1") if x["name"] == "rated_range_km"]; check("B1 converts 200 mi to 321.9 km", km and abs(km[0]["num"] - 321.9) < 0.1)
    hv = [x for x in g("B1") if x["name"] == "hv_band"]; check("B1 labels 60.8 V as OPEN_BUS", hv and hv[0]["txt"].startswith("OPEN_BUS"))
    b2 = g("B2"); check("B2 computes a VALID_PASSIVE_SOAK drain of 0.4 kWh", b2 and b2[0]["verdict"] == "VALID_PASSIVE_SOAK" and abs(b2[0]["drain_kwh"] - 0.4) < 1e-6)
    codes = {x["code"] for x in g("B4")}
    print("  B4 codes:", sorted(codes)); check("B4 reports open-bus-while-moving, resend burst, blips, state and budget rows", {"open_bus_while_moving", "resend_burst", "link_blips_le_5s", "open_episode_state", "signals_24h"} <= codes)
    check("B4 never says all_clear while a WARN fired", not ("all_clear" in codes and any(x["sev"] == "WARN" for x in g("B4"))))
    bad = [b["id"] for b in sql if re.search(r"\b(INSERT|UPDATE|DELETE|DROP|ALTER|CREATE|REPLACE|PRAGMA|ATTACH)\b", re.sub(r"--.*", "", b["sql"]), re.I)]
    print("  read-only offenders:", bad); check("no SQL query writes (read-only)", not bad)
    lint_cypher()
    print("\nRESULT:", "PASS" if not failures else f"ISSUES ({len(failures)}): " + "; ".join(failures))
    return 0 if not failures else 1

def lint_cypher():
    src = "\n".join(p.read_text() for p in SRC.glob("*.rs"))
    labels = set(re.findall(r'"((?:Trip|ParkSession|ChargeSession|Vehicle|Place|WeatherObservation|BatterySnapshot|FirmwareVersion))"', src)) | set(re.findall(r"\(\w*:([A-Z][A-Za-z]+)[ {)]", src))
    rels = set(re.findall(r"\[:([A-Z_]+(?:\|[A-Z_]+)*)\]", src)) | set(re.findall(r'"([A-Z][A-Z_]{3,})"', src)) | {"ON_FIRMWARE", "HAS_BATTERY_SNAPSHOT"}
    rels = {x for r_ in rels for x in r_.split("|")}
    props = set(re.findall(r'"([a-z][a-z0-9_]+)":', src)) | set(re.findall(r"\b\w+\.([a-z][a-z0-9_]+)\s*=", src)) | set(re.findall(r'insert\("([a-z][a-z0-9_]+)"', src)) | {"synthetic", "ts", "started_at", "ended_at", "first_seen_at", "created_at", "status",
            "version", "vin", "trip_id", "park_id", "session_id", "snapshot_id", "place_id", "obs_id", "name", "kind", "location", "radius_m", "track", "track_points", "model", "factory", "hw_version"}
    cy = blocks(HERE / "queries.cypher", "// ==== ")
    print(f"\nCypher static lint: {len(cy)} queries; labels={sorted(labels)}; {len(rels)} rel types; {len(props)} property names from src")
    cyfuncs = {"round", "count", "sum", "avg", "max", "min", "collect", "size", "floor", "abs", "coalesce", "toInteger", "labels", "percentileCont", "datetime", "duration", "any", "range", "date", "type"}
    for b in cy:
        text = "\n".join(l for l in b["lines"] if not l.strip().startswith("//"))
        tagged = "Needs Schema/Field Addition" in "\n".join(b["lines"])
        bad_l = sorted({x for x in re.findall(r"\(\w*:([A-Z][A-Za-z]+)", text) + re.findall(r"\be:([A-Z][A-Za-z]+)", text) if x not in labels})
        bad_r = sorted({x for grp in re.findall(r"\[\w*:([A-Z_|]+)", text) for x in grp.split("|") if x not in rels})
        used = set(re.findall(r"\b(?:s|t|u|p|e|c|o|fw|a|b|x)\.([a-z][a-z0-9_]*)", text))
        bad_p = sorted(p for p in used if p not in props)
        balanced = text.count("(") == text.count(")") and text.count("{") == text.count("}") and text.count("[") == text.count("]")
        ok = not bad_l and not bad_r and (not bad_p or tagged) and balanced and text.strip().endswith(";")
        print(f"  cypher {b['id']:<4} {'OK ' if ok else 'FAIL'} labels_bad={bad_l} rels_bad={bad_r} props_bad={bad_p}{' (tagged Needs Schema)' if tagged and bad_p else ''} balanced={balanced}")
        check(f"cypher {b['id']} uses only schema that exists (or is tagged)", ok)

if __name__ == "__main__":
    sys.exit(main())
