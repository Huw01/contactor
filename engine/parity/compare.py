import json, sys
def load(p): return [json.loads(l) for l in open(p) if l.startswith("{")]
a, b = load(sys.argv[1]), load(sys.argv[2])
def norm(x):
    if isinstance(x, dict): return {k: norm(v) for k, v in x.items() if k != "contactors_open"}
    if isinstance(x, list): return [norm(v) for v in x]
    return x
def eq(x, y):
    if isinstance(x, bool) or isinstance(y, bool): return x == y
    if isinstance(x, (int, float)) and isinstance(y, (int, float)): return abs(x - y) <= 1e-9 * max(1, abs(x), abs(y)) and type(x) == type(y)
    if isinstance(x, dict) and isinstance(y, dict): return x.keys() == y.keys() and all(eq(x[k], y[k]) for k in x)
    if isinstance(x, list) and isinstance(y, list): return len(x) == len(y) and all(eq(p, q) for p, q in zip(x, y))
    return x == y
diffs = [i for i, (x, y) in enumerate(zip(a, b)) if not eq(norm(x), norm(y))]
print("python_calls=%d rust_calls=%d mismatches=%d" % (len(a), len(b), len(diffs) + abs(len(a) - len(b))))
for i in diffs[:5]:
    print("--- call", i); print("PY ", json.dumps(norm(a[i]))[:900]); print("RS ", json.dumps(norm(b[i]))[:900])
if len(a) != len(b):
    i = min(len(a), len(b)); print("first extra:", json.dumps((a + [None])[i] if len(a) > len(b) else (b + [None])[i])[:600])
sys.exit(1 if diffs or len(a) != len(b) else 0)
