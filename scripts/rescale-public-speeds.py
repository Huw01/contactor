#!/usr/bin/env python3
import json, math, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
VB = 70.0
CAP = 94.0
MASS = 1992.0
GAMMA = 0.04
G = 9.80665
RHO = 1.225
CDA = 0.57
CRR = 0.0095
ETA = 0.9
MEFF = MASS * (1.0 + GAMMA)
FIT_MASS = 2000.0
FIT_GRAV = 9.81


def r1(x):
    return float(f"{x:.1f}")


def r2(x):
    return float(f"{x:.2f}")


def r3(x):
    return float(f"{x:.3f}")


def r5(x):
    return float(f"{x:.5f}")


def squash(v, peak):
    if peak <= CAP or v <= VB:
        return min(v, CAP)
    k = (CAP - VB) / (peak - VB)
    return min(CAP, VB + (v - VB) * k)


def lerp(a, b, u):
    return a + (b - a) * u


def at(xs, ys, x):
    if x <= xs[0]:
        return ys[0]
    if x >= xs[-1]:
        return ys[-1]
    lo, hi = 0, len(xs) - 1
    while hi - lo > 1:
        mid = (lo + hi) // 2
        if xs[mid] <= x:
            lo = mid
        else:
            hi = mid
    span = xs[hi] - xs[lo]
    u = 0.0 if span <= 0 else (x - xs[lo]) / span
    return lerp(ys[lo], ys[hi], u)


def faero(v):
    return 0.5 * RHO * CDA * v * abs(v)


def road_w(v_ms, a, grade):
    vv = max(v_ms, 1.0)
    return vv * (MEFF * a + faero(v_ms) + CRR * MASS * G + MASS * G * grade)


def aux_series(t, v_kmh, p_kw, elev):
    out = []
    n = len(t)
    for i in range(n):
        if i == 0 or i == n - 1:
            a, grade = 0.0, 0.0
        else:
            dt = t[i + 1] - t[i - 1]
            a = ((v_kmh[i + 1] - v_kmh[i - 1]) / 3.6) / dt if dt else 0.0
            ds = 0.5 * ((v_kmh[i + 1] + v_kmh[i - 1]) / 3.6) * dt
            de = elev[i + 1] - elev[i - 1]
            grade = de / ds if ds > 1.0 else 0.0
        out.append(p_kw[i] * 1000.0 - road_w(v_kmh[i] / 3.6, a, grade))
    return out


def warp(t, v):
    peak = max(v)
    vn = [squash(x, peak) for x in v]
    tn = [0.0]
    dist = 0.0
    for i in range(1, len(t)):
        dt_old = t[i] - t[i - 1]
        ds = max(0.0, 0.5 * ((v[i - 1] + v[i]) / 3.6) * dt_old)
        dist += ds
        vavg = 0.5 * (vn[i - 1] + vn[i]) / 3.6
        dt = ds / vavg if vavg >= 1.0 else dt_old
        tn.append(tn[-1] + dt)
    return tn, vn, dist


def resample(tn, columns, step=10.0):
    last = tn[-1]
    grid = [0.0]
    while grid[-1] + step <= last + 1e-6:
        grid.append(grid[-1] + step)
    if grid[-1] < last - 1.0:
        grid.append(last)
    out = {name: [] for name in columns}
    out["t"] = []
    for T in grid:
        out["t"].append(T)
        for name, ys in columns.items():
            out[name].append(at(tn, ys, T))
    return out


def battery_kwh(t, p_kw):
    total = 0.0
    cum = [0.0]
    for i in range(1, len(t)):
        dt = t[i] - t[i - 1]
        p = 0.5 * (p_kw[i - 1] + p_kw[i]) * 1000.0
        batt = p / ETA if p >= 0.0 else p * ETA
        total += batt * dt / 3_600_000.0
        cum.append(total)
    return total, cum


