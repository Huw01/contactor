#!/usr/bin/env python3
import json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LIMIT_KMH = 100.0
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
        if strict:
            banned = trace_text(raw)
            if banned:
                failures.append("%s contains %s" % (os.path.relpath(label, ROOT), ",".join(banned)))
        try:
            doc = json.loads(raw)
        except json.JSONDecodeError as exc:
            failures.append("%s is not json (%s)" % (label, exc))
            continue
        hot = [(path, n) for path, n in speeds(doc) if n > LIMIT_KMH]
        if hot:
            peak = max(n for _, n in hot)
            failures.append("%s peaks at %.1f km/h" % (os.path.relpath(label, ROOT) if label.startswith(ROOT) else label, peak))
        if strict and coord_keys(doc):
            failures.append("%s has lat/lon fields" % os.path.relpath(label, ROOT))
    if failures:
        print("FAIL  public fixtures stay at or under 100 km/h and replay traces carry no coordinates")
        for line in failures:
            print("  " + line)
        return 1
    print("PASS  public fixtures stay at or under 100 km/h and replay traces carry no coordinates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
