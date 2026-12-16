#!/usr/bin/env python3
import base64, json, os, re, shutil, socket, struct, subprocess, sys, tempfile, time, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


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
            raise RuntimeError(buf[:120].decode(errors="replace"))
        self.buf = buf.split(b"\r\n\r\n", 1)[1]
        self.n = 0

    def _read(self, k):
        while len(self.buf) < k:
            c = self.s.recv(65536)
            if not c:
                raise EOFError("devtools closed")
            self.buf += c
        out, self.buf = self.buf[:k], self.buf[k:]
        return out

    def _recv(self):
        data = b""
        while True:
            b0, b1 = self._read(2)
            ln = b1 & 0x7F
            if ln == 126:
                ln = struct.unpack(">H", self._read(2))[0]
            elif ln == 127:
                ln = struct.unpack(">Q", self._read(8))[0]
            payload = self._read(ln)
            op = b0 & 0x0F
            if op == 8:
                raise EOFError("devtools closed")
            if op in (9, 10):
                continue
            data += payload
            if b0 & 0x80:
                return data.decode("utf-8")

    def call(self, method, params=None):
        self.n += 1
        msg = json.dumps({"id": self.n, "method": method, "params": params or {}}).encode()
        mask = os.urandom(4)
        n = len(msg)
        hdr = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + struct.pack(">H", n))
        self.s.sendall(hdr + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(msg)))
        while True:
            r = json.loads(self._recv())
            if r.get("id") == self.n:
                if "error" in r:
                    raise RuntimeError("%s: %s" % (method, r["error"]))
                return r.get("result", {})

    def js(self, expr):
        r = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
        res = r.get("result", {})
        if res.get("subtype") == "error":
            raise RuntimeError(res.get("description") or expr)
        return res.get("value")


