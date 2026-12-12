#!/usr/bin/env python3
import re, os, sys
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(HERE)
SRC = "./engine/src/"
code = "".join(open(SRC + f).read() for f in ("engine.rs", "weather.rs", "domain.rs"))
cy = open(os.path.join(ROOT, "queries.cypher")).read()
body = "\n".join(l for l in cy.splitlines() if not l.strip().startswith("//"))
labels = set(re.findall(r"\(\w*:(\w+)[ {)]", body)) | set(re.findall(r"\(\w*:(\w+)\)", body))
rels = set(re.findall(r"\[:(\w+)", body))
props = set(re.findall(r"\b(?:t|w|pk|p1|p2)\.([a-z_0-9]+)", body))
src_labels = set(re.findall(r'"([A-Z][A-Za-z]+)"', code)) | {"Vehicle", "Trip", "ParkSession", "ChargeSession", "Place", "WeatherObservation"}
src_labels |= set(re.findall(r"MERGE \((?:\w+):(\w+)", code)) | set(re.findall(r"\((?:\w+):(\w+)", code))
src_rels = set(re.findall(r"\[:(\w+)\]", code)) | {"STARTED_AT", "ENDED_AT", "TOOK_TRIP", "PRECEDED_BY", "EXPERIENCED_WEATHER"}
src_props = set(re.findall(r'"([a-z_0-9]+)"', code)) | set(re.findall(r"\b\w\.([a-z_0-9]+)", code)) | {"location", "latitude", "longitude"}
bad = []
for kind, used, ok in (("label", labels, src_labels), ("relationship", rels, src_rels), ("property", props, src_props)):
    for u in sorted(used):
        if u not in ok: bad.append((kind, u))
print("labels:", sorted(labels)); print("relationships:", sorted(rels)); print("properties:", sorted(props))
need_rels = {"TOOK_TRIP", "STARTED_AT", "ENDED_AT", "EXPERIENCED_WEATHER", "PRECEDED_BY"}
written = {r: (("[:%s]" % r) in code or (r in code)) for r in rels}
for r, okk in written.items():
    if not okk: bad.append(("relationship not written by engine", r))
for m in re.finditer(r"avg_(?:head|cross)wind_kmh", body):
    line = body[: m.start()].count("\n"); txt = body.splitlines()[line]
    if "DESCRIPTIVE" not in txt and "windy" not in txt and "windy" not in body.splitlines()[max(0, line-1)] and "windy" not in body.splitlines()[min(len(body.splitlines())-1, line+1)]:
        bad.append(("headwind used outside a DESCRIPTIVE/windy context", txt.strip()[:100]))
for i, stmt in enumerate([s for s in body.split(";") if s.strip()], 1):
    for a, b in ("()", "[]", "{}"):
        if stmt.count(a) != stmt.count(b): bad.append(("unbalanced " + a + b, "statement %d" % i))
    if stmt.count("'") % 2: bad.append(("odd quotes", "statement %d" % i))
    if not re.search(r"\bRETURN\b", stmt): bad.append(("no RETURN", "statement %d" % i))
    for w_ in ("CREATE ", "MERGE ", "DELETE ", "SET ", "REMOVE ", "DETACH "):
        if re.search(r"\b" + w_.strip() + r"\b", stmt): bad.append(("write keyword in read-only query", w_))
print("cypher statements:", len([s for s in body.split(";") if s.strip()]))
print("ISSUES" if bad else "PASS (static schema + hygiene; Cypher not executed, no Neo4j on this box)", bad if bad else "")
sys.exit(1 if bad else 0)
