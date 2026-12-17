#!/usr/bin/env python3
import json, os, re, sys, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
API = os.path.join(ROOT, "dashboard", "api")
schema = json.load(open(os.path.join(API, "schema.json"), encoding="utf-8"))
src = sys.argv[1] if len(sys.argv) > 1 else os.path.join(API, "replay-fixture.json")
if src.startswith("http://127.0.0.1:"):
    doc = json.load(urllib.request.urlopen(src, timeout=120))
else:
    doc = json.load(open(src, encoding="utf-8"))

TYPES = {"object": dict, "array": list, "string": str, "boolean": bool, "null": type(None)}


def is_type(v, t):
    if t == "number": return isinstance(v, (int, float)) and not isinstance(v, bool)
    if t == "integer": return isinstance(v, int) and not isinstance(v, bool) or (isinstance(v, float) and v.is_integer())
    return isinstance(v, TYPES[t])


def resolve(ref):
    node = schema
    for part in ref.lstrip("#/").split("/"):
        node = node[part]
    return node


def validate(v, s, path, errs):
    if "$ref" in s: return validate(v, resolve(s["$ref"]), path, errs)
    if "type" in s:
        ts = s["type"] if isinstance(s["type"], list) else [s["type"]]
        if not any(is_type(v, t) for t in ts):
            errs.append("%s: expected %s, got %s" % (path, "|".join(ts), type(v).__name__)); return
    if "const" in s and v != s["const"]: errs.append("%s: expected const %r" % (path, s["const"]))
    if "enum" in s and v not in s["enum"]: errs.append("%s: %r not in enum" % (path, v))
    if isinstance(v, (int, float)) and not isinstance(v, bool):
        if "minimum" in s and v < s["minimum"]: errs.append("%s: %r < minimum %r" % (path, v, s["minimum"]))
        if "maximum" in s and v > s["maximum"]: errs.append("%s: %r > maximum %r" % (path, v, s["maximum"]))
    if isinstance(v, str):
        if "pattern" in s and not re.search(s["pattern"], v): errs.append("%s: does not match %s" % (path, s["pattern"]))
        if "minLength" in s and len(v) < s["minLength"]: errs.append("%s: shorter than minLength" % path)
    if isinstance(v, list):
        if "minItems" in s and len(v) < s["minItems"]: errs.append("%s: fewer than %d items" % (path, s["minItems"]))
        if "maxItems" in s and len(v) > s["maxItems"]: errs.append("%s: more than %d items" % (path, s["maxItems"]))
        if "items" in s:
            for i, x in enumerate(v): validate(x, s["items"], "%s[%d]" % (path, i), errs)
    if isinstance(v, dict):
        for k in s.get("required", []):
            if k not in v: errs.append("%s: missing required %r" % (path, k))
        props = s.get("properties", {})
        for k, x in v.items():
            if k in props: validate(x, props[k], path + "." + k, errs)
            elif s.get("additionalProperties") is False: errs.append("%s: unexpected key %r" % (path, k))
            elif isinstance(s.get("additionalProperties"), dict): validate(x, s["additionalProperties"], path + "." + k, errs)
    for key in ("allOf",):
        for sub in s.get(key, []): validate(v, sub, path, errs)
    for key in ("anyOf", "oneOf"):
        if key in s:
            ok = 0
            for sub in s[key]:
                e = []; validate(v, sub, path, e); ok += not e
            if (key == "anyOf" and not ok) or (key == "oneOf" and ok != 1): errs.append("%s: %s matched %d branches" % (path, key, ok))


try:
    import jsonschema
    jsonschema.Draft202012Validator.check_schema(schema)
    errs = [("%s: %s" % ("/".join(map(str, e.absolute_path)) or "$", e.message)) for e in jsonschema.Draft202012Validator(schema).iter_errors(doc)]
    how = "jsonschema"
except ImportError:
    errs = []; validate(doc, schema, "$", errs); how = "stdlib"

if errs:
    print("API schema check FAILED (%s): %d error(s)" % (how, len(errs)))
    for e in errs[:20]: print("  " + e)
    sys.exit(1)

