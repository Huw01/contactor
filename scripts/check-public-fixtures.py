#!/usr/bin/env python3
import json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LIMIT_KMH = 100.0
PHRASE = "demo data, speed-rescaled"
MS = ("v_dash_ms", "v_real_ms", "v_ms", "vehicle_speed_mps", "speed_mps")
MPH = ("speed_mph",)
KMH = ("speed_kmh", "max_speed_kmh", "avg_speed_kmh", "v_kmh")
SKIP = ("wind", "headwind", "crosswind", "gust")


def kind(key):
    low = key.lower()
    if any(s in low for s in SKIP):
        return None
    if low in KMH or low.endswith("_kmh"):
        return "kmh"
    if low in MPH or low.endswith("_mph"):
        return "mph"
    if low in MS or low.endswith("_ms") or low.endswith("_mps"):
        return "ms"
    return None


def kmh(unit, value):
    if unit == "mph":
        return value * 1.609344
    if unit == "ms":
        return value * 3.6
    return value


def speeds(obj, path="$"):
    found = []
    if isinstance(obj, dict):
        for key, val in obj.items():
            unit = kind(str(key))
            if unit:
                found.extend(numbers(val, unit, path + "." + str(key)))
            else:
                found.extend(speeds(val, path + "." + str(key)))
    elif isinstance(obj, list):
        for i, val in enumerate(obj):
            found.extend(speeds(val, "%s[%d]" % (path, i)))
    return found


def numbers(val, unit, path):
    out = []
    if isinstance(val, bool) or val is None:
        return out
    if isinstance(val, (int, float)):
        if float(val) == float(val):
            out.append((path, kmh(unit, float(val))))
        return out
    if isinstance(val, list):
        for i, item in enumerate(val):
            out.extend(numbers(item, unit, "%s[%d]" % (path, i)))
    elif isinstance(val, dict):
        for key, item in val.items():
            out.extend(numbers(item, unit, path + "." + str(key)))
    return out


def coord_keys(obj):
    bad = []
    if isinstance(obj, dict):
        for key, val in obj.items():
            if str(key).lower() in ("lat", "lon", "latitude", "longitude", "latitude_deg", "longitude_deg"):
                bad.append(str(key))
            else:
                bad.extend(coord_keys(val))
    elif isinstance(obj, list):
        for item in obj:
            bad.extend(coord_keys(item))
    return bad


def trace_text(text):
    low = text.lower()
    return [word for word in ("lat", "lon", "vin", "home") if word in low]


def speed_trips(doc):
    trips = ((doc.get("physics_trips") or {}).get("trips")) or []
    return [t for t in trips if isinstance(t, dict) and isinstance(t.get("series"), dict) and "speed_kmh" in t["series"]]


def label_gaps(doc):
    trips = speed_trips(doc)
    if not trips:
        return []
    gaps = []
    src = doc.get("source") if isinstance(doc.get("source"), dict) else {}
    if src.get("demo_label") != PHRASE:
        gaps.append("source.demo_label")
    phys = doc.get("physics_trips") if isinstance(doc.get("physics_trips"), dict) else {}
    if phys.get("demo_label") != PHRASE:
        gaps.append("physics_trips.demo_label")
    for i, trip in enumerate(trips):
        if trip.get("demo_label") != PHRASE:
            gaps.append("trips[%d].demo_label" % i)
        fit = trip.get("fit") if isinstance(trip.get("fit"), dict) else {}
        if fit and fit.get("demo_label") != PHRASE:
            gaps.append("trips[%d].fit.demo_label" % i)
        for j, point in enumerate(trip.get("pv_points") or []):
            if isinstance(point, dict) and point.get("demo_label") != PHRASE:
                gaps.append("trips[%d].pv_points[%d]" % (i, j))
                break
    graph = doc.get("metagraph") if isinstance(doc.get("metagraph"), dict) else None
    if graph is not None:
        if graph.get("demo_label") != PHRASE:
            gaps.append("metagraph.demo_label")
        for node in graph.get("nodes") or []:
            props = node.get("props") if isinstance(node, dict) else None
            if isinstance(props, dict) and "max_speed_kmh" in props and props.get("demo_label") != PHRASE:
                gaps.append("metagraph trip node")
                break
    return gaps


VIN_OK = re.compile(r"^\*{13}[A-Za-z0-9]{0,4}$")
VENUE = "Central Market"


def dec_places(n):
    s = json.dumps(n)
    if "." not in s:
        return 0
    if "e" in s.lower():
        return 99
    return len(s.split(".", 1)[1])


def geo_problems(doc):
    problems = []

    def walk(o, path):
        if isinstance(o, dict):
            home = o.get("home")
            if isinstance(home, dict) and "lat" in home and "lon" in home:
                la, lo = home.get("lat"), home.get("lon")
                if not (isinstance(la, (int, float)) and isinstance(lo, (int, float)) and not isinstance(la, bool) and abs(la) <= 1 and abs(lo) <= 1):
                    problems.append(path + ".home raw coordinates")
            for key, val in o.items():
                if key == "venue":
                    problems.append(path + ".venue")
                if key in ("vin", "vin_display") and isinstance(val, str) and not VIN_OK.fullmatch(val):
                    problems.append(path + "." + key + " is not a masked VIN")
                if isinstance(val, str) and VENUE in val:
                    problems.append(path + "." + key + " names a venue")
                if key in ("lat", "lon", "latitude", "longitude") and isinstance(val, (int, float)) and not isinstance(val, bool) and dec_places(val) > 5:
                    problems.append("%s.%s has more than 5 decimals" % (path, key))
                if key in ("lat", "lon") and isinstance(val, list):
                    for i, n in enumerate(val):
                        if isinstance(n, (int, float)) and not isinstance(n, bool) and dec_places(n) > 5:
                            problems.append("%s.%s[%d] has more than 5 decimals" % (path, key, i))
                            break
                walk(val, path + "." + str(key))
        elif isinstance(o, list):
            for i, val in enumerate(o):
                walk(val, "%s[%d]" % (path, i))

    walk(doc, "$")
    return problems


