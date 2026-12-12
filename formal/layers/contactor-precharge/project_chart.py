#!/usr/bin/env python3
import re, sys, json
dot, out, stats = sys.argv[1], sys.argv[2], sys.argv[3]
HV = {"Open": "Contactors open", "PrechargeActive": "Precharging", "MainClosed": "Main contactors closed",
      "ActiveLoad": "Driving or charging load", "Opening": "Opening at sleep",
      "PrechargeTimeout": "Precharge timeout fault", "WeldFault": "Contactor weld fault"}
BAND = {"Collapsed": "under 200 V", "Ramping": "200-330 V", "Nominal": "330 V+"}
ORDER = list(HV)
LABEL = {"PrechargeStart": "wake wants HV, precharge relay closes", "BusRamp": "DC link charges via precharge resistor",
         "PrechargeTimesOut": "misses 330 V in window", "BusBleed": "DC link bleeds down",
         "TimeoutReset": "BMS clears timeout", "HContactorsClose": "mains close at 330 V+",
         "HDriverStartsDriving": "shift to Drive", "HChargingStarts": "charge starts",
         "HDriverParks": "shift to Park", "HChargingEnds": "charge ends", "HCarFallsAsleep": "sleep, open command",
         "OpeningDone": "contactors open", "WeldDetected": "weld check fails", "WeldCleared": "service clear-fault",
         "AuxToggle": None}
node = {}
edges = {}
init = set()
nre = re.compile(r'^(-?\d+) \[label="(.*)"(.*)\];?$')
ere = re.compile(r'^(-?\d+) -> (-?\d+) \[label="([A-Za-z_]+)"')
for line in open(dot):
    line = line.strip()
    m = ere.match(line)
    if m:
        edges.setdefault((m.group(1), m.group(2)), set()).add(m.group(3)); continue
    m = nre.match(line)
    if m:
        lab = m.group(2).replace('\\"', '"')
        h = re.search(r'hvState = "(\w+)"', lab).group(1); b = re.search(r'bus = "(\w+)"', lab).group(1)
        node[m.group(1)] = (h, b)
        if 'style = filled' in m.group(3) or 'style=filled' in m.group(3): init.add((h, b))
proj = set(node.values())
arrows = {}
for (a, z), acts in edges.items():
    if a not in node or z not in node: continue
    pa, pz = node[a], node[z]
    if pa == pz: continue
    for act in acts:
        l = LABEL.get(act, act)
        if l: arrows.setdefault((pa, pz), set()).add(l)
key = lambda p: (ORDER.index(p[0]), list(BAND).index(p[1]))
ids = {p: "s%d" % i for i, p in enumerate(sorted(proj, key=key))}
L = ['---', 'title: "Model Y HV contactor / precharge sub-chart (refines Contactor)"', '---', 'stateDiagram-v2']
for p, i in ids.items(): L.append('  %s: %s, %s' % (i, HV[p[0]], BAND[p[1]]))
for p in init or {("Open", "Collapsed")}: L.append('  [*] --> %s' % ids[p])
for (a, z), ls in sorted(arrows.items(), key=lambda kv: (key(kv[0][0]), key(kv[0][1]))):
    L.append('  %s --> %s: %s' % (ids[a], ids[z], " / ".join(sorted(ls))))
for p, i in ids.items():
    L.append('  class %s %s' % (i, {"Open": "tan", "PrechargeActive": "yellow", "MainClosed": "blue", "ActiveLoad": "teal",
                                    "Opening": "orange", "PrechargeTimeout": "purple", "WeldFault": "pink"}[p[0]]))
open(out, "w").write("\n".join(L) + "\n")
json.dump({"chart_states": len(ids), "chart_arrows": len(arrows), "dot_nodes": len(node), "dot_edges": len(edges)}, open(stats, "w"))
print("chart: %d states, %d arrows (from %d TLC states)" % (len(ids), len(arrows), len(node)))
