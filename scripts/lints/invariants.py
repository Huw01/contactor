import glob, http.client, json, os, re, socket, subprocess, sys, tempfile, time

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


checkout_env_file_is_never_read()
bind_rules()
compose_publishes_loopback_only()
host_origin_guard_blocks_rebinding()
error_handler_leaks_nothing()
python_runtime_is_gone()
energy_counter_is_canonical_and_tagged()
sys.exit(1 if failures else 0)
