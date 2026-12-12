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
print("API schema check OK (%s): %s matches %s" % (how, os.path.basename(src) if not src.startswith("http") else src, schema.get("$id", "schema.json")))
