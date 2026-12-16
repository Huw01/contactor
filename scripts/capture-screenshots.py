#!/usr/bin/env python3
import argparse, base64, json, os, re, shutil, socket, struct, subprocess, sys, tempfile, time, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
W, H = 1440, 900

WIKI_DEMO = "document.querySelector('#seg-src button[data-m=demo]').click()"
SHOTS = [
    ("cockpit-overview",  "/cockpit",                        None, None),
    ("consumer-daylight", "/consumer",                       ("contactor-theme", "daylight"), None),
    ("consumer-obsidian", "/consumer",                       ("contactor-theme", "obsidian"), None),
    ("wiki-pitot",        "/wiki#pitot-aero-heater-bias",    ("wiki-theme", "daylight"), WIKI_DEMO),
    ("wiki-tla",          "/wiki#tla-formal-verification",   ("wiki-theme", "obsidian"),
     WIKI_DEMO + ";(function(){var r=document.querySelector('input[type=radio][data-p=mutant_id][value=\"2\"]');"
     "if(r){r.click();r.scrollIntoView({block:'center'});window.scrollBy(0,170);}})()"),
]

SYN_LAT, SYN_LON = (49.0, 50.0), (-85.5, -83.5)
LAB = [
    ("lab-home", "/", None),
    ("lab-map", "/", "document.getElementById('mapBtn').click()"),
    ("lab-replay", "/replay", None),
]
SIZES = [(1440, 900), (412, 915)]


class WS:
    def __init__(self, url):
        m = re.match(r"ws://([^:/]+):(\d+)(/.*)", url)
        self.s = socket.create_connection((m.group(1), int(m.group(2))), timeout=30)
        key = base64.b64encode(os.urandom(16)).decode()
        self.s.sendall(("GET %s HTTP/1.1\r\nHost: %s:%s\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n"
                        % (m.group(3), m.group(1), m.group(2), key)).encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            buf += self.s.recv(4096)
        if b" 101 " not in buf.split(b"\r\n")[0]:
            raise RuntimeError("websocket handshake failed: " + buf[:80].decode(errors="replace"))
        self.buf = buf.split(b"\r\n\r\n", 1)[1]
        self.n = 0

    def _read(self, k):
        while len(self.buf) < k:
            c = self.s.recv(65536)
            if not c: raise EOFError("devtools socket closed")
            self.buf += c
        out, self.buf = self.buf[:k], self.buf[k:]
        return out

    def _recv_msg(self):
        data = b""
        while True:
            b0, b1 = self._read(2)
            ln = b1 & 0x7F
            if ln == 126: ln = struct.unpack(">H", self._read(2))[0]
            elif ln == 127: ln = struct.unpack(">Q", self._read(8))[0]
            payload = self._read(ln)
            op = b0 & 0x0F
            if op == 8: raise EOFError("devtools closed")
            if op in (9, 10): continue
            data += payload
            if b0 & 0x80: return data.decode("utf-8")

    def call(self, method, params=None):
        self.n += 1
        msg = json.dumps({"id": self.n, "method": method, "params": params or {}}).encode()
        mask = os.urandom(4)
        n = len(msg)
        hdr = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + struct.pack(">H", n) if n < 65536 else bytes([0x80 | 127]) + struct.pack(">Q", n))
        self.s.sendall(hdr + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(msg)))
        while True:
            r = json.loads(self._recv_msg())
            if r.get("id") == self.n:
                if "error" in r: raise RuntimeError("%s: %s" % (method, r["error"]))
                return r.get("result", {})

    def js(self, expr):
        r = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
        return r.get("result", {}).get("value")


def find_chrome(explicit):
    for c in [explicit, os.environ.get("CHROME")] + ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome",
              "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]:
        if c and (shutil.which(c) or os.path.isfile(c)): return shutil.which(c) or c
    sys.exit("no Chrome/Chromium found; pass --chrome or set CHROME")


def settle(ws, extra_wait=2.5):
    t0, last, stable = time.time(), None, 0
    while time.time() - t0 < 30:
        if ws.js("document.readyState") == "complete":
            cur = ws.js("document.body ? document.body.innerText.length : 0")
            stable = stable + 1 if cur == last and cur and cur > 500 else 0
            last = cur
            if stable >= 3: break
        time.sleep(0.4)
    time.sleep(extra_wait)


def leak_check(name, text, forbid):
    problems = []
    for vin in set(re.findall(r"\b[A-HJ-NPR-Z0-9]{3}[A-HJ-NPR-Z0-9]{5}[0-9X][A-HJ-NPR-Z0-9]{2}[A-HJ-NPR-Z0-9]{6}\b", text)):
        if not vin.endswith("000001") and not re.search(r"[*\u25cf]", vin): problems.append("VIN-like string " + vin)
    for lat, lon in re.findall(r"(-?\d{1,2}\.\d{3,6})\s*[,/ ]\s*(-?\d{1,3}\.\d{3,6})", text):
        la, lo = float(lat), float(lon)
        if 25 < abs(la) < 70 and 50 < abs(lo) < 130 and not (SYN_LAT[0] <= la <= SYN_LAT[1] and SYN_LON[0] <= lo <= SYN_LON[1]):
            problems.append("coordinate outside synthetic area %s,%s" % (lat, lon))
    for rx in forbid:
        m = re.search(rx, text, re.I)
        if m: problems.append("forbidden pattern %r matched %r" % (rx, m.group(0)))
    return problems