def linfit(xs, ys):
    n = len(xs)
    if n < 3:
        return None
    mx = sum(xs) / n
    my = sum(ys) / n
    sxx = sum((x - mx) ** 2 for x in xs)
    if sxx < 1e-9:
        return None
    b = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx
    a = my - b * mx
    sst = sum((y - my) ** 2 for y in ys)
    sse = sum((y - (a + b * x)) ** 2 for x, y in zip(xs, ys))
    r2 = 1.0 - sse / sst if sst > 1e-9 else 0.0
    return a, b, r2


def retarget_pv(trip, peak):
    pts = trip.get("pv_points") or []
    fit = trip.get("fit") or {}
    if not pts or "cda_m2" not in fit:
        return
    rho = trip.get("avg_air_density_kg_m3") or 1.25
    cda = fit["cda_m2"]
    slope = cda * rho / (2.0 * ETA)
    head = (trip.get("avg_headwind_kmh") or 0.0) / 3.6
    for p in pts:
        v_old = p["v_kmh"]
        v_new = squash(v_old, peak)
        va_old = v_old / 3.6 + head
        va_new = v_new / 3.6 + head
        va2_old = va_old * abs(va_old)
        va2_new = va_new * abs(va_new)
        p["v_kmh"] = r1(v_new)
        p["v2_ms2"] = r1((v_new / 3.6) ** 2)
        p["va2_ms2"] = r1(va2_new)
        p["p_over_v_n"] = r1(p["p_over_v_n"] + slope * (va2_new - va2_old))
    def solve(sel):
        got = linfit([p["va2_ms2"] for p in sel], [p["p_over_v_n"] for p in sel])
        if not got:
            return None
        a, b, r2 = got
        return 2.0 * b * ETA / rho, a * ETA / (FIT_MASS * FIT_GRAV), r2
    clean = [p for p in pts if p.get("clean")]
    allp = pts
    sc = solve(clean)
    sa = solve(allp)
    if sc:
        fit["cda_m2"] = r3(sc[0])
        fit["crr"] = r5(sc[1])
        fit["r2"] = r3(sc[2])
    if sa and sc and sc[1]:
        fit["all_points_cda_m2"] = r3(sa[0])
        fit["all_points_crr"] = r5(sa[1])
        fit["heater_bias_pct_crr"] = r1((sa[1] - sc[1]) / sc[1] * 100.0)
    n_clean = len(clean)
    r2 = fit.get("r2") or 0.0
    if n_clean < 10 or sc is None:
        fit["quality"] = "insufficient"
    elif n_clean >= 30 and r2 >= 0.6:
        fit["quality"] = "good"
    else:
        fit["quality"] = "weak"


def close_decomp(decomp, wh, v_old, v_new):
    if not isinstance(decomp, dict):
        return
    def mean_sq(xs):
        ys = [x for x in xs if x > 5.0]
        if not ys:
            return 1.0
        return sum(y * y for y in ys) / len(ys)
    def mean(xs):
        ys = [x for x in xs if x > 5.0]
        if not ys:
            return 1.0
        return sum(ys) / len(ys)
    aero = mean_sq(v_new) / mean_sq(v_old)
    hvac = mean(v_old) / mean(v_new)
    for key in ("aero_still_air_ref", "aero_air_density_delta", "aero_headwind_delta"):
        if isinstance(decomp.get(key), (int, float)):
            decomp[key] = r2(decomp[key] * aero)
    if isinstance(decomp.get("hvac_pack_heat"), (int, float)):
        decomp["hvac_pack_heat"] = r2(decomp["hvac_pack_heat"] * hvac)
    resid = decomp.get("residual_wh_km") if isinstance(decomp.get("residual_wh_km"), (int, float)) else 0.0
    parts = ["rolling", "aero_still_air_ref", "aero_air_density_delta", "aero_headwind_delta", "hvac_pack_heat", "grade_kinetic_net"]
    known = [k for k in parts if isinstance(decomp.get(k), (int, float))]
    drive = r2(wh - resid - sum(decomp[k] for k in known))
    if drive < 0.0:
        scale = (wh - resid) / sum(decomp[k] for k in known) if known and sum(decomp[k] for k in known) else 1.0
        for k in known:
            decomp[k] = r2(decomp[k] * scale)
        drive = r2(wh - resid - sum(decomp[k] for k in known))
    if isinstance(decomp.get("drivetrain_regen_loss"), (int, float)):
        decomp["drivetrain_regen_loss"] = drive
    decomp["total_wh_km"] = r2(wh)
    decomp["residual_wh_km"] = r2(resid)


