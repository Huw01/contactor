import { mountMap } from "/lab/map.js";
import { placeLine } from "/lab/copy.js";
import { loadShell, loadDrive, loadTrack, loadWiki, packVoltageDuring } from "/shell/data.js";
import { createStage } from "/shell/stage.js";
import { mountSheet } from "/shell/sheet.js";
import { paintGraph, timeAt, nearest } from "/shell/graph.js";

const $ = (id) => document.getElementById(id);
const MI = 0.621371;
const state = {
  snapshot: null,
  car: null,
  sessions: [],
  rows: [],
  tiles: [],
  wiki: [],
  docs: new Map(),
  tracks: new Map(),
  clock: null,
  stream: "off",
  imperial: localStorage.getItem("contactor.shell.units") === "mi",
  cursor: 0,
  playing: true,
  rate: 4,
  stage: null,
  map: null,
  sheet: null,
  gen: 0,
  navDepth: 0,
};
let navDepth = 0;

function esc(v) {
  return String(v == null ? "" : v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}
function finite(v) {
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}
function n(v, d) {
  const x = finite(v);
  return x == null ? "—" : x.toFixed(d);
}
function offOf(iso) {
  const m = /([+-])(\d{2}):(\d{2})$/.exec(iso || "");
  if (!m) return 0;
  return (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 3600 + Number(m[3]) * 60);
}
function shifted(ts, off) { return new Date((Number(ts) + off) * 1000); }
function whenOf(ts, iso) {
  const d = shifted(ts, offOf(iso));
  const mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  const h = d.getUTCHours();
  const h12 = h % 12 === 0 ? 12 : h % 12;
  const part = h < 5 ? "Night" : h < 12 ? "Morning" : h < 17 ? "Afternoon" : h < 21 ? "Evening" : "Night";
  return `${mon[d.getUTCMonth()]} ${d.getUTCDate()} · ${part} · ${h12}:${String(d.getUTCMinutes()).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
}
function clock(t) {
  const s = Math.max(0, Math.round(finite(t) || 0));
  return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
}
const fmt = {
  dist(km) {
    const x = finite(km);
    if (x == null) return "—";
    return state.imperial ? (x * MI).toFixed(1) + " mi" : x.toFixed(1) + " km";
  },
  spd(kmh) {
    const x = finite(kmh);
    if (x == null) return "—";
    return Math.round(state.imperial ? x * MI : x) + (state.imperial ? " mph" : " km/h");
  },
  temp(c) {
    const x = finite(c);
    if (x == null) return "—";
    return state.imperial ? Math.round(x * 9 / 5 + 32) + "°F" : x.toFixed(1) + "°C";
  },
  wh(v) {
    const x = finite(v);
    if (x == null) return "withheld";
    return state.imperial ? Math.round(x * 1.60934) + " Wh/mi" : Math.round(x) + " Wh/km";
  },
};
function tag(kind, text) {
  const k = kind || "";
  return `<span class="tag ${esc(k)}">${esc(text || k || "reported")}</span>`;
}
function drives() { return state.rows.filter((r) => r.kind === "drive"); }
function chargeRows() { return state.sessions.slice().sort((a, b) => (b.started_ts || 0) - (a.started_ts || 0)); }
function rowByAlias(alias) { return state.rows.find((r) => r.alias === alias) || null; }
function sessionByAlias(alias) { return state.sessions.find((s) => s.alias === alias) || null; }

function parseRoute() {
  const p = location.hash.replace(/^#\/?/, "").split("/").filter(Boolean).map(decodeURIComponent);
  if (p[0] === "drive" && p[1]) {
    if (p[2] === "moment") {
      if (p[3] === "signal" && p[4]) return { name: "moment", alias: p[1], kind: "signal", id: p[4] };
      if (p[3] === "brake" && p[4]) return { name: "moment", alias: p[1], kind: "brake", id: p[4] };
      return { name: "moment", alias: p[1], kind: "pack", id: "PackVoltage" };
    }
    return { name: "drive", alias: p[1] };
  }
  if (p[0] === "drives") return { name: "drives" };
  if (p[0] === "charges") return { name: "charges" };
  if (p[0] === "charge" && p[1]) return { name: "charge", alias: p[1] };
  if (p[0] === "dashcam") return { name: "dashcam" };
  if (p[0] === "pack") return { name: "pack" };
  if (p[0] === "why" && p[1]) return { name: "why", slug: p[1] };
  if (p[0] === "why") return { name: "why" };
  return { name: "overview" };
}

function parentPath(route) {
  if (route.name === "moment" || route.name === "drive") return route.name === "moment" ? "drive/" + encodeURIComponent(route.alias) : "";
  if (route.name === "charge") return "charges";
  if (route.name === "why" && route.slug) return "why";
  return "";
}

function go(path, mode) {
  const url = path ? "/shell#/" + String(path).replace(/^\/+/, "") : "/shell#/";
  if (mode === "replace") history.replaceState({ shell: 1 }, "", url);
  else {
    history.pushState({ shell: 1 }, "", url);
    navDepth += 1;
  }
  render();
}

function back() {
  const route = parseRoute();
  if (route.name === "overview") return;
  if (navDepth > 0) history.back();
  else go(parentPath(route), "replace");
}

function sectionOf(route) {
  if (route.name === "charges" || route.name === "charge") return "charges";
  if (route.name === "dashcam") return "dashcam";
  if (route.name === "why") return "why";
  if (route.name === "drives" || route.name === "drive" || route.name === "moment") return route.name === "overview" ? "now" : "drives";
  return "now";
}

function paintRail(route) {
  const sec = sectionOf(route);
  const items = [["now", "Now", ""], ["drives", "Drives", "drives"], ["charges", "Charge", "charges"], ["dashcam", "Cam", "dashcam"], ["why", "Why", "why"]];
  $("rail").innerHTML = items.map(([id, label, path]) => `<button type="button" data-go="${esc(path)}" class="${sec === id ? "on" : ""}" ${sec === id ? "aria-current=\"page\"" : ""}>${esc(label)}</button>`).join("");
  $("rail").querySelectorAll("button").forEach((b) => b.addEventListener("click", () => go(b.dataset.go)));
}

function paintHud() {
  const car = state.car;
  if (!car) { $("hud").innerHTML = ""; return; }
  const phase = (state.clock && state.clock.phase) || car.headline || car.phase || "Now";
  const soc = state.clock && finite(state.clock.soc_pct) != null ? state.clock.soc_pct : car.soc_pct;
  const bits = [`<span class="pill"><span class="dot"></span><b>${esc(String(phase).slice(0, 18))}</b></span>`];
  if (finite(soc) != null) bits.push(`<span class="pill">${esc(n(soc, 0))}% <i>soc</i></span>`);
  if (state.stream === "linked") bits.push(`<span class="pill">${state.snapshot && state.snapshot.source && state.snapshot.source.mode === "replay" ? "replay clock" : "stream"}</span>`);
  $("hud").innerHTML = bits.join("");
}

function crumb(text, showBack) {
  $("crumb").textContent = text;
  $("back").hidden = !showBack;
  $("units").textContent = state.imperial ? "mi" : "km";
}

function phoneFraction(route) {
  if (route.name === "moment") return 0.4;
  if (route.name === "drive") return 0.56;
  if (route.name === "charges" || route.name === "charge") return 0.68;
  return 0.62;
}

async function docFor(alias) {
  if (state.docs.has(alias)) return state.docs.get(alias);
  const doc = await loadDrive(alias);
  state.docs.set(alias, doc);
  return doc;
}

function voltageFor(row) {
  return packVoltageDuring(state.snapshot, row || {});
}

function signalById(doc, id) {
  return ((doc && doc.signals) || []).find((s) => s.id === id) || null;
}

function speedPts(samples) {
  return (samples || []).filter((s) => finite(s.t_s) != null && finite(s.v_dash_ms) != null).map((s) => [s.t_s, s.v_dash_ms * 3.6 * (state.imperial ? MI : 1)]);
}
function powerPts(samples) {
  return (samples || []).filter((s) => finite(s.t_s) != null && finite(s.p_wheel_w) != null).map((s) => [s.t_s, s.p_wheel_w / 1000]);
}

function valueNear(pts, t) {
  const hit = nearest(pts.map((p) => [p[0], p[1]]), t);
  return hit ? hit[1] : null;
}

async function syncStage(route, doc) {
  const stage = state.stage;
  if (route.name === "drive" || route.name === "moment") {
    const samples = (doc && doc.samples) || [];
    if (stage.mode() !== "drive" || stage._alias !== route.alias) {
      stage._alias = route.alias;
      await stage.showDrive(samples, { stripped: doc && doc.ends_stripped });
      stage.setRate(state.rate);
      stage.setPlaying(state.playing);
      const dur = stage.duration();
      const t = route.name === "moment" ? momentTime(route, doc) : dur * 0.52;
      state.cursor = t;
      stage.seek(t);
      if (route.name === "moment") {
        state.playing = false;
        stage.setPlaying(false);
      }
    } else if (route.name === "moment") {
      const t = momentTime(route, doc);
      state.cursor = t;
      stage.seek(t);
      stage.setPlaying(false);
      state.playing = false;
    }
    $("playbar").hidden = false;
    paintPlay(route, doc);
    await syncMap(route, doc);
    return;
  }
  stage._alias = null;
  $("playbar").hidden = true;
  $("overlay").hidden = true;
  await stage.showStudio();
  await syncMap(route, null);
}

function momentTime(route, doc) {
  const row = rowByAlias(route.alias) || (doc && doc.drive) || {};
  if (route.kind === "brake") {
    const ev = ((doc.drive || {}).events || [])[Number(route.id)] || ((doc.drive || {}).events || [])[0];
    if (ev && finite(ev.t_s) != null) return ev.t_s;
  }
  if (route.kind === "pack") {
    const volts = voltageFor(row);
    if (volts.length) return volts[0].t;
  }
  if (route.kind === "signal") {
    const sig = signalById(doc, route.id);
    if (sig && sig.samples && sig.samples.length) return sig.samples[Math.floor(sig.samples.length / 2)].t_s;
  }
  const dur = (doc.samples && doc.samples.length) ? doc.samples[doc.samples.length - 1].t_s : 0;
  return dur * 0.35;
}

async function syncMap(route, doc) {
  if (!state.map) return;
  let track = null;
  if (route.name === "drive" || route.name === "moment") {
    if (!state.tracks.has(route.alias)) {
      try { state.tracks.set(route.alias, await loadTrack(route.alias)); }
      catch (e) { state.tracks.set(route.alias, { omitted: true, body: null }); }
    }
    track = state.tracks.get(route.alias);
  }
  const points = track && track.body && Array.isArray(track.body.points) ? track.body.points : [];
  const loc = state.car && state.car.location;
  const hidden = !!(track && track.omitted) || (state.car && state.car.coordinates === "omitted" && !points.length);
  state.map.update({
    tracks: points.length ? [{ points, color: "#5ff0d8", alias: route.alias || "" }] : [],
    charges: [],
    car: loc && finite(loc.lon) != null ? { lon: loc.lon, lat: loc.lat, phase: state.car.phase } : null,
    hidden,
    driving: state.car && state.car.phase === "Driving",
  });
  state.map.resize();
}

function paintPlay(route, doc) {
  const dur = state.stage.duration();
  $("playbar").innerHTML =
    `<button type="button" id="pp">${state.playing ? "Pause" : "Play"}</button>` +
    `<input id="scrub" type="range" min="0" max="${dur || 1}" step="0.1" value="${state.cursor || 0}" aria-label="Time in drive">` +
    `<span class="time" id="clock">${esc(clock(state.cursor))}</span>` +
    [1, 4, 16].map((r) => `<button type="button" data-rate="${r}" class="${state.rate === r ? "on" : ""}">${r}×</button>`).join("") +
    `<a class="primary quiet" href="/replay?trip=${encodeURIComponent(route.alias)}">Ride Replay</a>`;
  $("pp").addEventListener("click", () => {
    state.playing = !state.playing;
    state.stage.setPlaying(state.playing);
    $("pp").textContent = state.playing ? "Pause" : "Play";
  });
  $("scrub").addEventListener("input", () => {
    state.playing = false;
    state.stage.setPlaying(false);
    state.cursor = Number($("scrub").value);
    state.stage.seek(state.cursor);
    $("pp").textContent = "Play";
    if (route.name === "moment") paintOverlay(route, doc, state.cursor);
    paintSpark(doc, state.cursor);
  });
  $("playbar").querySelectorAll("[data-rate]").forEach((b) => b.addEventListener("click", () => {
    state.rate = Number(b.dataset.rate);
    state.stage.setRate(state.rate);
    paintPlay(route, doc);
  }));
}

function overviewHtml() {
  const car = state.car || {};
  const prov = car.provenance || {};
  const lfp = (state.snapshot && state.snapshot.lfp_health) || {};
  const spreads = lfp.brick_spread || [];
  const latest = spreads.length ? spreads[spreads.length - 1] : null;
  const base = lfp.baseline || null;
  const last = drives()[0];
  const charge = chargeRows()[0];
  const model = state.snapshot && state.snapshot.source && state.snapshot.source.vehicle && state.snapshot.source.vehicle.model;
  const delta = latest && base && finite(latest.spread_mv) != null && finite(base.spread_mv) != null ? latest.spread_mv - base.spread_mv : null;
  let health = `<button class="health" type="button" data-go="pack"><span class="kicker">Pack</span><strong>No spread sample</strong><em>Battery health needs a brick-spread reading.</em></button>`;
  if (latest) {
    health = `<button class="health" type="button" data-go="pack"><span class="kicker">Pack ${tag("telemetry", "measured")}</span><strong>${esc(n(latest.spread_mv, 2))} mV spread</strong><em>${base ? `baseline ${esc(n(base.spread_mv, 2))} mV · source ${esc(base.source)}` : "no baseline"}${delta == null ? "" : ` · difference ${esc(n(delta, 2))} mV ${tag("calculated", "calculated")}`}${finite(lfp.nominal_full_pack_kwh) != null ? ` · nominal ${esc(n(lfp.nominal_full_pack_kwh, 1))} kWh` : ""}</em></button>`;
  }
  const driveCard = last
    ? `<button class="card" type="button" data-go="drive/${encodeURIComponent(last.alias)}"><span class="kicker">Last drive</span><strong>${esc(whenOf(last.started_ts, last.started_at))}</strong><p>${esc(last.summary || "")}</p><div class="row"><div><i>Distance</i><b>${esc(fmt.dist(last.distance_km))}</b></div><div><i>Energy</i><b>${esc(n(last.energy_used_kwh, 1))} kWh</b></div><div><i>Use</i><b>${esc(fmt.wh(last.wh_per_km))}</b></div></div></button>`
    : `<p class="note">No drive in this record yet.</p>`;
  const chargeCard = charge
    ? `<button class="card charge" type="button" data-go="charge/${encodeURIComponent(charge.alias)}"><span class="kicker">Last charge ${tag(charge.energy_source ? "telemetry" : "", charge.energy_source || "source not in record")}</span><strong>${esc(charge.charger_kind || "Charge")}</strong><p>${esc(whenOf(charge.started_ts, charge.started_at))}</p><div class="row"><div><i>Added</i><b>${esc(n(charge.energy_added_kwh, 1))} kWh</b></div><div><i>Battery</i><b>${esc(n(charge.start_soc, 0))}→${esc(n(charge.end_soc, 0))}%</b></div><div><i>Peak</i><b>${esc(n(charge.peak_kw, 1))} kW</b></div></div></button>`
    : `<p class="note">No charge in this record yet.</p>`;
  const where = placeLine(car);
  return `<p class="kicker">Now ${tag(prov.phase || "", prov.phase || "record")}</p>` +
    `<h1>${esc(car.headline || car.phase || "Car")}</h1>` +
    `<p class="lede">${esc([model, where, car.state_label].filter(Boolean).join(" · "))}</p>` +
    `<div class="stats"><div><b>${esc(n(car.soc_pct, 0))}<small>%</small></b><i>Battery ${tag(prov.soc_pct || "")}</i></div><div><b>${esc(fmt.dist(car.range_km))}</b><i>Range ${tag(prov.range_km || "")}</i></div><div><b>${esc(fmt.temp(car.outside_temp_c))}</b><i>Outside ${tag(prov.outside_temp_c || "")}</i></div></div>` +
    health + driveCard + chargeCard +
    `<div class="links"><button type="button" data-go="dashcam">Dashcam</button><button type="button" data-go="why/lfp-top-balance">Why this pack number?</button><button type="button" data-go="why/hv-contactor-precharge">Why PackVoltage?</button></div>` +
    footer();
}

function footer() {
  const car = state.car || {};
  const bits = [];
  if (car.demo_label) bits.push(car.demo_label);
  if (car.synthetic) bits.push("synthetic");
  const q = state.snapshot && state.snapshot.source && state.snapshot.source.data_quality;
  if (q && q.wake_frames_quarantined) bits.push(q.wake_frames_quarantined + " wake frames quarantined");
  return `<p class="foot">${esc(bits.join(" · "))}</p>`;
}

function drivesHtml() {
  const list = drives();
  if (!list.length) return `<p class="note">No drives in this record.</p>`;
  return list.map((d) => `<button class="card" type="button" data-go="drive/${encodeURIComponent(d.alias)}"><span class="kicker">Drive</span><strong>${esc(whenOf(d.started_ts, d.started_at))}</strong><p>${esc(d.summary || "")}</p></button>`).join("") + footer();
}

function driveHtml(doc) {
  const d = doc.drive || {};
  const cols = doc.columns || {};
  const calc = new Set(cols.calculated || []);
  const inf = new Set(cols.inferred || []);
  const speedTag = calc.has("v_dash_ms") ? tag("calculated", "calculated") : tag("", "reported");
  const powerTag = calc.has("p_wheel_w") ? tag("calculated", "calculated") : tag("", "reported");
  const events = d.events || [];
  const volts = voltageFor(d);
  const signals = doc.signals || [];
  const eventHtml = events.length
    ? events.map((ev, i) => `<button class="card" type="button" data-go="drive/${encodeURIComponent(d.alias)}/moment/brake/${i}"><span class="kicker">Hard brake ${ev.published ? tag("calculated", "published") : tag("rejected", "withheld")}</span><strong>${esc(n(ev.decel_mps2, 2))} m/s²</strong><p>${esc(fmt.spd(ev.speed_kmh))} at ${esc(clock(ev.t_s))}</p></button>`).join("")
    : `<p class="note">${esc((d.notes || []).find((line) => /brak/i.test(line)) || "No hard-brake event in this drive.")}</p>`;
  const sigHtml = signals.map((s) => `<button type="button" data-go="drive/${encodeURIComponent(d.alias)}/moment/signal/${encodeURIComponent(s.id)}">${esc(s.id)} ${tag(s.kind, s.kind)}${s.source ? " " + tag("inferred", s.source) : ""}</button>`).join("");
  const voltBtn = volts.length
    ? `<button type="button" class="primary" data-go="drive/${encodeURIComponent(d.alias)}/moment/pack">Pack voltage ${tag("telemetry", "gate")} ${volts.filter((v) => v.accepted === false).length ? tag("rejected", volts.filter((v) => !v.accepted).length + " rejected") : ""}</button>`
    : `<button type="button" disabled>No PackVoltage samples in this drive</button>`;
  const losses = d.losses || {};
  const lossBits = ["aero_wh_km", "grade_wh_km", "hvac_wh_km", "rolling_wh_km"].filter((k) => finite(losses[k]) != null);
  const lossHtml = lossBits.length ? `<details class="more"><summary>Energy split</summary><div class="row">${lossBits.map((k) => `<div><i>${esc(k.replace(/_wh_km/, ""))}</i><b>${esc(n(losses[k], 1))}</b></div>`).join("")}</div><p class="note">These splits come from the drive record. Open why for the model.</p><div class="links"><button type="button" data-go="why/pitot-aero-heater-bias">Why this split?</button></div></details>` : "";
  return `<p class="kicker">${esc(whenOf(d.started_ts, d.started_at))} ${d.synthetic ? tag("", "synthetic") : ""}</p>` +
    `<h1>${esc(fmt.dist(d.distance_km))}</h1>` +
    `<p class="lede">${esc(d.summary || "")}</p>` +
    `<div class="row"><div><i>Energy ${d.energy_source ? tag("", d.energy_source) : tag("", "source not in record")}</i><b>${esc(n(d.energy_used_kwh, 2))} kWh</b></div><div><i>Use</i><b>${esc(fmt.wh(d.wh_per_km))}</b></div><div><i>Speed</i><b>${esc(fmt.spd(d.avg_speed_kmh))}</b></div><div><i>Duration</i><b>${esc(n(d.duration_min, 0))} min</b></div></div>` +
    (d.baseline && d.baseline.note ? `<p class="note">${esc(d.baseline.note)}</p>` : "") +
    `<p class="kicker" style="margin-top:16px">Speed ${speedTag} · power ${powerTag}</p>` +
    `<canvas class="spark" id="spark"></canvas>` +
    `<p class="note">Drag the trace. Path is relative metres${doc.ends_stripped ? ", ends stripped" : ""}${doc.thinned ? ", thinned" : ""}${inf.has("heading_rad") ? ". Heading on the marker is inferred" : ""}.</p>` +
    `<p class="kicker" style="margin-top:16px">Moments</p>` + eventHtml +
    `<div class="links" style="margin-top:10px">${voltBtn}${sigHtml}<a class="btn primary" href="/replay?trip=${encodeURIComponent(d.alias)}">Open Ride Replay</a><button type="button" data-go="why/cold-regen-thermal">Why braking?</button></div>` +
    lossHtml + footer();
}

function momentHtml(route, doc) {
  const d = doc.drive || {};
  let title = "Signal";
  let lede = "";
  if (route.kind === "brake") {
    const ev = ((d.events) || [])[Number(route.id)];
    title = "Hard brake";
    lede = ev ? `${n(ev.decel_mps2, 2)} m/s² from ${fmt.spd(ev.speed_kmh)} at ${clock(ev.t_s)}.` : "That brake is not in this drive.";
  } else if (route.kind === "pack") {
    const volts = voltageFor(d);
    title = "Pack voltage";
    lede = volts.length
      ? `${volts.length} PackVoltage gate sample${volts.length === 1 ? "" : "s"} inside this drive. Rejected samples stay on the graph.`
      : "No PackVoltage sample falls inside this drive.";
  } else {
    const sig = signalById(doc, route.id);
    title = route.id;
    lede = sig ? `${sig.kind}${sig.unit ? " · " + sig.unit : ""}${sig.source ? " · " + sig.source : ""}${sig.held ? " · held" : ""}` : "This signal is not on the drive.";
  }
  const why = route.kind === "pack" ? "why/hv-contactor-precharge" : route.kind === "brake" ? "why/cold-regen-thermal" : "why/quantization-noise-folding";
  return `<p class="kicker">Moment</p><h1>${esc(title)}</h1><p class="lede">${esc(lede)}</p>` +
    `<p class="note" id="momentRead"></p>` +
    `<canvas class="spark" id="spark"></canvas>` +
    `<div class="links"><button type="button" data-go="${esc(why)}">Why?</button><a class="btn" href="/replay?trip=${encodeURIComponent(d.alias || route.alias)}">Ride Replay</a></div>` +
    footer();
}

function chargesHtml() {
  const list = chargeRows();
  if (!list.length) return `<p class="note">No charges in this record.</p>`;
  return list.map((c) => `<button class="card charge" type="button" data-go="charge/${encodeURIComponent(c.alias)}"><span class="kicker">${esc(c.charger_kind || "Charge")} ${tag("", c.energy_source || "source not in record")}</span><strong>${esc(n(c.energy_added_kwh, 1))} kWh</strong><p>${esc(whenOf(c.started_ts, c.started_at))} · ${esc(n(c.start_soc, 0))}→${esc(n(c.end_soc, 0))}%</p></button>`).join("") + footer();
}

function chargeHtml(c) {
  const left = finite(c.start_soc) || 0;
  const width = Math.max(0, (finite(c.end_soc) || 0) - left);
  return `<p class="kicker">${esc(c.charger_kind || "Charge")} ${c.fast_charger_type ? esc(c.fast_charger_type) : ""}</p>` +
    `<h1>${esc(n(c.energy_added_kwh, 1))}<small style="font-size:22px;color:var(--mut)"> kWh</small></h1>` +
    `<p class="lede">${esc(whenOf(c.started_ts, c.started_at))}${c.ended_ts ? " → " + esc(whenOf(c.ended_ts, c.ended_at || c.started_at)) : ""}</p>` +
    `<p class="note">Added ${tag("", c.energy_source || "source not in record")} · duration ${tag(c.duration_source || "derived", c.duration_source || "derived")} ${esc(n(c.duration_min, 0))} min</p>` +
    `<div class="meter" aria-hidden="true"><span style="left:${left}%;width:${width}%"></span></div>` +
    `<p class="note">${esc(n(c.start_soc, 0))}% → ${esc(n(c.end_soc, 0))}%</p>` +
    `<canvas class="curve" id="curve"></canvas>` +
    `<div class="row"><div><i>Peak</i><b>${esc(n(c.peak_kw, 1))} kW</b></div><div><i>Average</i><b>${esc(n(c.avg_kw_clean != null ? c.avg_kw_clean : c.avg_kw_raw, 1))} kW</b></div><div><i>Pack start</i><b>${esc(fmt.temp(c.pack_temp_start_c))}</b></div><div><i>Outside</i><b>${esc(fmt.temp(c.outside_temp_c))}</b></div></div>` +
    `<div class="links"><button type="button" data-go="why/cold-regen-thermal">Why the pack was heating</button></div>` +
    footer();
}

function packHtml() {
  const lfp = (state.snapshot && state.snapshot.lfp_health) || {};
  const base = lfp.baseline;
  const bands = lfp.pack_resistance || [];
  return `<p class="kicker">Pack</p><h1>Brick spread</h1>` +
    `<p class="lede">${base ? `Baseline ${esc(n(base.spread_mv, 2))} mV · source ${esc(base.source)} · ${esc(base.date_label || "")}` : "No baseline in this record."}</p>` +
    `<canvas class="spark" id="spread"></canvas>` +
    `<p class="note">Each point is a brick-spread sample from the snapshot. The line is the series, not a forecast.</p>` +
    (finite(lfp.nominal_full_pack_kwh) != null ? `<p class="note">Nominal pack ${esc(n(lfp.nominal_full_pack_kwh, 1))} kWh. This is the nominal figure, not a measured capacity.</p>` : "") +
    `<div class="row">${bands.map((b) => `<div><i>${esc(b.band)} · n ${esc(b.n)}</i><b>${finite(b.mohm) == null ? "no sample" : esc(n(b.mohm, 1)) + " mΩ"}</b></div>`).join("")}</div>` +
    `<div class="links"><button type="button" data-go="why/lfp-top-balance">Why a flat curve hides health</button></div>` +
    footer();
}

function whyIndexHtml() {
  if (!state.wiki.length) return `<p class="note">Explainers are still loading.</p>`;
  return state.wiki.map((a) => `<button class="card" type="button" data-go="why/${encodeURIComponent(a.slug)}"><span class="kicker">${esc(a.category || "Explainer")}</span><strong>${esc(a.title)}</strong><p>${esc(a.subtitle || "")}</p></button>`).join("");
}

function whyHtml(article) {
  if (!article) return `<p class="note">That explainer is not in the wiki.</p>`;
  return `<article class="art"><p class="kicker">${esc(article.category || "")}${article.minutes ? " · " + esc(article.minutes) + " min" : ""}</p><h2>${esc(article.title)}</h2><p class="lede">${esc(article.subtitle || "")}</p><div class="prose">${esc(article.tldr || "")}</div><div class="links"><a class="btn" href="/wiki#${encodeURIComponent(article.slug)}">Open in explainers</a></div></article>`;
}

function dashcamHtml() {
  return `<p class="kicker">Dashcam</p><h1>Clip</h1><p class="lede">Reads the SEI telemetry in a Tesla MP4 on this machine. Nothing is uploaded.</p>` +
    `<div class="drop" id="drop"><div>Drop an MP4 here</div><input id="file" type="file" accept="video/mp4,.mp4"></div><div id="camOut"></div>` +
    `<div class="links"><a class="btn" href="/dashcam">Open the dashcam page</a></div>`;
}

function bindGo(root) {
  root.querySelectorAll("[data-go]").forEach((node) => {
    node.addEventListener("click", () => go(node.getAttribute("data-go")));
  });
}

function paintSpark(doc, t) {
  const canvas = $("spark");
  if (!canvas || !doc) return;
  const samples = doc.samples || [];
  const t1 = samples.length ? samples[samples.length - 1].t_s : 1;
  paintGraph(canvas, {
    t0: samples.length ? samples[0].t_s : 0,
    t1,
    cursor: t,
    series: [
      { axis: "l", color: "#f4f7fb", pts: speedPts(samples), width: 1.6 },
      { axis: "r", color: "#5ff0d8", pts: powerPts(samples), width: 1.6 },
    ],
    marks: ((doc.drive || {}).events || []).filter((e) => e.published !== false).map((e) => ({ t: e.t_s, color: "#ff8b6a" })),
  });
  if (!canvas._bound) {
    canvas._bound = true;
    const move = (clientX) => {
      state.playing = false;
      state.stage.setPlaying(false);
      const next = timeAt(canvas, clientX);
      if (next == null) return;
      state.cursor = next;
      state.stage.seek(next);
      const pp = $("pp");
      if (pp) pp.textContent = "Play";
      paintSpark(doc, next);
      const route = parseRoute();
      if (route.name === "moment") paintOverlay(route, doc, next);
      const scrub = $("scrub");
      if (scrub) scrub.value = String(next);
      const clockEl = $("clock");
      if (clockEl) clockEl.textContent = clock(next);
    };
    canvas.addEventListener("pointerdown", (e) => { canvas.setPointerCapture(e.pointerId); move(e.clientX); });
    canvas.addEventListener("pointermove", (e) => { if (e.buttons) move(e.clientX); });
  }
}

function paintOverlay(route, doc, t) {
  const box = $("overlay");
  const d = doc.drive || {};
  const samples = doc.samples || [];
  const t0 = samples.length ? samples[0].t_s : 0;
  const t1 = samples.length ? samples[samples.length - 1].t_s : 1;
  let title = "Signal";
  let extra = "";
  const series = [
    { axis: "l", color: "rgba(244,247,251,.85)", pts: speedPts(samples), width: 1.5 },
  ];
  const read = [];
  const spd = valueNear(speedPts(samples), t);
  const pwr = valueNear(powerPts(samples), t);
  read.push(`<span>t <b>${esc(clock(t))}</b></span>`);
  read.push(`<span>speed ${tag("calculated", "calculated")} <b>${esc(spd == null ? "—" : n(spd, 0) + (state.imperial ? " mph" : " km/h"))}</b></span>`);
  read.push(`<span>power ${tag("calculated", "calculated")} <b>${esc(pwr == null ? "—" : n(pwr, 1) + " kW")}</b></span>`);
  if (route.kind === "pack") {
    title = "Pack voltage";
    const volts = voltageFor(d);
    series.push({
      axis: "r",
      color: "#ffc15a",
      width: 2,
      dots: true,
      pts: volts.map((v) => [v.t, v.v, v.accepted !== false]),
    });
    const hit = nearest(volts.map((v) => [v.t, v.v, v]), t);
    extra = tag("telemetry", "telemetry") + " " + tag("", "gate sample");
    if (hit) {
      const sample = volts.reduce((best, v) => (Math.abs(v.t - t) < Math.abs(best.t - t) ? v : best));
      read.push(`<span>PackVoltage <b>${esc(n(sample.v, 1))} V</b> ${sample.accepted === false ? tag("rejected", sample.reason || "rejected") : tag("telemetry", "accepted")}</span>`);
    }
  } else if (route.kind === "signal") {
    const sig = signalById(doc, route.id);
    title = route.id;
    extra = sig ? tag(sig.kind, sig.kind) : "";
    if (sig) {
      const pts = (sig.samples || []).map((s) => [s.t_s, s.v]);
      series.push({ axis: "r", color: "#ffc15a", pts, width: 2 });
      const v = valueNear(pts, t);
      read.push(`<span>${esc(sig.id)} <b>${esc(v == null ? "—" : n(v, 2))}${sig.unit ? " " + esc(sig.unit) : ""}</b></span>`);
    }
  } else {
    title = "Hard brake";
    extra = tag("calculated", "calculated");
    const ev = (d.events || [])[Number(route.id)];
    if (ev) read.push(`<span>decel <b>${esc(n(ev.decel_mps2, 2))} m/s²</b></span>`);
  }
  box.hidden = false;
  box.innerHTML = `<div class="ov-h"><b>${esc(title)}</b>${extra}<button type="button" id="ovX">Close</button></div><canvas id="ovC"></canvas><div class="ov-read">${read.join("")}</div>`;
  const canvas = $("ovC");
  paintGraph(canvas, {
    t0, t1, cursor: t, series,
    marks: (d.events || []).filter((e) => e.published !== false).map((e) => ({ t: e.t_s, color: "#ff8b6a" })),
  });
  const move = (clientX) => {
    const next = timeAt(canvas, clientX);
    if (next == null) return;
    state.playing = false;
    state.stage.setPlaying(false);
    state.cursor = next;
    state.stage.seek(next);
    paintOverlay(route, doc, next);
    paintSpark(doc, next);
    const scrub = $("scrub");
    if (scrub) scrub.value = String(next);
    const clockEl = $("clock");
    if (clockEl) clockEl.textContent = clock(next);
    const pp = $("pp");
    if (pp) pp.textContent = "Play";
  };
  canvas.addEventListener("pointerdown", (e) => { canvas.setPointerCapture(e.pointerId); move(e.clientX); });
  canvas.addEventListener("pointermove", (e) => { if (e.buttons) move(e.clientX); });
  $("ovX").addEventListener("click", () => back());
  const momentRead = $("momentRead");
  if (momentRead) momentRead.innerHTML = read.join(" · ");
}

function paintChargeCurve(c) {
  const canvas = $("curve");
  if (!canvas) return;
  const samples = c.samples || [];
  const pts = samples.filter((s) => finite(s.t_min) != null && finite(s.power_kw) != null).map((s) => [s.t_min, s.power_kw]);
  const t1 = pts.length ? pts[pts.length - 1][0] : 1;
    paintGraph(canvas, {
    t0: 0,
    t1,
    unit: "min",
    cursor: t1 * 0.45,
    series: [{ axis: "l", color: "#ffc15a", pts, width: 2 }],
  });
  canvas.addEventListener("pointerdown", (e) => {
    canvas.setPointerCapture(e.pointerId);
    const t = timeAt(canvas, e.clientX);
    paintGraph(canvas, { t0: 0, t1, unit: "min", cursor: t, series: [{ axis: "l", color: "#ffc15a", pts, width: 2 }] });
  });
  canvas.addEventListener("pointermove", (e) => {
    if (!e.buttons) return;
    const t = timeAt(canvas, e.clientX);
    paintGraph(canvas, { t0: 0, t1, unit: "min", cursor: t, series: [{ axis: "l", color: "#ffc15a", pts, width: 2 }] });
  });
}

function paintSpread() {
  const canvas = $("spread");
  if (!canvas) return;
  const rows = (((state.snapshot || {}).lfp_health || {}).brick_spread) || [];
  if (rows.length < 2) return;
  const t0 = rows[0].ts;
  const pts = rows.map((r) => [r.ts - t0, r.spread_mv]);
  paintGraph(canvas, {
    t0: 0,
    t1: rows[rows.length - 1].ts - t0,
    cursor: pts[pts.length - 1][0],
    series: [{ axis: "l", color: "#5ff0d8", pts, width: 2, dots: rows.length < 24 }],
  });
}

async function bindDashcam() {
  const drop = $("drop");
  const file = $("file");
  const out = $("camOut");
  if (!drop || !file) return;
  let api = null;
  async function ready() {
    if (api) return api;
    const mod = await import("/dashcam/contactor_dashcam.js");
    await mod.default();
    api = mod;
    return mod;
  }
  async function take(f) {
    out.innerHTML = `<p class="note">Reading ${esc(f.name)}…</p>`;
    try {
      const mod = await ready();
      const buf = new Uint8Array(await f.arrayBuffer());
      const doc = mod.parse_mp4(buf);
      paintClip(out, f.name, doc);
    } catch (e) {
      out.innerHTML = `<p class="err">${esc(e && e.message ? e.message : "Could not read that clip.")}</p>`;
    }
  }
  file.addEventListener("change", () => { if (file.files && file.files[0]) take(file.files[0]); });
  drop.addEventListener("dragover", (e) => { e.preventDefault(); drop.classList.add("over"); });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (e) => {
    e.preventDefault();
    drop.classList.remove("over");
    const f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
    if (f) take(f);
  });
}

function paintClip(out, name, doc) {
  if (!doc || doc.result === "error") {
    out.innerHTML = `<p class="err">${esc((doc && (doc.message || doc.error)) || "parse error")}</p>`;
    return;
  }
  const frames = doc.frames || [];
  const video = doc.video || {};
  const cols = ["t_s", "speed_mps", "pack_voltage_v", "pack_current_a", "soc_pct"];
  const head = cols.filter((c) => frames.some((f) => f[c] != null));
  const shown = (head.length ? head : Object.keys(frames[0] || {})).filter((c) => !/lat|lon|vin|gps|latitude|longitude/i.test(c)).slice(0, 5);
  const rows = frames.slice(0, 8).map((f) => `<tr>${shown.map((c) => `<td>${esc(f[c] == null ? "" : f[c])}</td>`).join("")}</tr>`).join("");
  out.innerHTML = `<section class="card"><span class="kicker">${esc(name)}</span><p class="note">${esc([doc.result, frames.length + " frames", video.width && video.height ? video.width + "×" + video.height : ""].filter(Boolean).join(" · "))}</p>` +
    (rows ? `<table><thead><tr>${shown.map((c) => `<th>${esc(c)}</th>`).join("")}</tr></thead><tbody>${rows}</tbody></table>` : `<p class="note">No frame rows in the preview.</p>`) +
    `<p class="note">First rows only. The full page is the same parser.</p></section>`;
}

async function markReady(gen, pred) {
  for (let i = 0; i < 50; i += 1) {
    if (gen !== state.gen) return;
    if (pred()) break;
    await new Promise((r) => setTimeout(r, 60));
  }
  if (gen !== state.gen) return;
  window.__shellReady = true;
  window.__shellView = parseRoute().name;
}

async function render() {
  const gen = ++state.gen;
  window.__shellReady = false;
  const route = parseRoute();
  paintRail(route);
  paintHud();
  $("units").textContent = state.imperial ? "mi" : "km";
  if (state.sheet) state.sheet.setFraction(phoneFraction(route));
  const body = $("body");
  try {
    if (route.name === "overview") {
      crumb("Now", false);
      body.innerHTML = overviewHtml();
      $("overlay").hidden = true;
      await syncStage(route, null);
    } else if (route.name === "drives") {
      crumb("Drives", true);
      body.innerHTML = drivesHtml();
      await syncStage(route, null);
    } else if (route.name === "drive" || route.name === "moment") {
      const doc = await docFor(route.alias);
      if (gen !== state.gen) return;
      crumb(route.name === "moment" ? "Moment" : "Drive", true);
      body.innerHTML = route.name === "moment" ? momentHtml(route, doc) : driveHtml(doc);
      await syncStage(route, doc);
      if (gen !== state.gen) return;
      const t = route.name === "moment" ? momentTime(route, doc) : (state.cursor || state.stage.duration() * 0.52);
      state.cursor = t;
      paintSpark(doc, t);
      if (route.name === "moment") paintOverlay(route, doc, t);
      else $("overlay").hidden = true;
    } else if (route.name === "charges") {
      crumb("Charges", true);
      body.innerHTML = chargesHtml();
      $("overlay").hidden = true;
      await syncStage(route, null);
    } else if (route.name === "charge") {
      const session = sessionByAlias(route.alias);
      crumb("Charge", true);
      body.innerHTML = session ? chargeHtml(session) : `<p class="note">That charge is not in this record.</p>`;
      $("overlay").hidden = true;
      await syncStage(route, null);
      if (session) paintChargeCurve(session);
    } else if (route.name === "pack") {
      crumb("Pack", true);
      body.innerHTML = packHtml();
      $("overlay").hidden = true;
      await syncStage(route, null);
      paintSpread();
    } else if (route.name === "dashcam") {
      crumb("Dashcam", true);
      body.innerHTML = dashcamHtml();
      $("overlay").hidden = true;
      await syncStage(route, null);
      await bindDashcam();
    } else if (route.name === "why") {
      if (!state.wiki.length) {
        try { state.wiki = await loadWiki(); } catch (e) { state.wiki = []; }
      }
      if (gen !== state.gen) return;
      const article = route.slug ? state.wiki.find((a) => a.slug === route.slug) : null;
      crumb(article ? "Why" : "Why", true);
      body.innerHTML = route.slug ? whyHtml(article) : whyIndexHtml();
      $("overlay").hidden = true;
      await syncStage(route, null);
    }
    if (gen !== state.gen) return;
    bindGo(body);
    const text = body.innerText || "";
    await markReady(gen, () => {
      if (route.name === "drive" || route.name === "moment") return state.stage.frames() > 2 && text.length > 40;
      if (route.name === "overview") return text.length > 40 && state.stage.mode() === "studio";
      return text.length > 8;
    });
  } catch (e) {
    if (gen !== state.gen) return;
    body.innerHTML = `<p class="err">${esc(e && e.message ? e.message : "The record did not load.")}</p>`;
    window.__shellReady = true;
    window.__shellView = "error";
  }
}

function tick() {
  requestAnimationFrame(tick);
  if (!state.stage || state.stage.mode() !== "drive" || !state.playing) return;
  const t = state.stage.time();
  if (!Number.isFinite(t)) return;
  const scrub = $("scrub");
  if (scrub && document.activeElement !== scrub) scrub.value = String(t);
  const clockEl = $("clock");
  if (clockEl) clockEl.textContent = clock(t);
}

function attachStream() {
  try {
    const es = new EventSource("/api/stream?interval=5");
    es.addEventListener("hello", () => { state.stream = "linked"; paintHud(); });
    es.addEventListener("live", (ev) => {
      try {
        const data = JSON.parse(ev.data);
        state.clock = data.live || null;
        paintHud();
      } catch (e) { return; }
    });
    es.onerror = () => { state.stream = "quiet"; };
  } catch (e) { state.stream = "quiet"; }
}

function pickAlias() {
  const list = drives();
  const withVolts = list.find((d) => voltageFor(d).length >= 2);
  return (withVolts || list[0] || {}).alias || "";
}

async function boot() {
  window.__shellReady = false;
  state.sheet = mountSheet($("sheet"));
  state.stage = createStage($("studio"), $("drive"));
  $("back").addEventListener("click", () => back());
  $("units").addEventListener("click", () => {
    state.imperial = !state.imperial;
    localStorage.setItem("contactor.shell.units", state.imperial ? "mi" : "km");
    render();
  });
  window.addEventListener("popstate", () => { navDepth = Math.max(0, navDepth - 1); render(); });
  window.addEventListener("keydown", (e) => { if (e.key === "Escape") back(); });
  window.addEventListener("resize", () => { if (state.stage) state.stage.resize(); if (state.map) state.map.resize(); });
  const loaded = await loadShell();
  state.snapshot = loaded.snapshot;
  state.car = loaded.car;
  state.sessions = (loaded.charges && loaded.charges.sessions) || [];
  state.rows = (loaded.drives && loaded.drives.drives) || [];
  state.tiles = (loaded.tiles && loaded.tiles.files) || [];
  const tile = state.tiles[0] || "";
  state.map = await mountMap($("inset"), { flavor: "dark", tiles: tile, small: true });
  const shot = new URLSearchParams(location.search).get("shot");
  let url = location.pathname + location.hash;
  if (shot) {
    const alias = pickAlias();
    const chargeAlias = (chargeRows()[0] || {}).alias || "";
    const path = shot === "charges" ? (chargeAlias ? "charge/" + encodeURIComponent(chargeAlias) : "charges") : shot === "drive" ? "drive/" + encodeURIComponent(alias) : shot === "moment" ? "drive/" + encodeURIComponent(alias) + "/moment/pack" : "";
    url = path ? "/shell#/" + path : "/shell#/";
  } else if (!location.hash) url = "/shell#/";
  history.replaceState({ shell: 1 }, "", url);
  attachStream();
  tick();
  await render();
}

boot().catch((e) => {
  $("body").innerHTML = `<p class="err">${esc(e && e.message ? e.message : "The shell did not start.")}</p>`;
  window.__shellReady = true;
});
