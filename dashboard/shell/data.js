export function esc(s) {
  return String(s == null ? "" : s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

export function finite(v) {
  const n = typeof v === "number" ? v : (typeof v === "string" && v.trim() !== "" ? Number(v) : NaN);
  return Number.isFinite(n) ? n : null;
}

export function fixed(v, d) {
  const n = finite(v);
  return n == null ? "—" : n.toFixed(d);
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function clockFromIso(iso) {
  if (typeof iso !== "string") return "";
  const m = iso.match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/);
  if (!m) return "";
  const mon = MONTHS[Number(m[2]) - 1] || m[2];
  return mon + " " + Number(m[3]) + " · " + m[4] + ":" + m[5];
}

export function relTime(nowTs, ts) {
  const n = finite(nowTs);
  const t = finite(ts);
  if (n == null || t == null) return "";
  const delta = n - t;
  const abs = Math.abs(delta);
  const tail = delta >= 0 ? "ago" : "ahead";
  if (abs < 90) return "just now";
  if (abs < 3600) return Math.round(abs / 60) + " min " + tail;
  if (abs < 86400) return Math.round(abs / 3600) + " h " + tail;
  return Math.round(abs / 86400) + " d " + tail;
}

export function durMin(min) {
  const n = finite(min);
  if (n == null) return "—";
  if (n < 90) return Math.round(n) + " min";
  const h = Math.floor(n / 60);
  const m = Math.round(n % 60);
  return h + " h " + (m ? m + " min" : "");
}

export function mmss(t) {
  const n = finite(t);
  if (n == null) return "—";
  const s = Math.max(0, Math.round(n));
  const m = Math.floor(s / 60);
  return m + ":" + String(s % 60).padStart(2, "0");
}

export function ageLabel(sec) {
  const n = finite(sec);
  if (n == null) return "";
  if (n < 90) return Math.round(n) + " s old";
  if (n < 3600) return Math.round(n / 60) + " min old";
  return (n / 3600).toFixed(1) + " h old";
}

async function getJSON(url) {
  const r = await fetch(url, { cache: "no-store" });
  if (!r.ok) throw new Error(r.status + " " + url);
  return r.json();
}

async function grab(url) {
  try {
    return { ok: true, data: await getJSON(url) };
  } catch (e) {
    return { ok: false, error: String(e.message || e) };
  }
}

function place(s) {
  if (typeof s !== "string") return null;
  const t = s.trim();
  if (!t || t.length > 64) return null;
  if (/[0-9]{1,3}\.[0-9]{3,}/.test(t)) return null;
  return t;
}

function methodOf(src) {
  if (src === "reported" || src === "telemetry") return "telemetry";
  if (src === "calculated" || src === "derived") return "calculated";
  if (src === "inferred") return "inferred";
  return "recorded";
}

function busOf(live) {
  const vb = (live && live.voltage_band) || {};
  return {
    volts: finite(vb.latest_v),
    band: typeof vb.band === "string" ? vb.band : "",
    ageSec: finite(vb.age_sec),
    hvFloor: finite(vb.hv_floor_v),
    liveFloor: finite(vb.live_floor_v),
  };
}

function healthOf(snap) {
  const lfp = snap.lfp_health || {};
  const rows = Array.isArray(lfp.brick_spread) ? lfp.brick_spread : [];
  const rest = rows.filter((r) => r && r.gate_ok === true && r.load === "rest" && finite(r.spread_mv) != null && finite(r.bus_v) != null && r.bus_v >= 200);
  const row = rest.length ? rest[rest.length - 1] : null;
  const base = lfp.baseline && typeof lfp.baseline === "object" ? lfp.baseline : {};
  return {
    spreadMv: row ? row.spread_mv : finite(base.spread_mv),
    packTemp: row ? finite(row.pack_temp_c) : null,
    nominalKwh: finite(lfp.nominal_full_pack_kwh),
    method: row ? "telemetry" : (finite(base.spread_mv) != null ? "recorded" : null),
  };
}

function carOf(car) {
  const p = car.provenance || {};
  return {
    phase: car.headline || car.phase || "Parked",
    stateLabel: car.state_label || "",
    gear: car.gear || "",
    soc: finite(car.soc_pct),
    rangeKm: finite(car.range_km),
    inside: finite(car.inside_temp_c),
    outside: finite(car.outside_temp_c),
    asOf: car.as_of || "",
    asOfTs: finite(car.as_of_ts),
    synthetic: car.synthetic === true,
    demoLabel: typeof car.demo_label === "string" ? car.demo_label : "",
    provenance: typeof p.soc_pct === "string" ? p.soc_pct : "",
  };
}

function voltsOf(snap) {
  const samples = (snap.gate_samples && snap.gate_samples.samples) || [];
  return samples.filter((s) => s && s.signal === "PackVoltage" && finite(s.value_num) != null && finite(s.ts) != null);
}

function kindMap(detail) {
  const columns = (detail && detail.columns) || {};
  const calc = new Set(columns.calculated || []);
  const inf = new Set(columns.inferred || []);
  return (id) => (calc.has(id) ? "calculated" : inf.has(id) ? "inferred" : "recorded");
}

function momentsFor(row, detail, volts, bus) {
  const drive = (detail && detail.drive) || row;
  const alias = drive.alias || row.alias;
  const t0 = finite(drive.started_ts);
  const t1 = finite(drive.ended_ts);
  const out = [];
  const samples = (detail && detail.samples) || [];
  let peak = null;
  samples.forEach((s) => {
    const p = finite(s.p_wheel_w);
    const t = finite(s.t_s);
    if (p == null || t == null) return;
    if (!peak || p > peak.v) peak = { v: p, t };
  });
  if (peak && t0 != null) {
    out.push({
      alias, signal: "power", t: peak.t, absTs: t0 + peak.t,
      value: peak.v / 1000, unit: "kW", title: "Peak power", method: "calculated",
    });
  }
  if (t0 != null && t1 != null) {
    const inside = volts.filter((s) => s.ts >= t0 && s.ts <= t1);
    if (inside.length) {
      let low = inside[0];
      inside.forEach((s) => { if (s.value_num < low.value_num) low = s; });
      const openBus = bus.hvFloor != null && low.value_num < bus.hvFloor;
      out.push({
        alias, signal: "PackVoltage", t: low.ts - t0, absTs: low.ts,
        value: low.value_num, unit: "V",
        title: openBus ? "Open-bus voltage" : "Pack voltage",
        method: "telemetry", openBus,
      });
    }
  }
  const events = Array.isArray(drive.events) ? drive.events : [];
  events.forEach((e, i) => {
    if (!e || e.published === false) return;
    const t = finite(e.t_s);
    if (t == null || t0 == null) return;
    out.push({
      alias, signal: "brake", eventIndex: i, t, absTs: t0 + t,
      value: finite(e.decel_mps2), unit: "m/s²", title: "Hard brake",
      method: "calculated", speedKmh: finite(e.speed_kmh),
    });
  });
  return out;
}

function cardBase(kind, alias, startTs, endTs, openFlag) {
  return { kind, alias, key: kind + ":" + alias, startTs, endTs, open: openFlag === true, absTs: endTs || startTs || 0 };
}

export function parseHash(hash) {
  const raw = String(hash || "#/").replace(/^#/, "");
  const parts = raw.split("/").filter(Boolean).map((p) => {
    try { return decodeURIComponent(p); } catch (e) { return p; }
  });
  return { name: parts[0] || "overview", a: parts[1] || "", b: parts[2] || "" };
}

export function hashFor(parts) {
  return "#/" + parts.filter((p) => p != null && p !== "").map((p) => encodeURIComponent(String(p))).join("/");
}

export async function loadModel() {
  const [snapR, carR, drivesR, chargesR, timeR, critR, tilesR] = await Promise.all([
    grab("/api/snapshot"),
    grab("/api/car"),
    grab("/api/drives"),
    grab("/api/charges"),
    grab("/api/timeline?days=120"),
    grab("/api/critical-segments"),
    grab("/api/tiles"),
  ]);
  const missing = [["snapshot", snapR], ["car", carR], ["drives", drivesR], ["timeline", timeR]].filter(([, r]) => !r.ok);
  if (missing.length) {
    return { error: missing.map(([n, r]) => n + " " + r.error).join(" · ") };
  }
  const snap = snapR.data;
  const car = carOf(carR.data || {});
  const bus = busOf(snap.live || {});
  const health = healthOf(snap);
  const volts = voltsOf(snap);
  const nowTs = car.asOfTs || finite(snap.live && snap.live.ts) || finite(snap.generated_ts) || 0;
  const list = ((drivesR.data && drivesR.data.drives) || []).filter((d) => d && typeof d.alias === "string");
  const byList = {};
  list.forEach((d) => { byList[d.alias] = d; });
  const chargeSessions = ((chargesR.ok && chargesR.data && chargesR.data.sessions) || []);
  const byCharge = {};
  chargeSessions.forEach((s) => { if (s && s.alias) byCharge[s.alias] = s; });
  const episodes = ((timeR.data && timeR.data.episodes) || []).filter((e) => e && e.alias && e.kind);
  const driveAliases = episodes.filter((e) => e.kind === "drive").map((e) => e.alias);
  list.filter((d) => d.kind === "drive" && !driveAliases.includes(d.alias)).forEach((d) => driveAliases.push(d.alias));
  const details = await Promise.all(driveAliases.map((alias) => grab("/api/drives/" + encodeURIComponent(alias))));
  const byAlias = {};
  driveAliases.forEach((alias, i) => {
    const detail = details[i].ok ? details[i].data : null;
    const row = byList[alias] || (detail && detail.drive) || {};
    byAlias[alias] = { detail, row, moments: detail ? momentsFor(row, detail, volts, bus) : [] };
  });
  const cards = [];
  const seen = new Set();
  episodes.forEach((ep) => {
    const alias = ep.alias;
    if (seen.has(ep.kind + ":" + alias)) return;
    seen.add(ep.kind + ":" + alias);
    const row = ep.kind === "drive" ? (byList[alias] || {}) : ep.kind === "charge" ? (byList[alias] || byCharge[alias] || {}) : {};
    const startTs = finite(ep.started_ts);
    const endTs = finite(ep.ended_ts);
    const card = cardBase(ep.kind, alias, startTs, endTs, ep.open === true);
    card.place = place(ep.place_label);
    card.when = clockFromIso(ep.started_at || row.started_at || "");
    card.summary = row.summary || "";
    if (ep.kind === "drive") {
      card.title = fixed(row.distance_km != null ? row.distance_km : ep.distance_km, 1) + " km";
      card.line = durMin(row.duration_min != null ? row.duration_min : ep.duration_min) + " · " + (finite(row.wh_per_km != null ? row.wh_per_km : ep.wh_per_km) == null ? "Wh/km withheld" : fixed(row.wh_per_km != null ? row.wh_per_km : ep.wh_per_km, 0) + " Wh/km");
      card.energy = finite(row.energy_used_kwh != null ? row.energy_used_kwh : ep.energy_kwh);
      card.energyMethod = methodOf(row.energy_source || ep.energy_source);
      card.wh = finite(row.wh_per_km != null ? row.wh_per_km : ep.wh_per_km);
    } else if (ep.kind === "charge") {
      const session = byCharge[alias] || {};
      card.title = (row.charger_kind || session.charger_kind || "Charge") + " charge";
      const a = finite(row.start_soc != null ? row.start_soc : session.start_soc);
      const b = finite(row.end_soc != null ? row.end_soc : session.end_soc);
      card.line = (a != null && b != null ? fixed(a, 0) + "–" + fixed(b, 0) + "% · " : "") + (finite(row.energy_added_kwh != null ? row.energy_added_kwh : session.energy_added_kwh) == null ? "energy withheld" : fixed(row.energy_added_kwh != null ? row.energy_added_kwh : session.energy_added_kwh, 1) + " kWh");
      card.session = session;
      card.row = row;
      card.energyMethod = methodOf(row.energy_source || session.energy_source);
    } else {
      card.title = "Parked";
      const drain = finite(ep.energy_drain_kwh);
      const openBit = ep.open ? "Still open" : durMin(ep.duration_min);
      card.line = openBit + (drain == null ? "" : " · " + fixed(drain, 2) + " kWh");
      card.fields = ep;
    }
    cards.push(card);
  });
  list.filter((d) => d.kind === "drive" && !seen.has("drive:" + d.alias)).forEach((d) => {
    const alias = d.alias;
    seen.add("drive:" + alias);
    const card = cardBase("drive", alias, finite(d.started_ts), finite(d.ended_ts), false);
    card.when = clockFromIso(d.started_at || "");
    card.summary = d.summary || "";
    card.title = fixed(d.distance_km, 1) + " km";
    card.line = durMin(d.duration_min) + " · " + (finite(d.wh_per_km) == null ? "Wh/km withheld" : fixed(d.wh_per_km, 0) + " Wh/km");
    card.energy = finite(d.energy_used_kwh);
    card.energyMethod = methodOf(d.energy_source);
    card.wh = finite(d.wh_per_km);
    cards.push(card);
  });
  Object.keys(byAlias).forEach((alias) => {
    byAlias[alias].moments.forEach((m) => {
      const card = cardBase("moment", alias + ":" + m.signal + ":" + Math.round(m.t), m.absTs, m.absTs, false);
      card.alias = alias;
      card.signal = m.signal;
      card.t = m.t;
      card.absTs = m.absTs;
      card.title = m.title;
      card.line = fixed(m.value, m.unit === "kW" ? 1 : m.unit === "V" ? 1 : 2) + " " + m.unit;
      card.method = m.method;
      card.moment = m;
      card.when = "T+" + mmss(m.t);
      cards.push(card);
    });
  });
  cards.sort((a, b) => {
    const ra = a.kind === "park" && a.open ? nowTs + 5 : (a.kind === "moment" ? a.absTs : (a.endTs || a.startTs || 0));
    const rb = b.kind === "park" && b.open ? nowTs + 5 : (b.kind === "moment" ? b.absTs : (b.endTs || b.startTs || 0));
    return rb - ra || String(a.key).localeCompare(String(b.key));
  });
  const drives = cards.filter((c) => c.kind === "drive");
  const charges = cards.filter((c) => c.kind === "charge");
  return {
    error: "",
    snap, car, bus, health, volts, nowTs, cards, byAlias, byCharge,
    lastDrive: drives[0] || null,
    lastCharge: charges[0] || null,
    privacy: !!(snap.source && snap.source.privacy === true),
    synthetic: car.synthetic || !!(snap.source && snap.source.synthetic),
    demoLabel: car.demoLabel || (snap.source && snap.source.demo_label) || "",
    criticalCount: critR.ok && critR.data && Array.isArray(critR.data.segments) ? critR.data.segments.length : 0,
    tilesReady: !!(tilesR.ok && tilesR.data && tilesR.data.ready),
    trackNote: {},
  };
}

export function latestOf(model, kind) {
  return model.cards.find((c) => c.kind === kind) || null;
}

export function findCard(model, kind, alias) {
  if (!alias) return null;
  return model.cards.find((c) => c.kind === kind && (c.alias === alias || c.key === alias)) || null;
}

export function defaultMoment(model) {
  return model.cards.find((c) => c.kind === "moment" && c.signal === "PackVoltage")
    || model.cards.find((c) => c.kind === "moment")
    || null;
}

export function findMoment(model, alias, signal) {
  if (!alias) return defaultMoment(model);
  const exact = model.cards.find((c) => c.kind === "moment" && c.alias === alias && (!signal || c.signal === signal));
  return exact || model.cards.find((c) => c.kind === "moment" && c.alias === alias) || defaultMoment(model);
}

const BANNED = new Set(["lat", "lon", "lng", "latitude", "longitude", "vin", "gps", "home"]);

export function dig(obj, path) {
  const parts = String(path || "").split(".");
  let cur = obj;
  for (const p of parts) {
    if (BANNED.has(p.toLowerCase())) return undefined;
    if (cur == null || typeof cur !== "object") return undefined;
    cur = cur[p];
  }
  if (cur && typeof cur === "object") return undefined;
  return cur;
}

export function openStream(onLive, onHello) {
  const es = new EventSource("/api/stream?interval=20");
  es.addEventListener("hello", (ev) => {
    let mode = "";
    try { mode = JSON.parse(ev.data).mode || ""; } catch (e) { mode = ""; }
    if (onHello) onHello(mode);
  });
  es.addEventListener("live", (ev) => {
    try {
      const data = JSON.parse(ev.data);
      if (data && data.live) onLive(data.live);
    } catch (e) { return; }
  });
  return es;
}

export function applyLive(model, live) {
  if (!live || typeof live !== "object") return;
  if (typeof live.phase === "string" && live.phase) model.car.phase = live.headline || live.phase;
  if (typeof live.state_label === "string") model.car.stateLabel = live.state_label;
  const soc = finite(live.soc_pct);
  if (soc != null) model.car.soc = soc;
  if (live.voltage_band) model.bus = busOf(live);
  const ts = finite(live.ts);
  if (ts != null) model.nowTs = ts;
  model.ticking = true;
}

export function columnKind(detail, id) {
  return kindMap(detail)(id);
}

export function pointsOf(samples, tKey, vKey, scale) {
  const out = [];
  (samples || []).forEach((s) => {
    const t = finite(s[tKey]);
    const raw = finite(s[vKey]);
    if (t == null || raw == null) return;
    out.push({ t, v: scale ? scale(raw) : raw });
  });
  return out;
}

export async function trackNote(alias) {
  const r = await grab("/api/drives/" + encodeURIComponent(alias) + "/track");
  if (!r.ok) return r.error.indexOf("404") >= 0 ? "Geographic track withheld." : "";
  const doc = r.data || {};
  const n = Array.isArray(doc.points) ? doc.points.length : 0;
  if (doc.reason === "shorter_than_strip" || n === 0) return "Map track withheld. The line is relative metres.";
  return "Privacy strip kept " + n + " points. The line is relative metres, not a map.";
}