def retarget_trip(trip):
    series = trip["series"]
    t = [float(x) for x in series["t_s"]]
    v = [float(x) for x in series["speed_kmh"]]
    peak = max(v)
    if peak <= 100.0:
        return {"peak_old": peak, "peak_new": peak, "skipped": True}
    p_kw = [float(x) for x in series["power_kw"]]
    elev = [float(x) for x in series["elevation_m"]]
    aux = aux_series(t, v, p_kw, elev)
    tn, vn, dist_m = warp(t, v)
    cols = {"v": vn, "aux": aux, "elev": elev}
    for key in ("lat", "lon", "soc_pct"):
        if key in series and isinstance(series[key], list) and len(series[key]) == len(t):
            cols[key] = [float(x) for x in series[key]]
    heater = series.get("heater_on")
    if isinstance(heater, list) and len(heater) == len(t):
        cols["heat"] = [1.0 if x else 0.0 for x in heater]
    grid = resample(tn, cols)
    n = len(grid["t"])
    speed = [r1(x) for x in grid["v"]]
    for i, s in enumerate(speed):
        if s > CAP:
            speed[i] = CAP
    elev_n = [r1(x) for x in grid["elev"]]
    power = []
    for i in range(n):
        if i == 0 or i == n - 1:
            a, grade = 0.0, 0.0
        else:
            dt = grid["t"][i + 1] - grid["t"][i - 1]
            a = ((speed[i + 1] - speed[i - 1]) / 3.6) / dt if dt else 0.0
            ds = 0.5 * ((speed[i + 1] + speed[i - 1]) / 3.6) * dt
            de = elev_n[i + 1] - elev_n[i - 1]
            grade = de / ds if ds > 1.0 else 0.0
        power.append(road_w(speed[i] / 3.6, a, grade) + grid["aux"][i])
    power_kw = [r2(p / 1000.0) for p in power]
    drop = (trip.get("start_soc") or 0) - (trip.get("end_soc") or 0)
    pack = trip["energy_used_kwh"] / (drop / 100.0) if drop > 0.5 and trip.get("energy_used_kwh") else 75.0
    _, cum = battery_kwh(grid["t"], power_kw)
    start = trip.get("start_soc") or 70.0
    soc = [r1(start - c / pack * 100.0) for c in cum]
    energy = r3(cum[-1])
    t_last = int(round(grid["t"][-1]))
    t_s = [int(round(x)) for x in grid["t"]]
    for i in range(1, len(t_s)):
        if t_s[i] <= t_s[i - 1]:
            t_s[i] = t_s[i - 1] + 1
    t_last = t_s[-1]
    dist_km = r2(dist_m / 1000.0)
    dur_min = r1(t_last / 60.0)
    avg = r1(dist_km / (t_last / 3600.0)) if t_last else trip.get("avg_speed_kmh")
    series["t_s"] = t_s
    series["speed_kmh"] = speed
    series["power_kw"] = power_kw
    series["elevation_m"] = elev_n
    if "soc_pct" in series:
        series["soc_pct"] = soc
    if "heat" in grid and "heater_on" in series:
        series["heater_on"] = [x >= 0.5 for x in grid["heat"]]
    for key in ("lat", "lon"):
        if key in grid and key in series:
            series[key] = [r5(x) for x in grid[key]]
    trip["distance_km"] = dist_km
    trip["duration_min"] = dur_min
    trip["ended_ts"] = trip["started_ts"] + t_last
    trip["avg_speed_kmh"] = avg
    trip["energy_used_kwh"] = energy
    trip["wh_per_km"] = r1(energy * 1000.0 / dist_km) if dist_km else trip.get("wh_per_km")
    trip["end_soc"] = soc[-1]
    old_dur = (t[-1] or 1)
    if trip.get("planned_duration_min"):
        trip["planned_duration_min"] = r1(trip["planned_duration_min"] * (t_last / old_dur))
    if trip.get("planned_distance_km"):
        old_dist = dist_m / 1000.0
        stored = trip["planned_distance_km"]
        trip["planned_distance_km"] = r2(stored * (dist_km / (sum(0.5 * ((v[i] + v[i + 1]) / 3.6) * (t[i + 1] - t[i]) for i in range(len(t) - 1)) / 1000.0 or 1)))
    close_decomp(trip.get("decomposition"), trip["wh_per_km"], v, speed)
    retarget_pv(trip, peak)
    return {
        "id": trip.get("trip_id"),
        "peak_old": round(peak, 2),
        "peak_new": max(speed),
        "n": n,
        "dist_km": dist_km,
        "dur_min": dur_min,
        "avg": avg,
        "energy": energy,
        "soc": (soc[0], soc[-1]),
        "power": (min(power_kw), max(power_kw)),
        "quality": (trip.get("fit") or {}).get("quality"),
        "cda": (trip.get("fit") or {}).get("cda_m2"),
        "r2": (trip.get("fit") or {}).get("r2"),
        "residual": (trip.get("decomposition") or {}).get("residual_wh_km"),
        "drive": (trip.get("decomposition") or {}).get("drivetrain_regen_loss"),
        "plan_km": trip.get("planned_distance_km"),
        "plan_min": trip.get("planned_duration_min"),
    }


