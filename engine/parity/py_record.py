import json, os, sys
sys.path.insert(0, os.environ.get("TESLA_LAB_PY", "."))
sys.path.insert(0, os.environ.get("TESLA_LAB_TELEMETRY", "./telemetry"))
import consumer as C

class Rec:
    def run(self, cypher, **params):
        print(json.dumps({"cypher": cypher, "params": params}))
        return []

mode, db = sys.argv[1], sys.argv[2]
d = C.open_db(db)
eng = C.Engine(d, Rec(), synthetic=False, offline=True)
if mode == "stdin":
    for line in sys.stdin: C.feed(eng, d, line)
elif mode == "replay":
    C.replay_db(eng, d)
elif mode == "gen":
    for l in C.synth_lines("SYNTHETIC00TEST001", 1765599043): print(l)