if os.path.basename(src) == "replay-fixture.json" or src.endswith("/replay-fixture.json"):
    mut = json.loads(json.dumps(doc))
    mut["tz"] = "UTC+05:30"
    mut["lfp_health"]["baseline"] = None
    mut["morning_brief"].pop("wake_cost_usd", None)
    mut_errs = []
    validate(mut, schema, "$", mut_errs)
    if mut_errs:
        print("API schema check FAILED: tz string, null baseline, or omitted wake_cost_usd")
        for e in mut_errs[:20]: print("  " + e)
        sys.exit(1)

samples = {
    "car": {
        "api_version": "1.0.0", "contract": "contactor-dashboard-api/1", "mode": "replay", "synthetic": True,
        "coordinates": "synthetic", "demo_label": "demo data, speed-rescaled", "as_of_ts": 1, "as_of": "2025-12-13T09:00:00-05:00",
        "phase": "Asleep", "state_label": "Car asleep", "headline": "ASLEEP", "gear": "P",
        "soc_pct": 50, "range_km": 200, "inside_temp_c": 20, "outside_temp_c": 1,
        "charging": None,
        "location": {"lat": 49.5, "lon": -84.5, "as_of_ts": 1, "stale_sec": 0, "label": "Home (demo)"},
        "provenance": {"phase": "synthetic", "state_label": "synthetic", "gear": "synthetic", "soc_pct": "synthetic", "range_km": "synthetic", "inside_temp_c": "synthetic", "outside_temp_c": "synthetic", "charging": "none", "location": "synthetic"},
    },
    "charges": {
        "api_version": "1.0.0", "contract": "contactor-dashboard-api/1", "mode": "replay", "synthetic": True,
        "coordinates": "omitted", "demo_label": "demo data, speed-rescaled",
        "sessions": [{
            "id": "c-1", "alias": "c-1", "started_ts": 1, "ended_ts": 2, "started_at": "t", "ended_at": "t",
            "charger_kind": "AC", "fast_charger_type": None, "start_soc": 40, "end_soc": 80,
            "energy_added_kwh": 10, "energy_source": "calculated", "peak_kw": 7, "avg_kw_raw": 6, "avg_kw_clean": 6,
            "duration_min": 30, "duration_source": "derived", "preconditioned": False, "synthetic": True,
            "location": None, "samples": [{"ts": 1, "t_min": 0, "soc_pct": 40, "power_kw": 7, "pack_temp_c": 10, "preheat": False, "gate_accepted": True, "reason": None}],
        }],
    },
    "timeline": {
        "api_version": "1.0.0", "contract": "contactor-dashboard-api/1", "mode": "replay", "synthetic": True,
        "coordinates": "synthetic", "demo_label": "demo data, speed-rescaled", "days": 14,
        "episodes": [{"kind": "drive", "id": "d", "alias": "d-1", "started_ts": 1, "ended_ts": 2, "started_at": "t", "ended_at": "t", "open": False, "title": "Drive", "place_label": None, "synthetic": True, "distance_km": 10, "wh_per_km": 140}],
    },
    "drive_track": {
        "api_version": "1.0.0", "contract": "contactor-dashboard-api/1", "mode": "replay", "synthetic": True,
        "coordinates": "absolute", "strip_m": 500, "id": "d", "alias": "d-1", "demo_label": "demo data, speed-rescaled",
        "reason": None, "points": [{"lat": 49.51, "lon": -84.2, "t_s": 1}],
    },
    "tiles_index": {"files": ["region.pmtiles"], "ready": True},
}
for name, example in samples.items():
    sub = []
    validate(example, {"$ref": "#/$defs/" + name}, "$", sub)
    if sub:
        print("API schema check FAILED: $defs/%s" % name)
        for e in sub[:12]: print("  " + e)
        sys.exit(1)
print("API schema check OK (%s): %s matches %s" % (how, os.path.basename(src) if not src.startswith("http") else src, schema.get("$id", "schema.json")))