def inspect(label, raw, strict):
    failures = []
    if strict:
        banned = trace_text(raw)
        if banned:
            failures.append("%s contains %s" % (label, ",".join(banned)))
    try:
        doc = json.loads(raw)
    except json.JSONDecodeError as exc:
        failures.append("%s is not json (%s)" % (label, exc))
        return failures
    hot = [(path, n) for path, n in speeds(doc) if n > LIMIT_KMH]
    if hot:
        peak = max(n for _, n in hot)
        failures.append("%s peaks at %.1f km/h" % (label, peak))
    if strict and coord_keys(doc):
        failures.append("%s has lat/lon fields" % label)
    if strict and str(label).endswith("legal-speed.json"):
        if not (isinstance(doc, dict) and doc.get("synthetic") is True):
            failures.append("%s is not marked synthetic" % label)
    gaps = label_gaps(doc) if not strict else []
    if not strict:
        for item in geo_problems(doc):
            failures.append("%s %s" % (label, item))
    if gaps:
        failures.append("%s missing %s" % (label, ", ".join(gaps[:6])))
    return failures


def self_check():
    over = speeds({"speed_kmh": [50, 107.4], "wind_speed_kmh": 140, "v_dash_ms": 10})
    peaks = [n for _, n in over]
    assert max(peaks) > LIMIT_KMH
    assert all(n <= LIMIT_KMH or n > 107 for n in peaks)
    assert not any(n > LIMIT_KMH for _, n in speeds({"avg_speed_kmh": 94, "headwind_kmh": 120}))
    assert coord_keys({"track": [{"lat": 1.0, "lon": 2.0}]})
    assert not coord_keys({"x_m": 12.0, "y_m": 4.0, "v_dash_ms": 20})
    assert trace_text('{"lat": 1}') == ["lat"]
    assert trace_text('{"trace": "local-metres", "synthetic": true}') == []
    bare = {"physics_trips": {"trips": [{"series": {"speed_kmh": [40]}, "pv_points": [{}], "fit": {}}]}, "source": {}}
    assert "source.demo_label" in label_gaps(bare)
    labeled = {"source": {"demo_label": PHRASE}, "physics_trips": {"demo_label": PHRASE, "trips": [{"demo_label": PHRASE, "series": {"speed_kmh": [40]}, "fit": {"demo_label": PHRASE}, "pv_points": [{"demo_label": PHRASE}]}]}}
    assert label_gaps(labeled) == []
    assert geo_problems({"vehicle": {"home": {"lat": 49.5, "lon": -84.5}}})
    assert geo_problems({"vehicle": {"home": {"lat": 0.0, "lon": 0.0}}, "vin": "*" * 13 + "0001"}) == []
    assert geo_problems({"stop": "Central Market"})
    assert geo_problems({"lat": 1.123456})
    assert geo_problems({"series": {"lat": [0.1, 1.123456], "lon": [0.1, 0.2]}})
    assert geo_problems({"lat": 1.12345, "lon": -0.2}) == []
    assert geo_problems({"vin": "XP7**********0001"})
    assert geo_problems({"vin_display": "*" * 13 + "0001"}) == []
    poison_geo = inspect("poison-geo", '{"track":[{"lat": 1.0, "lon": 2.0}]}', True)
    assert any("lat/lon" in item for item in poison_geo), poison_geo
    poison_speed = inspect("poison-speed", '{"speed_kmh": 140}', True)
    assert any("km/h" in item for item in poison_speed), poison_speed
    assert inspect("ok-speed", '{"v_kmh": 40, "synthetic": true}', True) == []


def load_json(path):
    return json.loads(open(path).read())


def html_fixtures(path):
    text = open(path).read()
    return re.findall(r'<script type="application/json" id="fixture-data">(.*?)</script>', text, re.S)


def main():
    self_check()
    failures = []
    traces = [
        os.path.join(ROOT, "dashboard/replay/legal-speed.json"),
        os.path.join(ROOT, "dashboard/replay/fixture.json"),
    ]
    blobs = []
    for path in traces:
        blobs.append((path, open(path).read(), True))
    api = os.path.join(ROOT, "dashboard/api/replay-fixture.json")
    blobs.append((api, open(api).read(), False))
    for dirpath, _, names in os.walk(os.path.join(ROOT, "dashboard")):
        for name in names:
            if not name.endswith(".html"):
                continue
            path = os.path.join(dirpath, name)
            for i, raw in enumerate(html_fixtures(path)):
                blobs.append(("%s#fixture-data[%d]" % (path, i), raw, False))
    seen = set()
    for label, raw, strict in blobs:
        if label in seen:
            continue
        seen.add(label)
        shown = os.path.relpath(label, ROOT) if str(label).startswith(ROOT) else label
        failures.extend(inspect(shown, raw, strict))
    if failures:
        print("FAIL  public fixtures stay at or under 100 km/h and replay traces carry no coordinates")
        for line in failures:
            print("  " + line)
        return 1
    print("PASS  public fixtures stay at or under 100 km/h and replay traces carry no coordinates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
