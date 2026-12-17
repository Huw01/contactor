import glob, http.client, json, os, re, shutil, socket, subprocess, sys, tempfile, time

REPO = os.environ["REPO"]
PREFIXES = ("DASHBOARD_", "SQLITE_", "PRIVACY_", "CONTACTOR_")
failures = []


def check(name, ok, detail=""):
    print(("PASS  " if ok else "FAIL  ") + name + ("" if ok else "  " + detail))
    if not ok:
        failures.append(name)


def contactor_bin():
    if os.environ.get("CONTACTOR_BIN"):
        return os.environ["CONTACTOR_BIN"]
    engine = os.path.join(REPO, "engine")
    subprocess.run(["cargo", "build", "--locked", "--quiet"], cwd=engine, check=True)
    return os.path.join(engine, "target", "debug", "contactor")


BIN = contactor_bin()


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def clean_env(**extra):
    env = {k: v for k, v in os.environ.items() if not k.startswith(PREFIXES)}
    env.update(extra)
    return env


def serve(args, env, cwd=None):
    return subprocess.Popen([BIN, "serve", *args], env=env, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


def listening(p):
    line = p.stdout.readline()
    m = re.search(r"LISTENING http://127\.0\.0\.1:(\d+) .*mode=(\w+)", line)
    return (int(m.group(1)), m.group(2)) if m else (None, line.strip())


def checkout_env_file_is_never_read():
    with tempfile.TemporaryDirectory() as checkout, tempfile.TemporaryDirectory() as data:
        subprocess.run(["git", "init", "-q", checkout], check=True)
        bad_port = free_port()
        good_port = free_port()
        with open(os.path.join(checkout, ".env"), "w") as f:
            f.write("DASHBOARD_PORT=%d\nDASHBOARD_MODE=live\nPRIVACY_MODE=true\n" % bad_port)
        with open(os.path.join(data, ".env"), "w") as f:
            f.write("DASHBOARD_PORT=%d\n" % good_port)
        p = serve([], clean_env(CONTACTOR_DATA_DIR=data), cwd=checkout)
        try:
            port, mode = listening(p)
        finally:
            p.terminate()
            p.wait(timeout=10)
    check("contactor serve ignores a .env in cwd/checkout, reads only $CONTACTOR_DATA_DIR/.env",
          port == good_port and mode == "replay", "port=%r mode=%r" % (port, mode))


def bind_rules():
    r = subprocess.run([BIN, "serve", "--mode", "replay", "--port", "0"], env=clean_env(DASHBOARD_HOST="0.0.0.0", CONTACTOR_DATA_DIR=tempfile.mkdtemp()),
                       capture_output=True, text=True, timeout=30)
    check("contactor serve refuses DASHBOARD_HOST=0.0.0.0 outside a container", r.returncode != 0 and "127.0.0.1" in (r.stderr + r.stdout), r.stderr[-200:])
    r = subprocess.run([BIN, "serve", "--mode", "replay", "--port", "0"], env=clean_env(DASHBOARD_HOST="192.0.2.1", CONTACTOR_IN_CONTAINER="1", CONTACTOR_DATA_DIR=tempfile.mkdtemp()),
                       capture_output=True, text=True, timeout=30)
    check("contactor serve refuses a routable DASHBOARD_HOST even inside a container", r.returncode != 0, r.stderr[-200:])
    p = serve(["--mode", "replay", "--port", "0"], clean_env(DASHBOARD_HOST="0.0.0.0", CONTACTOR_IN_CONTAINER="1", CONTACTOR_DATA_DIR=tempfile.mkdtemp()))
    try:
        port, _ = listening(p)
    finally:
        p.terminate()
        p.wait(timeout=10)
    check("contactor serve binds 0.0.0.0 with CONTACTOR_IN_CONTAINER=1 (container bind)", port is not None)


def compose_publishes_loopback_only():
    bad = []
    with open(os.path.join(REPO, "deploy", "docker-compose.yml")) as f:
        for n, line in enumerate(f, 1):
            s = line.strip()
            if s.startswith("ports:") and s.count('"') != 2 * s.count('"127.0.0.1:'):
                bad.append(n)
    check("docker-compose publishes every port on 127.0.0.1 only", not bad, "lines %s" % bad)


def host_origin_guard_blocks_rebinding():
    p = serve(["--mode", "replay", "--port", "0"], clean_env(CONTACTOR_DATA_DIR=tempfile.mkdtemp()))
    try:
        port, _ = listening(p)

        def get(path, headers=None, method="GET"):
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
            c.request(method, path, headers=headers or {})
            r = c.getresponse()
            r.read()
            c.close()
            return r.status, {k.lower() for k, _ in r.getheaders()}

        status, headers = get("/api/health")
        check("dashboard serves 127.0.0.1 Host", status == 200)
        check("dashboard sends CSP, nosniff, frame and referrer headers and no CORS",
              {"content-security-policy", "x-content-type-options", "x-frame-options", "referrer-policy"} <= headers
              and not any(h.startswith("access-control-") for h in headers), repr(sorted(headers)))
        check("dashboard rejects foreign Host (DNS rebinding)", get("/api/snapshot", {"Host": "evil.example"})[0] == 403)
        check("dashboard rejects foreign Origin (cross-site read)", get("/api/snapshot", {"Origin": "http://evil.example"})[0] == 403)
        check("dashboard rejects POST", get("/", method="POST")[0] == 405)
    finally:
        p.terminate()
        p.wait(timeout=10)


def error_handler_leaks_nothing():
    hits = []
    for f in glob.glob(os.path.join(REPO, "engine", "src", "**", "*.rs"), recursive=True):
        for line in open(f, encoding="utf-8"):
            if re.search(r"\b500\b", line) and ("json_resp(" in line or "code: 500" in line):
                hits.append(line.strip())
    expected = 'json_resp(500, &json!({"error": "internal", "kind": e.kind}))'
    check("dashboard's only 500 response is the fixed {error, kind} body (no message, no path)",
          len(hits) == 1 and hits[0] == expected, repr(hits))


def python_runtime_is_gone():
    left = [f for f in ("dashboard/serve.py", "dashboard/api/server.py", "vehicles/decode_vin.py") if os.path.exists(os.path.join(REPO, f))]
    check("no Python runtime: dashboard and VIN decoder live in the contactor binary", not left, repr(left))


def energy_counter_is_canonical_and_tagged():
    engine = os.path.join(REPO, "engine")
    src = open(os.path.join(engine, "src", "energy.rs"), encoding="utf-8").read()
    pins = {
        "divergence threshold is 0.25": r"pub const DIVERGENCE_THRESHOLD: f64 = 0\.25;",
        "noise floor is 0.25 kWh": r"pub const NOISE_FLOOR_KWH: f64 = 0\.25;",
        "PackCurrent negative is discharge": r"pub const PACK_CURRENT_DISCHARGE_SIGN: f64 = -1\.0;",
        "canonical counter is EnergyRemaining": r"pub const CANONICAL: EnergySource = EnergySource::EnergyRemaining;",
        "fallback order is EnergyRemaining, LifetimeEnergyUsed, PackIntegral": r"PRIORITY: \[EnergySource; 3\] = \[EnergySource::EnergyRemaining, EnergySource::LifetimeEnergyUsed, EnergySource::PackIntegral\];",
    }
    for name, pat in pins.items():
        check("energy: " + name, re.search(pat, src) is not None)
    silent = []
    assumed = []
    for root, _, files in os.walk(os.path.join(engine, "src")):
        for f in files:
            text = open(os.path.join(root, f), encoding="utf-8").read()
            if re.search(r"\bused(_life)?\s*\.or\(|\.or\(used", text):
                silent.append(f)
            if "positive_discharge_assumed" in text:
                assumed.append(f)
    check("energy: no silent counter fallback outside energy::resolve", not silent, repr(silent))
    check("energy: engine never assumes positive-discharge PackCurrent", not assumed, repr(assumed))
    schema = json.load(open(os.path.join(REPO, "dashboard", "api", "schema.json"), encoding="utf-8"))
    bad = []
    seen = []

    def walk(n, path):
        if isinstance(n, dict):
            props = n.get("properties", {})
            if "energy_used_kwh" in props and "wh_per_km" in props:
                seen.append(path)
                for k in ("energy_source", "energy_canonical", "energy_counters_kwh", "energy_counter_divergence"):
                    if k not in props:
                        bad.append(path + ":" + k)
                if '"const": 25' not in json.dumps(props.get("energy_counter_divergence", {})):
                    bad.append(path + ":threshold_pct const 25")
            for k, v in n.items():
                walk(v, path + "/" + k)
        elif isinstance(n, list):
            for i, v in enumerate(n):
                walk(v, path + "/" + str(i))

    walk(schema, "")
    check("energy: every API object carrying energy_used_kwh also carries its source tag and divergence flag", len(seen) >= 2 and not bad, repr(bad or seen))
    for label, args in (("unit tests", ["--lib", "energy::"]), ("trip-level tests", ["--test", "energy"])):
        r = subprocess.run(["cargo", "test", "--locked", "-q", *args], cwd=engine, capture_output=True, text=True)
        check("energy: " + label + " pass", r.returncode == 0 and re.search(r"test result: ok\. [1-9]", r.stdout) is not None, (r.stdout + r.stderr)[-300:])


def src_has_zero_comments():
    r = subprocess.run([sys.executable, os.path.join(REPO, "scripts", "lints", "count_comments.py"), os.path.join(REPO, "engine", "src")], capture_output=True, text=True)
    check("engine/src carries zero comments (no //, /* */, ///, //!)", r.returncode == 0 and r.stdout.strip() == "" and "TOTAL 0" in r.stderr, (r.stdout + r.stderr)[-300:])


def ingest_guards_are_pinned():
    src = open(os.path.join(REPO, "engine", "src", "dash", "ingest.rs"), encoding="utf-8").read()
    pins = {
        "FUTURE_SKEW_S: i64 = 120": "TIME-01 future skew",
        "MIN_PLAUSIBLE_TS: i64 = 1_262_304_000": "TIME-01 plausible floor",
        "WAKE_LAG_S: i64 = 5": "WAKE-01 lag",
        "WAKE_GAP_S: i64 = 300": "WAKE-01 burst gap",
        "PARKED_DRAIN_MAX_KW: f64 = 15.0": "WAKE-01 parked drain",
        "ENERGY_CAP_FACTOR: f64 = 1.1": "RANGE-01 energy cap",
        "HOME_TRIM_M: f64 = 500.0": "PRIV-01 home geofence",
    }
    for pat, label in pins.items():
        check("ingest guard pinned: " + label, ("pub const " + pat + ";") in src)
    physics = open(os.path.join(REPO, "engine", "src", "dash", "physics.rs"), encoding="utf-8").read()
    check("RANGE-01: wh_per_km goes through ingest::per_km", "ingest::per_km" in physics)


def dash_miles_and_truthy_are_single():
    root = os.path.join(REPO, "engine", "src")
    mi = []
    sei = []
    for dirpath, _, files in os.walk(root):
        for name in files:
            if not name.endswith(".rs"):
                continue
            path = os.path.join(dirpath, name)
            text = open(path, encoding="utf-8").read()
            rel = os.path.relpath(path, REPO)
            if re.search(r"pub const MI\b", text):
                mi.append(rel)
            if "SeiFix" in text or "sei_fix" in text or "raws_from_sei" in text:
                sei.append(rel)
    util = open(os.path.join(root, "dash", "util.rs"), encoding="utf-8").read()
    live = open(os.path.join(root, "dash", "live.rs"), encoding="utf-8").read()
    check("one statute mile constant, defined in engine.rs", mi == ["engine/src/engine.rs"], repr(mi))
    check("no speculative dashcam SEI fix reader", not sei, repr(sei))
    check("JSON truthy is util::json_truthy and live does not keep a second copy",
          "pub fn json_truthy(" in util and "x.is_finite() && x != 0.0" in util and "fn truthy(" not in live and "json_truthy(" in live)


def privacy_is_the_only_path():
    srcs = {f: open(f, encoding="utf-8").read() for f in glob.glob(os.path.join(REPO, "engine", "src", "**", "*.rs"), recursive=True)}
    toggles = [os.path.relpath(f, REPO) for f, s in srcs.items() if "privacy_on" in s or re.search(r"--(no-privacy|raw|unredacted)", s)]
    check("privacy: no privacy toggle or unredacted mode exists in engine/src", not toggles, repr(toggles))
    vin_ids = [os.path.relpath(f, REPO) for f, s in srcs.items() if re.search(r'format!\("[^"]*\{(vin|v\.vin|self\.vin)\}', s)]
    check("privacy: no ID or string is formatted from a raw VIN", not vin_ids, repr(vin_ids))
    schema_src = srcs[os.path.join(REPO, "engine", "src", "store.rs")]
    ddl = re.search(r'SCHEMA_SQL: &str = "(.*?)";', schema_src, re.S).group(1)
    vin = "XP7" + "LNTPRVZ" + "0000001"
    home = (10.5, 20.5)
    work = tempfile.mkdtemp()
    db = os.path.join(work, "lint.db")
    import sqlite3
    c = sqlite3.connect(db)
    c.executescript(ddl)
    cols = [r[1] for r in c.execute("PRAGMA table_info(samples)")]
    now = int(time.time())
    rows = []
    t0 = now - 7200
    for t, n, num, txt, lat, lon in [(t0 - 600, "Gear", None, "ShiftStateP", None, None), (t0 - 600, "Location", None, None, home[0] + 0.0004, home[1] + 0.0003), (t0, "Gear", None, "ShiftStateD", None, None)]:
        rows.append((t, n, num, txt, lat, lon))
    for k in range(60):
        t = t0 + 5 + k * 10
        f = k / 59.0
        rows += [(t, "VehicleSpeed", 30.0, None, None, None), (t, "PackVoltage", 352.0, None, None, None), (t, "PackCurrent", -60.0, None, None, None),
                 (t, "Location", None, None, home[0] + 0.08 * f, home[1] + 0.02 * f), (t, "Odometer", 500.0 + k * 0.08, None, None, None), (t, "Soc", 88 - k * 0.05, None, None, None)]
        if k % 20 == 0:
            rows.append((t, "EnergyRemaining", 56.0 - k * 0.012, None, None, None))
    t1 = t0 + 605
    rows += [(t1, "Gear", None, "ShiftStateP", None, None), (t1 + 60, "EnergyRemaining", 55.2, None, None, None), (t1 + 61, "Location", None, None, home[0] + 0.0002, home[1] - 0.0002)]
    rows += [(t0 + 660, "BrickVoltageMax", 3.7, None, None, None), (t0 + 660, "BrickVoltageMin", 3.698, None, None, None)]
    for t, n, num, txt, lat, lon in rows:
        rec = {"vin": vin, "ts": t, "name": n, "num": num, "txt": txt, "lat": lat, "lon": lon}
        if "recv_ts" in cols:
            rec["recv_ts"] = t
        keys = [k for k in rec if k in cols]
        c.execute("INSERT OR REPLACE INTO samples(%s) VALUES(%s)" % (",".join(keys), ",".join("?" * len(keys))), [rec[k] for k in keys])
    c.commit()
    c.close()

    def hav(a, b):
        import math
        p1, p2 = math.radians(a[0]), math.radians(b[0])
        dp, dl = p2 - p1, math.radians(b[1] - a[1])
        return 2 * 6371000.0 * math.asin(math.sqrt(math.sin(dp / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2))

    def pairs(v, out):
        if isinstance(v, dict):
            la, lo = v.get("lat"), v.get("lon")
            if isinstance(la, (int, float)) and isinstance(lo, (int, float)):
                out.append((la, lo))
            if isinstance(la, list) and isinstance(lo, list):
                out.extend((a, b) for a, b in zip(la, lo) if isinstance(a, (int, float)) and isinstance(b, (int, float)))
            for x in v.values():
                pairs(x, out)
        elif isinstance(v, list):
            for x in v:
                pairs(x, out)

    for label, extra in (("default flags", []), ("--home given", ["--home", "%s,%s" % home])):
        p = serve(["--mode", "live", "--db", db, "--port", "0", *extra], clean_env(CONTACTOR_DATA_DIR=work))
        try:
            port, _ = listening(p)
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
            conn.request("GET", "/api/snapshot")
            resp = conn.getresponse()
            body = resp.read().decode("utf-8", "replace")
            conn.close()
            sc = subprocess.run([sys.executable, os.path.join(REPO, "scripts", "check-api-schema.py"), "http://127.0.0.1:%d/api/snapshot" % port], capture_output=True, text=True)
            check("privacy (%s): live snapshot matches dashboard/api/schema.json" % label, sc.returncode == 0, (sc.stdout + sc.stderr)[-300:])
        finally:
            p.terminate()
            out, err = p.communicate(timeout=10)
        d = json.loads(body) if resp.status == 200 else {}
        ps = []
        pairs(d, ps)
        near = [x for x in ps if hav(x, home) < 500]
        leaks = [w for w in (vin, vin[:11], vin[-6:]) if w in body or w in out or w in err]
        src = d.get("source", {})
        check("privacy (%s): snapshot 200, no VIN fragment in body or logs" % label, resp.status == 200 and not leaks, "status=%s leaks=%s" % (resp.status, leaks))
        check("privacy (%s): source.privacy is true, home is null, VIN masked" % label,
              src.get("privacy") is True and src.get("vehicle", {}).get("home") is None and str(src.get("vehicle", {}).get("vin", "")).startswith("*" * 13), repr(src.get("vehicle")))
        check("privacy (%s): no coordinate within 500 m of home survives" % label, ps and not near, "pairs=%d near=%s" % (len(ps), near[:3]))
    shutil.rmtree(work, ignore_errors=True)


checkout_env_file_is_never_read()
bind_rules()
compose_publishes_loopback_only()
host_origin_guard_blocks_rebinding()
error_handler_leaks_nothing()
python_runtime_is_gone()
energy_counter_is_canonical_and_tagged()
src_has_zero_comments()
ingest_guards_are_pinned()
dash_miles_and_truthy_are_single()
privacy_is_the_only_path()
sys.exit(1 if failures else 0)
