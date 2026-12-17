#!/usr/bin/env python3
import json
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[1]
src = (root / "engine/src/dash/statechart.rs").read_text()
ground = json.loads((root / "formal/statechart/grounding.json").read_text())["tlc"]
fails = []


def need(ok, msg):
    if not ok:
        fails.append(msg)


def grab(pat):
    m = re.search(pat, src)
    return None if m is None else int(m.group(1))


states_n = grab(r"pub const STATES: \[StateDef; (\d+)\]")
edges_n = grab(r"pub const EDGES: \[Edge; (\d+)\]")
distinct = grab(r'"distinct_states": (\d+)')
generated = grab(r'"states_generated": (\d+)')
diameter = grab(r'"diameter": (\d+)')
caught = grab(r'"mutants_caught": (\d+)')
total = grab(r'"mutants_total": (\d+)')
dirs = sorted(p.name for p in (root / "formal/statechart/mutant").iterdir() if p.is_dir() and (p / "EXPECT").is_file())
badge = "TLC: %d states, 0 violations, %d/%d mutants caught" % (ground["distinct_states"], ground["mutants_caught"], ground["mutants_total"])
need(states_n == ground["chart_states"], "STATES %s != grounding chart_states %s" % (states_n, ground["chart_states"]))
need(edges_n == ground["chart_arrows"], "EDGES %s != grounding chart_arrows %s" % (edges_n, ground["chart_arrows"]))
need(distinct == ground["distinct_states"], "distinct_states %s != grounding %s" % (distinct, ground["distinct_states"]))
need(generated == ground["states_generated"], "states_generated %s != grounding %s" % (generated, ground["states_generated"]))
need(diameter == ground["diameter"], "diameter %s != grounding %s" % (diameter, ground["diameter"]))
need(caught == ground["mutants_caught"] == len(dirs), "mutants_caught %s != grounding %s or %d EXPECT dirs" % (caught, ground.get("mutants_caught"), len(dirs)))
need(total == ground["mutants_total"] == len(dirs), "mutants_total %s != grounding %s or %d EXPECT dirs" % (total, ground.get("mutants_total"), len(dirs)))
need(badge in src, "statechart.rs badge is not %s" % badge)
need("static, %d states" % ground["distinct_states"] in src, "NoDeadlock detail does not name %d states" % ground["distinct_states"])
eds = re.findall(r'ed\("([^"]+)", "([^"]+)", "([^"]+)", "([^"]+)"\)', src)
need(len(eds) == edges_n == ground["chart_arrows"], "ed() count %d != EDGES %s" % (len(eds), edges_n))
fx = json.loads((root / "dashboard/api/replay-fixture.json").read_text())
sc = fx["statechart"]
fx_edges = [(t["from"], t["to"], t["action"], t["label"]) for t in sc["transitions"]]
need(fx_edges == eds, "replay-fixture transitions disagree with EDGES")
need(len(sc["states"]) == ground["chart_states"], "replay-fixture state count %d" % len(sc["states"]))
for key in ("distinct_states", "states_generated", "diameter", "violations", "mutants_caught", "mutants_total"):
    need(sc["tlc"].get(key) == ground[key], "replay-fixture tlc.%s %s != grounding %s" % (key, sc["tlc"].get(key), ground[key]))
need(sc["tlc"].get("badge") == badge, "replay-fixture badge %s" % sc["tlc"].get("badge"))
schema = json.loads((root / "dashboard/api/schema.json").read_text())


def transition_bounds(node):
    if isinstance(node, dict):
        props = node.get("properties")
        if isinstance(props, dict) and "transitions" in props and "states" in props and "tlc" in props:
            tr = props["transitions"]
            return tr.get("minItems"), tr.get("maxItems")
        for v in node.values():
            found = transition_bounds(v)
            if found is not None:
                return found
    elif isinstance(node, list):
        for v in node:
            found = transition_bounds(v)
            if found is not None:
                return found
    return None


bounds = transition_bounds(schema)
need(bounds == (ground["chart_arrows"], ground["chart_arrows"]), "schema transition bounds %s != %s" % (bounds, ground["chart_arrows"]))
for page in ("dashboard/cockpit/index.html", "dashboard/consumer/index.html", "dashboard/wiki/index.html"):
    text = (root / page).read_text()
    blobs = re.findall(r'<script type="application/json" id="fixture-data">(.*?)</script>', text, re.S)
    need(blobs, "%s has no fixture-data" % page)
    for raw in blobs:
        data = json.loads(raw)
        tlc = data.get("statechart", {}).get("tlc", {})
        if not tlc:
            continue
        need(tlc.get("distinct_states") == ground["distinct_states"], "%s fixture distinct_states %s" % (page, tlc.get("distinct_states")))
        need(tlc.get("badge") == badge, "%s fixture badge" % page)
        tr = data.get("statechart", {}).get("transitions")
        if tr:
            need([(t["from"], t["to"], t["action"], t["label"]) for t in tr] == eds, "%s fixture transitions disagree with EDGES" % page)
if fails:
    print("FAIL  statechart.rs disagrees with grounding.json")
    for line in fails:
        print("  " + line)
    sys.exit(1)
print("PASS  statechart.rs matches grounding.json (%d distinct, %d chart states, %d arrows, %d/%d mutants)" % (ground["distinct_states"], ground["chart_states"], ground["chart_arrows"], ground["mutants_caught"], ground["mutants_total"]))
