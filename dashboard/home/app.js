import { startStage } from "./scene.js";
import { mountMap } from "./map.js";

const $ = (s) => document.querySelector(s);
const state = {
  car: null, charges: [], timeline: [], drives: [], tiles: [],
  imperial: localStorage.getItem("contactor.lab.units") === "mi",
  light: localStorage.getItem("contactor.lab.theme") === "light",
  driving: new URLSearchParams(location.search).get("state") === "driving",
  filter: "all",
  mini: null, full: null, track: null, anim: 0,
};
const MI = 0.621371;

function offOf(iso) {
  const m = /([+-])(\d{2}):(\d{2})$/.exec(iso || "");
  if (!m) return 0;
  return (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 3600 + Number(m[3]) * 60);
}
function shifted(ts, off) { return new Date((ts + off) * 1000); }
function hhmm(ts, off) {
  const d = shifted(ts, off);
  const h = d.getUTCHours();
  const h12 = h % 12 === 0 ? 12 : h % 12;
  return `${h12}:${String(d.getUTCMinutes()).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
}
function dayLabel(ts, off) {
  const d = shifted(ts, off);
  const days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  const mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${days[d.getUTCDay()]} ${mon[d.getUTCMonth()]} ${d.getUTCDate()}`;
}
function dayPart(ts, off) {
  const h = shifted(ts, off).getUTCHours();
  return h < 5 ? "Night" : h < 12 ? "Morning" : h < 17 ? "Afternoon" : h < 21 ? "Evening" : "Night";
}
function durText(sec) {
  const m = Math.max(0, Math.round(sec / 60));
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min`;
}
const fmt = {
  dist: (km, d = 1) => state.imperial ? `${(km * MI).toFixed(d)} mi` : `${Number(km).toFixed(d)} km`,
  spd: (kmh) => String(Math.round(state.imperial ? kmh * MI : kmh)),
  spdU: () => state.imperial ? "mph" : "km/h",
  temp: (c) => c == null ? "—" : state.imperial ? `${(c * 9 / 5 + 32).toFixed(0)}°F` : `${Number(c).toFixed(1)}°C`,
  wh: (v) => v == null ? "—" : state.imperial ? `${Math.round(v * 1.60934)} Wh/mi` : `${Math.round(v)} Wh/km`,
};

function applyTheme() {
  document.documentElement.classList.toggle("light", state.light);
  $("#themeBtn").textContent = state.light ? "Dark" : "Light";
  $("#unitsBtn").textContent = state.imperial ? "mi · mph" : "km · km/h";
}

async function load() {
  const [car, charges, timeline, drives, tiles] = await Promise.all([
    fetch("/api/car").then((r) => r.json()),
    fetch("/api/charges").then((r) => r.json()),
    fetch("/api/timeline?days=30").then((r) => r.json()),
    fetch("/api/drives").then((r) => r.json()),
    fetch("/api/tiles").then((r) => r.json()).catch(() => ({ files: [] })),
  ]);
  state.car = car;
  state.charges = charges.sessions || [];
  state.timeline = timeline.episodes || [];
  state.drives = (drives.drives || []).filter((d) => d.kind === "drive");
  state.tiles = tiles.files || [];
  if (car.synthetic && state.driving) state.driving = true;
  else if (!car.synthetic) state.driving = false;
}

function ring(pct) {
  const p = Math.max(0, Math.min(100, Number(pct) || 0));
  const c = 2 * Math.PI * 15;
  const dash = (p / 100) * c;
  return `<svg class="ring" viewBox="0 0 36 36" aria-hidden="true"><circle cx="18" cy="18" r="15"></circle><circle class="val" cx="18" cy="18" r="15" stroke-dasharray="${dash.toFixed(2)} ${(c - dash).toFixed(2)}"></circle></svg>`;
}

function renderHero() {
  const car = state.car;
  const off = offOf(car.as_of);
  const hero = $("#hero");
  hero.classList.toggle("driving", state.driving);
  const latest = state.drives[0];
  if (state.driving && latest) {
    $("#kicker").textContent = "Demo · on a drive";
    $("#title").textContent = "Driving";
    $("#sub").textContent = `${dayPart(latest.started_ts, offOf(latest.started_at))} drive · synthetic`;
  } else {
    const where = car.location && car.location.label ? car.location.label : (car.coordinates === "omitted" ? "location hidden" : "unplaced");
    $("#kicker").textContent = car.synthetic ? `Demo · ${where}` : where;
    $("#title").textContent = car.headline || "Parked";
    const when = latest ? `Last drive ${dayLabel(latest.started_ts, offOf(latest.started_at))}` : "No drives yet";
    $("#sub").textContent = car.synthetic ? `${where} · ${when} · synthetic` : `${car.state_label || ""} · ${when}`;
  }
  const soc = car.soc_pct == null ? "—" : Number(car.soc_pct).toFixed(0);
  $("#stats").innerHTML = ring(car.soc_pct) +
    `<div><i>Battery</i><b>${soc}<small>%</small></b></div>` +
    `<div><i>Range</i><b>${car.range_km == null ? "—" : fmt.dist(car.range_km, 0)}</b></div>` +
    `<div><i>Outside</i><b>${fmt.temp(car.outside_temp_c)}</b></div>`;
  if (latest) $("#play").href = `/replay?trip=${encodeURIComponent(latest.alias || "")}`;
  const demo = $("#stateBtn");
  demo.hidden = !car.synthetic;
  demo.classList.toggle("driving", state.driving);
  $("#stateTxt").textContent = state.driving ? "Driving" : (car.headline || "Parked");
  $("#chapCount").textContent = `${state.drives.length} drives · ${state.charges.length} charges`;
}

function chapters() {
  return state.timeline.filter((e) => e.kind === "drive" || e.kind === "charge");
}

function renderRail() {
  const items = chapters();
  $("#rail").innerHTML = items.slice(0, 12).map((it) => {
    const off = offOf(it.started_at);
    if (it.kind === "drive") {
      return `<button class="chap" type="button" data-kind="drive" data-alias="${it.alias}"><div class="no"><span>Drive</span><b>${dayPart(it.started_ts, off)}</b></div><h3>${dayPart(it.started_ts, off)} drive</h3><div class="when">${dayLabel(it.started_ts, off)} · ${hhmm(it.started_ts, off)}</div><div class="row"><div><i>Distance</i><b>${it.distance_km == null ? "—" : fmt.dist(it.distance_km)}</b></div><div><i>Duration</i><b>${it.duration_min == null ? "—" : Math.round(it.duration_min) + " min"}</b></div><div><i>Energy</i><b>${fmt.wh(it.wh_per_km)}</b></div></div><div class="go">Watch replay</div></button>`;
    }
    const place = it.place_label || "charge";
    return `<button class="chap charge" type="button" data-kind="charge" data-alias="${it.alias}"><div class="no"><span>Charge</span><b>${it.charger_kind || ""}</b></div><h3>Charged</h3><div class="when">${dayLabel(it.started_ts, off)} · ${place}</div><div class="row"><div><i>Added</i><b>${it.energy_added_kwh == null ? "—" : Number(it.energy_added_kwh).toFixed(1) + " kWh"}</b></div><div><i>SoC</i><b>${it.start_soc == null ? "—" : Math.round(it.start_soc) + "→" + Math.round(it.end_soc || 0)}</b></div><div><i>Peak</i><b>${it.peak_kw == null ? "—" : Number(it.peak_kw).toFixed(1) + " kW"}</b></div></div><div class="go">Charge details</div></button>`;
  }).join("");
  $("#rail").querySelectorAll(".chap").forEach((el) => {
    el.addEventListener("click", () => {
      if (el.dataset.kind === "drive") location.href = `/replay?trip=${encodeURIComponent(el.dataset.alias)}`;
      else openCharge(el.dataset.alias);
    });
  });
}

function sourceTag(src) {
  if (src === "reported") return "reported";
  if (src === "calculated") return "derived";
  return "derived";
}

function openCharge(alias) {
  const c = state.charges.find((x) => x.alias === alias) || state.charges[0];
  if (!c) return;
  const off = offOf(c.started_at);
  const dur = (c.ended_ts || c.started_ts) - c.started_ts;
  const where = c.location && c.location.label ? c.location.label : (c.location ? "Recorded place" : "Location hidden");
  $("#sheetBody").innerHTML =
    `<div class="tag">Charge · ${c.charger_kind || ""}</div><h2>${where}</h2>` +
    `<div class="when">${dayLabel(c.started_ts, off)} · ${hhmm(c.started_ts, off)} → ${c.ended_ts ? hhmm(c.ended_ts, off) : "open"}</div>` +
    `<div class="row"><div><i>Added <span class="tag">${sourceTag(c.energy_source)}</span></i><b>${c.energy_added_kwh == null ? "—" : "+" + Number(c.energy_added_kwh).toFixed(2) + " kWh"}</b></div></div>` +
    `<div class="socbar"><span style="left:${c.start_soc || 0}%;width:${Math.max(0, (c.end_soc || 0) - (c.start_soc || 0))}%"></span></div>` +
    `<div class="when">Battery ${c.start_soc == null ? "—" : c.start_soc + "%"} → ${c.end_soc == null ? "—" : c.end_soc + "%"}</div>` +
    `<canvas id="chgCurve"></canvas><div class="when">Charging power over the session${c.preconditioned ? " · shaded while the pack was heating" : ""}</div>` +
    `<div class="grid2"><div><i>Peak</i><b>${c.peak_kw == null ? "—" : c.peak_kw + " kW"}</b></div><div><i>Average</i><b>${c.avg_kw_clean == null ? (c.avg_kw_raw == null ? "—" : c.avg_kw_raw + " kW") : c.avg_kw_clean + " kW"}</b></div><div><i>Duration <span class="tag">derived</span></i><b>${durText(dur)}</b></div><div><i>Preheat</i><b>${c.preconditioned ? Math.round(c.preheat_minutes || 0) + " min" : "none"}</b></div></div>`;
  $("#sheet").classList.add("open");
  requestAnimationFrame(() => drawCharge(c));
}

function drawCharge(c) {
  const cv = $("#chgCurve");
  if (!cv) return;
  const samples = c.samples || [];
  const dpr = Math.min(devicePixelRatio || 1, 2);
  const w = cv.clientWidth || 360;
  const h = 120;
  cv.width = w * dpr;
  cv.height = h * dpr;
  const g = cv.getContext("2d");
  g.scale(dpr, dpr);
  if (samples.length < 2) return;
  const tmax = samples[samples.length - 1].t_min || 1;
  const pmax = Math.max(...samples.map((p) => p.power_kw || 0), 1) * 1.15;
  const X = (t) => 4 + (t / tmax) * (w - 8);
  const Y = (p) => h - 8 - (p / pmax) * (h - 16);
  const pre = samples.filter((p) => p.preheat);
  if (pre.length) {
    g.fillStyle = "rgba(255,193,90,.15)";
    g.fillRect(X(0), 0, X(pre[pre.length - 1].t_min) - X(0), h);
  }
  g.beginPath();
  samples.forEach((p, i) => (i ? g.lineTo(X(p.t_min), Y(p.power_kw)) : g.moveTo(X(p.t_min), Y(p.power_kw))));
  g.strokeStyle = "#ffc15a";
  g.lineWidth = 2;
  g.stroke();
}

function renderFeed() {
  const list = state.timeline.filter((e) => state.filter === "all" || e.kind === state.filter);
  let day = "";
  $("#feedList").innerHTML = list.map((e) => {
    const off = offOf(e.started_at);
    const key = dayLabel(e.started_ts, off);
    const head = key !== day ? `<div class="day">${(day = key)}</div>` : "";
    const title = e.kind === "drive" ? `${dayPart(e.started_ts, off)} drive` : e.kind === "charge" ? "Charge" : "Parked";
    const bits = e.kind === "drive"
      ? `${e.distance_km == null ? "" : fmt.dist(e.distance_km)} · ${fmt.wh(e.wh_per_km)}`
      : e.kind === "charge"
        ? `${e.energy_added_kwh == null ? "" : Number(e.energy_added_kwh).toFixed(1) + " kWh"} · ${e.peak_kw == null ? "" : e.peak_kw + " kW"}`
        : `${e.duration_min == null ? "" : Math.round(e.duration_min) + " min"}`;
    return head + `<button class="item" type="button" data-kind="${e.kind}" data-alias="${e.alias}"><b>${title}</b><div class="when">${hhmm(e.started_ts, off)} · ${bits}</div></button>`;
  }).join("") || `<p class="when">Nothing in this filter.</p>`;
  $("#feedList").querySelectorAll(".item").forEach((el) => {
    el.addEventListener("click", () => {
      if (el.dataset.kind === "drive") location.href = `/replay?trip=${encodeURIComponent(el.dataset.alias)}`;
      else if (el.dataset.kind === "charge") openCharge(el.dataset.alias);
    });
  });
}

async function tracks() {
  const out = [];
  for (const d of state.drives.slice(0, 6)) {
    const r = await fetch(`/api/drives/${encodeURIComponent(d.alias || d.id)}/track`);
    if (!r.ok) continue;
    const doc = await r.json();
    out.push({ alias: d.alias, points: doc.points || [], drive: d });
  }
  state.track = out;
  return out;
}

function mapData() {
  const car = state.car;
  const hidden = !car.location;
  const drivingLL = state.driving && state.track && state.track[0] && state.track[0].points.length
    ? state.cursor || state.track[0].points[0]
    : null;
  return {
    hidden,
    driving: state.driving,
    tiles: state.tiles[0] || "",
    car: hidden ? null : (drivingLL ? { lon: drivingLL.lon, lat: drivingLL.lat } : { lon: car.location.lon, lat: car.location.lat }),
    tracks: state.track || [],
    charges: state.charges.filter((c) => c.location),
  };
}

async function initMaps() {
  const tile = state.tiles[0] || "";
  const center = state.car.location ? [state.car.location.lon, state.car.location.lat] : [0, 0];
  state.mini = await mountMap($("#mini"), { small: true, tiles: tile, flavor: state.light ? "light" : "dark", center, zoom: 11 });
  await tracks();
  state.mini.update(mapData());
  window.__labReady = true;
}

async function openMap() {
  $("#mapView").classList.add("open");
  if (!state.full) {
    const center = state.car.location ? [state.car.location.lon, state.car.location.lat] : [0, 0];
    state.full = await mountMap($("#fullMap"), { tiles: state.tiles[0] || "", flavor: state.light ? "light" : "grayscale", center, zoom: 11 });
  }
  state.full.resize();
  state.full.update(mapData());
  renderPanel();
  animate();
  window.__mapReady = true;
}

function renderPanel() {
  const car = state.car;
  const off = offOf(car.as_of);
  const charge = state.charges[0];
  const drives = state.drives.slice(0, 6).map((d) => {
    const o = offOf(d.started_at);
    return `<button class="item" type="button" data-alias="${d.alias}"><b>${dayPart(d.started_ts, o)} drive</b><div class="when">${dayLabel(d.started_ts, o)} · ${fmt.dist(d.distance_km || 0)} · ${Math.round(d.duration_min || 0)} min</div></button>`;
  }).join("");
  const last = charge ? `<button class="item" type="button" id="lastCharge"><b>${charge.location && charge.location.label ? charge.location.label : "Last charge"}</b><div class="when">${charge.energy_added_kwh == null ? "" : Number(charge.energy_added_kwh).toFixed(1) + " kWh"} · ${charge.start_soc == null ? "" : Math.round(charge.start_soc) + "→" + Math.round(charge.end_soc || 0) + "%"} · peak ${charge.peak_kw == null ? "—" : charge.peak_kw + " kW"}</div></button>` : "<p class=\"when\">No charge sessions.</p>";
  $("#panel").innerHTML =
    `<h3>Car now</h3><p class="when">${state.driving ? "Driving · demo" : (car.headline || "")} · battery ${car.soc_pct == null ? "—" : car.soc_pct + "%"} · ${fmt.dist(car.range_km || 0, 0)} · inside ${fmt.temp(car.inside_temp_c)} · outside ${fmt.temp(car.outside_temp_c)}</p>` +
    `<p class="when">${car.location && car.location.label ? car.location.label : (car.coordinates === "omitted" ? "Location hidden" : "No place name")} · as of ${hhmm(car.as_of_ts, off)}</p>` +
    `<h3>Last charge</h3>${last}<h3>Recent drives</h3>${drives}`;
  const lastEl = $("#lastCharge");
  if (lastEl && charge) lastEl.addEventListener("click", () => openCharge(charge.alias));
  $("#panel").querySelectorAll("[data-alias]").forEach((el) => {
    el.addEventListener("click", () => { el.classList.add("on"); location.href = `/replay?trip=${encodeURIComponent(el.dataset.alias)}`; });
  });
}

function animate() {
  cancelAnimationFrame(state.anim);
  if (!state.driving || !state.track || !state.track[0] || state.track[0].points.length < 2) return;
  const pts = state.track[0].points;
  const t0 = performance.now();
  const step = (now) => {
    if (!$("#mapView").classList.contains("open") || !state.driving) return;
    const u = ((now - t0) / 40) % pts.length;
    const i = Math.floor(u);
    const f = u - i;
    const a = pts[i];
    const b = pts[Math.min(pts.length - 1, i + 1)];
    state.cursor = { lon: a.lon + (b.lon - a.lon) * f, lat: a.lat + (b.lat - a.lat) * f };
    if (state.full) state.full.update(mapData());
    state.anim = requestAnimationFrame(step);
  };
  state.anim = requestAnimationFrame(step);
}

function wire() {
  $("#themeBtn").addEventListener("click", () => {
    state.light = !state.light;
    localStorage.setItem("contactor.lab.theme", state.light ? "light" : "dark");
    applyTheme();
  });
  $("#unitsBtn").addEventListener("click", () => {
    state.imperial = !state.imperial;
    localStorage.setItem("contactor.lab.units", state.imperial ? "mi" : "km");
    applyTheme();
    renderHero();
    renderRail();
    if ($("#mapView").classList.contains("open")) renderPanel();
    if ($("#feed").classList.contains("open")) renderFeed();
  });
  $("#stateBtn").addEventListener("click", () => {
    state.driving = !state.driving;
    renderHero();
    if (state.mini) state.mini.update(mapData());
    if ($("#mapView").classList.contains("open")) { state.full.update(mapData()); animate(); renderPanel(); }
  });
  $("#mapBtn").addEventListener("click", openMap);
  $("#mini").addEventListener("click", openMap);
  $("#mapClose").addEventListener("click", () => { $("#mapView").classList.remove("open"); cancelAnimationFrame(state.anim); });
  $("#allBtn").addEventListener("click", () => { $("#feed").classList.add("open"); renderFeed(); });
  $("#feedClose").addEventListener("click", () => $("#feed").classList.remove("open"));
  $("#filters").addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    state.filter = b.dataset.f;
    $("#filters").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    renderFeed();
  });
  $("#sheetX").addEventListener("click", () => $("#sheet").classList.remove("open"));
  $("#sheet").addEventListener("click", (e) => { if (e.target.id === "sheet") $("#sheet").classList.remove("open"); });
}

async function boot() {
  applyTheme();
  wire();
  startStage($("#gl"));
  try {
    await load();
    renderHero();
    renderRail();
    await initMaps();
  } catch (e) {
    $("#title").textContent = "Unavailable";
    $("#sub").textContent = "The dashboard API did not answer.";
  }
}
boot();