def sync_metagraph(doc, before):
    nodes = ((doc.get("metagraph") or {}).get("nodes")) or []
    trips = {t["trip_id"]: t for t in doc["physics_trips"]["trips"] if isinstance(t, dict) and t.get("trip_id") and isinstance(t.get("series"), dict)}
    for node in nodes:
        props = node.get("props") or {}
        trip = trips.get(props.get("trip_id") or node.get("id"))
        if not trip:
            continue
        for key in ("distance_km", "duration_min", "avg_speed_kmh", "energy_used_kwh", "wh_per_km", "end_soc"):
            if key in props and key in trip:
                props[key] = trip[key]
        if "max_speed_kmh" in props:
            props["max_speed_kmh"] = max(trip["series"]["speed_kmh"])


def stack_at(temp, v_kmh=95.0):
    v = v_kmh / 3.6
    rho = 101000.0 / (287.05 * (temp + 273.15))
    crr = 0.0092 * (1.0 + 0.0075 * max(0.0, 15.0 - temp))
    roll = crr * FIT_MASS * FIT_GRAV / 3.6
    aero = 0.5 * rho * 0.58 * v * abs(v) / 3.6
    heat = (350.0 + max(0.0, min(1.0, (18.0 - temp) / 38.0)) * 3200.0) / v_kmh
    heat += max(0.0, min(1.0, (5.0 - temp) / 25.0)) * 700.0 / v_kmh
    cold = max(0.0, (10.0 - temp) / 30.0) * 6.0
    drive = (roll + aero) * (1.0 / ETA - 1.0) + cold
    total = (roll + aero) / ETA + heat + cold
    return {
        "temp_c": temp,
        "rolling_wh_km": r1(roll / ETA),
        "aero_wh_km": r1(aero / ETA),
        "hvac_pack_heat_wh_km": r1(heat),
        "drivetrain_regen_loss_wh_km": r1(drive - (roll + aero) * (1.0 / ETA - 1.0)),
        "total_wh_km": r1(total),
    }