def contactor_bin():
    if os.environ.get("CONTACTOR_BIN"):
        return os.environ["CONTACTOR_BIN"]
    subprocess.run(["cargo", "build", "--release", "--locked", "--quiet"], cwd=os.path.join(ROOT, "engine"), check=True)
    return os.path.join(ROOT, "engine", "target", "release", "contactor")


def main():
    ap = argparse.ArgumentParser(description="Regenerate docs/assets/*.png from the synthetic replay fixture")
    ap.add_argument("--out", default=os.path.join(ROOT, "docs", "assets"))
    ap.add_argument("--chrome")
    ap.add_argument("--forbid-file", help="file of extra regexes, one per line, that must not appear in any rendered page")
    a = ap.parse_args()
    forbid = []
    if a.forbid_file:
        forbid = [l.strip() for l in open(a.forbid_file, encoding="utf-8") if l.strip() and not l.startswith("#")]
    chrome = find_chrome(a.chrome)
    tmp = tempfile.mkdtemp(prefix="contactor-shots-")
    empty_data = os.path.join(tmp, "data"); os.makedirs(empty_data)
    env = dict(os.environ, CONTACTOR_DATA_DIR=empty_data, PRIVACY_MODE="false", DASHBOARD_MODE="replay")
    env.pop("SQLITE_DB_PATH", None)
    srv = subprocess.Popen([contactor_bin(), "serve", "--mode", "replay", "--port", "0"],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
    chrome_p = None
    try:
        line = srv.stdout.readline()
        m = re.search(r"LISTENING http://127\.0\.0\.1:(\d+)", line)
        if not m: sys.exit("dashboard did not start: %s %s" % (line, srv.stderr.read()[:300]))
        base = "http://127.0.0.1:" + m.group(1)
        prof = os.path.join(tmp, "profile")
        chrome_p = subprocess.Popen([chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars", "--mute-audio",
                                     "--force-device-scale-factor=1", "--remote-debugging-port=0", "--user-data-dir=" + prof,
                                     "--window-size=%d,%d" % (W, H), "about:blank"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        port_file = os.path.join(prof, "DevToolsActivePort")
        for _ in range(100):
            if os.path.isfile(port_file) and len(open(port_file).read().split()) >= 2: break
            time.sleep(0.2)
        else:
            sys.exit("Chrome did not expose DevTools")
        dport = open(port_file).read().split()[0]
        pages = json.load(urllib.request.urlopen("http://127.0.0.1:%s/json/list" % dport))
        ws = WS([p for p in pages if p["type"] == "page"][0]["webSocketDebuggerUrl"])
        ws.call("Page.enable"); ws.call("Runtime.enable")
        ws.call("Emulation.setDeviceMetricsOverride", {"width": W, "height": H, "deviceScaleFactor": 1, "mobile": False})
        staged, problems = {}, []
        for name, path, ls, js in SHOTS:
            if ls:
                ws.call("Page.navigate", {"url": base + "/robots.txt"}); time.sleep(0.4)
                ws.js("localStorage.setItem(%s,%s)" % (json.dumps(ls[0]), json.dumps(ls[1])))
            ws.call("Page.navigate", {"url": base + path.split("#")[0]})
            if "#" in path:
                settle(ws, 0.5); ws.js("location.hash=%s" % json.dumps(path.split("#", 1)[1]))
            settle(ws)
            if js: ws.js(js); time.sleep(1.0)
            text = ws.js("document.body.innerText") or ""
            problems += ["%s: %s" % (name, p) for p in leak_check(name, text, forbid)]
            png = base64.b64decode(ws.call("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})["data"])
            staged[name] = png
            print("captured %-18s %7d bytes  (%d chars of page text checked)" % (name, len(png), len(text)))
        wait_js = "new Promise(function(resolve){var n=0;var t=setInterval(function(){n++;if((%s)||n>40){clearInterval(t);resolve(true);}},200);})"
        for name, path, js in LAB:
            for w, h in SIZES:
                ws.call("Emulation.setDeviceMetricsOverride", {"width": w, "height": h, "deviceScaleFactor": 1, "mobile": w < 700})
                ws.call("Page.navigate", {"url": base + path})
                settle(ws, 0.4)
                ready = "window.__replaySmoke&&window.__replaySmoke.frames>2" if name == "lab-replay" else "window.__labReady"
                ws.js(wait_js % ready)
                if js:
                    ws.js(js)
                    time.sleep(0.4)
                    ws.js(wait_js % "window.__mapReady")
                    time.sleep(0.8)
                text = ws.js("document.body.innerText") or ""
                problems += ["%s-%dx%d: %s" % (name, w, h, p) for p in leak_check(name, text, forbid)]
                png = base64.b64decode(ws.call("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})["data"])
                staged["%s-%dx%d" % (name, w, h)] = png
                print("captured %-22s %7d bytes" % ("%s-%dx%d" % (name, w, h), len(png)))
        if problems:
            print("LEAK CHECK FAILED, nothing written:\n  " + "\n  ".join(problems), file=sys.stderr)
            sys.exit(1)
        os.makedirs(a.out, exist_ok=True)
        for name, png in staged.items():
            with open(os.path.join(a.out, name + ".png"), "wb") as f: f.write(png)
        print("wrote %d screenshots to %s" % (len(staged), a.out))
    finally:
        for p in (chrome_p, srv):
            if p and p.poll() is None:
                p.terminate()
                try: p.wait(timeout=5)
                except subprocess.TimeoutExpired: p.kill()
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