def find_chrome():
    for c in [os.environ.get("CHROME"), "google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]:
        if c and (shutil.which(c) or os.path.isfile(c)):
            return shutil.which(c) or c
    return None


def shot(ws, path):
    png = base64.b64decode(ws.call("Page.captureScreenshot", {"format": "png"})["data"])
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(png)
    print("wrote", path, len(png))


def main():
    chrome = find_chrome()
    if not chrome:
        print("replay-smoke: no Chrome, browser check skipped")
        return 0
    out = os.environ.get("REPLAY_SMOKE_OUT", "/tmp/replay-smoke")
    os.makedirs(out, exist_ok=True)
    base = os.environ.get("REPLAY_BASE")
    srv = None
    tmp = tempfile.mkdtemp(prefix="replay-smoke-")
    if not base:
        data = os.path.join(tmp, "data")
        os.makedirs(data)
        bin_path = os.environ.get("CONTACTOR_BIN", os.path.join(ROOT, "engine/target/debug/contactor"))
        env = dict(os.environ, CONTACTOR_DATA_DIR=data, DASHBOARD_MODE="replay")
        env.pop("SQLITE_DB_PATH", None)
        srv = subprocess.Popen([bin_path, "serve", "--mode", "replay", "--port", "0", "--dashboard-dir", os.path.join(ROOT, "dashboard")],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        line = srv.stdout.readline()
        m = re.search(r"LISTENING http://127\.0\.0\.1:(\d+)", line)
        if not m:
            sys.exit("dashboard did not start: %s" % line)
        base = "http://127.0.0.1:" + m.group(1)
    drives = json.load(urllib.request.urlopen(base + "/api/drives"))
    trip = next(d["id"] for d in drives["drives"] if d.get("kind") != "charge")
    prof = os.path.join(tmp, "profile")
    chrome_p = subprocess.Popen([chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
                                 "--remote-debugging-port=0", "--user-data-dir=" + prof, "--window-size=1440,900", "about:blank"],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        port_file = os.path.join(prof, "DevToolsActivePort")
        for _ in range(100):
            if os.path.isfile(port_file) and len(open(port_file).read().split()) >= 2:
                break
            time.sleep(0.1)
        else:
            sys.exit("Chrome did not expose DevTools")
        dport = open(port_file).read().split()[0]
        pages = json.load(urllib.request.urlopen("http://127.0.0.1:%s/json/list" % dport))
        ws = WS([p for p in pages if p["type"] == "page"][0]["webSocketDebuggerUrl"])
        ws.call("Page.enable")
        ws.call("Runtime.enable")
        ws.call("Console.enable")
        ws.call("Emulation.setDeviceMetricsOverride", {"width": 1440, "height": 900, "deviceScaleFactor": 1, "mobile": False})
        ws.call("Page.navigate", {"url": base + "/replay?trip=" + urllib.parse.quote(trip)})
        ready = None
        logs = []
        for _ in range(80):
            time.sleep(0.25)
            ready = ws.js("window.__replaySmoke || null")
            logs = ws.js("window.__console || []")
            if ready and ready.get("frames", 0) > 3 and ready.get("ready"):
                break
        if not ready or ready.get("frames", 0) < 1:
            text = ws.js("document.body ? document.body.innerText : ''") or ""
            sys.exit("replay did not render a frame: %s\n%s" % (ready, text[:500]))
        if ready.get("variant") != "standard" or ready.get("frontLightBar") or ready.get("lengthMm") != 4794:
            sys.exit("expected the Standard shell, got %s" % ready)
        if not ready.get("env") or ready.get("tone") != "ACESFilmic" or ready.get("output") != "srgb":
            sys.exit("lighting contract failed: %s" % ready)
        if abs(float(ready.get("curbKg") or 0) - 1992.0) > 1e-6 or abs(float(ready.get("gamma") or 0) - 0.04) > 1e-9:
            sys.exit("curb mass did not come from the kernel: %s" % ready)
        ws.js("window.__hud = JSON.parse(localStorage.getItem('contactor.replay.hud')||'null')")
        text = ws.js("document.body.innerText") or ""
        if re.search(r"\b-?\d{1,2}\.\d{4,}\b", text) and "lat" in text.lower():
            sys.exit("page text looks like coordinates")
        for banned in ("latitude", "longitude", "home pin"):
            if banned in text.lower():
                sys.exit("page text contains %s" % banned)
        if "1,992 kg curb, no occupants" not in text:
            sys.exit("mass label missing: %s" % text[:400])
        if "KM/H" not in text:
            sys.exit("speed readout missing")
        for _ in range(40):
            gone = ws.js("document.getElementById('card').style.display==='none'")
            if gone:
                break
            time.sleep(0.2)
        if not ws.js("document.getElementById('card').style.display==='none'"):
            sys.exit("title card did not fade out")
        ws.js("(function(){var s=document.getElementById('scrub'); s.value=3500; s.dispatchEvent(new Event('input'));})()")
        time.sleep(0.5)
        shot(ws, os.path.join(out, "replay-driver.png"))
        ws.js("(function(){var b=[].find.call(document.querySelectorAll('#popover button, .presets button'), function(x){return x.textContent==='clean'}); if(!document.getElementById('popover').classList.contains('open')) document.getElementById('hud-settings').click(); b=[].find.call(document.querySelectorAll('button'), function(x){return x.textContent==='clean'}); b.click();})()")
        time.sleep(0.3)
        hidden = ws.js("document.getElementById('speed-readout').classList.contains('hidden') && document.getElementById('graphs').childElementCount===0 && document.getElementById('elapsed').classList.contains('hidden')")
        if not hidden:
            sys.exit("Clean preset did not hide the HUD")
        shot(ws, os.path.join(out, "replay-clean.png"))
        saved = ws.js("JSON.parse(localStorage.getItem('contactor.replay.hud'))")
        if not saved or saved.get("speed") or saved.get("graphs", {}).get("speed"):
            sys.exit("Clean preset was not stored: %s" % saved)
        ws.call("Page.reload", {"ignoreCache": True})
        for _ in range(80):
            time.sleep(0.25)
            ready = ws.js("window.__replaySmoke || null")
            if ready and ready.get("frames", 0) > 3:
                break
        again = ws.js("JSON.parse(localStorage.getItem('contactor.replay.hud'))")
        still = ws.js("document.getElementById('speed-readout').classList.contains('hidden') && document.getElementById('graphs').childElementCount===0")
        if not still or not again or again.get("preset") != "clean":
            sys.exit("HUD toggle did not persist: %s hidden=%s" % (again, still))
        for _ in range(40):
            if ws.js("document.getElementById('card').style.display==='none'"):
                break
            time.sleep(0.2)
        ws.js("(function(){if(!document.getElementById('popover').classList.contains('open')) document.getElementById('hud-settings').click(); [].find.call(document.querySelectorAll('button'), function(x){return x.textContent==='engineer'}).click(); document.getElementById('popover').classList.remove('open'); var s=document.getElementById('scrub'); s.value=4200; s.dispatchEvent(new Event('input'));})()")
        time.sleep(0.6)
        ngraphs = ws.js("document.getElementById('graphs').childElementCount")
        labels = ws.js("[].map.call(document.querySelectorAll('.graph i'), function(n){return n.textContent}).join(',')")
        if ngraphs < 4:
            sys.exit("Engineer preset showed %s graphs" % ngraphs)
        if "inferred" not in (labels or ""):
            sys.exit("inferred graphs were not labeled: %s" % labels)
        shot(ws, os.path.join(out, "replay-engineer.png"))
        ws.js("document.querySelector('.graph').click()")
        time.sleep(0.3)
        detail = ws.js("document.getElementById('detail').innerText") or ""
        if "interpolated" not in detail.lower() and "sample" not in detail.lower():
            sys.exit("detail panel did not label samples: %s" % detail[:400])
        if "curb, no occupants" not in detail:
            sys.exit("detail panel missing curb-mass label")
        shot(ws, os.path.join(out, "replay-detail.png"))
        pixels = ws.js("(function(){var c=document.getElementById('view'); var gl=c.getContext('webgl2')||c.getContext('webgl'); var pix=new Uint8Array(4); gl.readPixels(720,450,1,1,gl.RGBA,gl.UNSIGNED_BYTE,pix); return [pix[0],pix[1],pix[2],pix[3]];})()")
        print("center pixel", pixels)
        print("replay-smoke: PASS variant=%s frames=%s graphs=%s" % (ready.get("variant"), ready.get("frames"), ngraphs))
        return 0
    finally:
        if chrome_p.poll() is None:
            chrome_p.terminate()
        if srv and srv.poll() is None:
            srv.terminate()


if __name__ == "__main__":
    import urllib.parse
    sys.exit(main() or 0)