PHRASE = "demo data, speed-rescaled"


def label_doc(doc):
    trips = ((doc.get("physics_trips") or {}).get("trips")) or []
    speed_trips = [t for t in trips if isinstance(t, dict) and isinstance(t.get("series"), dict) and "speed_kmh" in t["series"]]
    if not speed_trips:
        return
    src = doc.get("source")
    if isinstance(src, dict):
        src["demo_label"] = PHRASE
    phys = doc.get("physics_trips")
    if isinstance(phys, dict):
        phys["demo_label"] = PHRASE
    for trip in speed_trips:
        trip["demo_label"] = PHRASE
        if isinstance(trip.get("fit"), dict):
            trip["fit"]["demo_label"] = PHRASE
        for point in trip.get("pv_points") or []:
            if isinstance(point, dict):
                point["demo_label"] = PHRASE
    graph = doc.get("metagraph")
    if isinstance(graph, dict):
        graph["demo_label"] = PHRASE
        for node in graph.get("nodes") or []:
            props = node.get("props") if isinstance(node, dict) else None
            if isinstance(props, dict) and "max_speed_kmh" in props:
                props["demo_label"] = PHRASE


def retarget_doc(doc):
    trips = ((doc.get("physics_trips") or {}).get("trips")) or []
    reports = []
    old_peaks = []
    for trip in trips:
        series = trip.get("series") or {}
        if "speed_kmh" not in series:
            continue
        old_peaks.append(max(series["speed_kmh"]))
        reports.append(retarget_trip(trip))
    phys = doc.get("physics_trips") or {}
    rows = phys.get("winter_stack") or []
    if rows and isinstance(rows[0], dict) and "temp_c" in rows[0]:
        phys["winter_stack"] = [stack_at(float(row["temp_c"])) for row in rows]
    if doc.get("metagraph"):
        sync_metagraph(doc, old_peaks)
    label_doc(doc)
    return reports


def dump(doc):
    return json.dumps(doc, separators=(",", ":"), ensure_ascii=True)


def patch_html(path, doc):
    text = open(path).read()
    pat = re.compile(r'(<script type="application/json" id="fixture-data">)(.*?)(</script>)', re.S)
    found = pat.search(text)
    if not found:
        return False
    text = pat.sub(lambda m: m.group(1) + dump(doc) + m.group(3), text, count=1)
    open(path, "w").write(text)
    return True


def main():
    write = "--write" in sys.argv
    api_path = os.path.join(ROOT, "dashboard/api/replay-fixture.json")
    api = json.loads(open(api_path).read())
    print("api", json.dumps(retarget_doc(api)))
    pages = []
    for rel in ("dashboard/consumer/index.html", "dashboard/wiki/index.html"):
        path = os.path.join(ROOT, rel)
        text = open(path).read()
        m = re.search(r'<script type="application/json" id="fixture-data">(.*?)</script>', text, re.S)
        if not m:
            continue
        doc = json.loads(m.group(1))
        speed_trips = [t for t in ((doc.get("physics_trips") or {}).get("trips") or []) if isinstance(t, dict) and isinstance(t.get("series"), dict) and "speed_kmh" in t["series"]]
        if not speed_trips:
            print(rel, "no speed series")
            continue
        print(rel, json.dumps(retarget_doc(doc)))
        pages.append((path, doc))
    if not write:
        return 0
    open(api_path, "w").write(dump(api))
    cock = os.path.join(ROOT, "dashboard/cockpit/index.html")
    cock_text = open(cock).read()
    pat = re.compile(r'(<script type="application/json" id="fixture-data">)(.*?)(</script>)', re.S)
    cock_text = pat.sub(lambda m: m.group(1) + dump(api) + m.group(3), cock_text, count=1)
    open(cock, "w").write(cock_text)
    for path, doc in pages:
        patch_html(path, doc)
    print("wrote", api_path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
