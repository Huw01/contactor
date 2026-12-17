import { Cursor, mountLine, mountRoute, nearest, resetCharts, spark } from "/shell/charts.js";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const TITLES = {
  speed: "Speed",
  power: "Wheel power",
  pack_voltage: "Pack voltage",
  soc_pct: "State of charge",
  pedal_pct: "Pedal",
  pack_min_c: "Pack minimum",
  pack_max_c: "Pack maximum",
  inside_c: "Cabin",
  outside_c: "Outside",
  heading_deg: "Heading",
  headwind_kmh: "Headwind",
};
const WHY = {
  pack_voltage: "hv-contactor-precharge",
  soc_pct: "lfp-top-balance",
  power: "cold-regen-thermal",
  speed: "pitot-aero-heater-bias",
  slowdown: "cold-regen-thermal",
};
const SOURCES = {
  reported: "reported counter",
  calculated: "calculated",
  energy_remaining: "energy remaining",
  pack_integral: "integrated power",
  fixture: "replay record",
};

let stage = null;

export function teardown() {
  resetCharts();
  if (stage) {
    try { stage.stop(); } catch (e) { /* stage already gone */ }
    stage = null;
  }
}

export function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function fmt(v, d) {
  if (v == null || !Number.isFinite(+v)) return "—";
  return (+v).toFixed(d);
}

function parseIso(iso) {
  const m = String(iso || "").match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(Z|[+-]\d{2}:\d{2})?$/);
  if (!m) return null;
  let offMin = 0;
  if (m[7] && m[7] !== "Z") {
    const sign = m[7][0] === "-" ? -1 : 1;
    offMin = sign * (+m[7].slice(1, 3) * 60 + +m[7].slice(4, 6));
  }
  const utc = Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5] - offMin, +m[6]);
  return { utc, offMin };
}

export function clock(iso, plusSec) {
  const p = parseIso(iso);
  if (!p) return { date: "—", time: "—", label: "—" };
  const shifted = new Date(p.utc + (plusSec || 0) * 1000 + p.offMin * 60000);
  const date = `${MONTHS[shifted.getUTCMonth()]} ${shifted.getUTCDate()}`;
  const time = `${String(shifted.getUTCHours()).padStart(2, "0")}:${String(shifted.getUTCMinutes()).padStart(2, "0")}`;
  return { date, time, label: `${date} ${time}` };
}

function clockTs(ts, offMin) {
  if (!Number.isFinite(+ts)) return { date: "—", time: "—", label: "—" };
  const shifted = new Date(+ts * 1000 + offMin * 60000);
  const date = `${MONTHS[shifted.getUTCMonth()]} ${shifted.getUTCDate()}`;
  const time = `${String(shifted.getUTCHours()).padStart(2, "0")}:${String(shifted.getUTCMinutes()).padStart(2, "0")}`;
  return { date, time, label: `${date} ${time}` };
}

function offsetFrom(store) {
  return parseIso(store.snapshot?.generated_at)?.offMin || parseIso(store.car?.as_of)?.offMin || 0;
}

export function feedText(store) {
  const bits = [];
  if (store.snapshot?.source?.synthetic) bits.push("Synthetic replay");
  if (store.car?.demo_label) bits.push(store.car.demo_label);
  if (store.car?.as_of) bits.push(`As of ${clock(store.car.as_of).label}`);
  if (store.streamLabel) bits.push(store.streamLabel);
  return bits.join(" · ");
}

export function railFoot(store) {
  const model = store.snapshot?.source?.vehicle?.model;
  const bits = [];
  if (model) bits.push(model);
  if (store.snapshot?.source?.synthetic) bits.push("Synthetic");
  return bits.join(" · ");
}

function safeText(s) {
  const t = String(s ?? "").trim();
  if (!t || /[$]|USD|\bprice\b|\btariff\b/i.test(t)) return "";
  return t;
}

function chip(text, tone) {
  return `<span class="chip ${esc(tone || "")}">${esc(text)}</span>`;
}

function stat(value, unit, label) {
  return `<div class="stat"><b>${esc(value)}${unit ? `<small>${esc(unit)}</small>` : ""}</b><span>${esc(label)}</span></div>`;
}

function sourceLabel(src) {
  if (!src) return "source unlabeled";
  return SOURCES[src] || String(src);
}

function titleOf(id) {
  return TITLES[id] || String(id || "Signal").replaceAll("_", " ");
}

function kindOf(detail, col) {
  const cols = detail.columns || {};
  if ((cols.inferred || []).includes(col)) return "inferred";
  if ((cols.calculated || []).includes(col)) return "calculated";
  return "telemetry";
}

function drives(store) {
  return (store.drivesDoc?.drives || []).filter((d) => d.kind === "drive").slice().sort((a, b) => (b.started_ts || 0) - (a.started_ts || 0));
}

function sessions(store) {
  return (store.chargesDoc?.sessions || []).slice().sort((a, b) => (b.started_ts || 0) - (a.started_ts || 0));
}

function chargeBrief(store, id) {
  return (store.drivesDoc?.drives || []).find((d) => d.kind === "charge" && (d.id === id || d.alias === id));
}

function sessionById(store, id) {
  return sessions(store).find((s) => s.id === id || s.alias === id);
}

function driveDoc(store, id) {
  const doc = store.detail;
  if (!doc?.drive || (doc.drive.id !== id && doc.drive.alias !== id)) return null;
  return doc;
}

function hrefDrive(id, from) {
  return `#/drives/${encodeURIComponent(id)}?from=${encodeURIComponent(from || "overview")}`;
}

function hrefSignal(id, key, from) {
  return `#/drives/${encodeURIComponent(id)}/signal/${encodeURIComponent(key)}?from=${encodeURIComponent(from || "overview")}`;
}

function hrefMoment(id, key, from) {
  return `#/drives/${encodeURIComponent(id)}/moment/${encodeURIComponent(key)}?from=${encodeURIComponent(from || "overview")}`;
}

function minutes(m) {
  if (m == null || !Number.isFinite(+m)) return "—";
  const t = Math.round(+m);
  if (t < 60) return `${t} min`;
  const h = Math.floor(t / 60);
  const r = t % 60;
  return r ? `${h} h ${r} min` : `${h} h`;
}

function age(sec) {
  if (sec == null || !Number.isFinite(+sec)) return "";
  const s = Math.max(0, Math.round(+sec));
  if (s < 90) return `${s} s since the last sample`;
  return `${Math.round(s / 60)} min since the last sample`;
}

function packPoints(snapshot, drive) {
  const rows = snapshot?.gate_samples?.samples || [];
  const t0 = drive.started_ts;
  const t1 = drive.ended_ts;
  return rows
    .filter((s) => s.signal === "PackVoltage" && Number.isFinite(s.value_num) && s.ts >= t0 - 180 && s.ts <= t1 + 30)
    .map((s) => ({ t: s.ts - t0, v: s.value_num, reason: s.reason || "", accepted: s.accepted }))
    .sort((a, b) => a.t - b.t);
}

function seriesFor(detail, snapshot) {
  const samples = detail.samples || [];
  const list = [];
  if (samples.length >= 2) {
    list.push({
      id: "speed",
      title: "Speed",
      unit: "km/h",
      digits: 0,
      kind: kindOf(detail, "v_dash_ms"),
      color: "#1c1915",
      points: samples.map((s) => ({ t: s.t_s, v: s.v_dash_ms * 3.6 })),
    });
    list.push({
      id: "power",
      title: "Wheel power",
      unit: "kW",
      digits: 1,
      kind: kindOf(detail, "p_wheel_w"),
      color: "#c2410c",
      zero: true,
      points: samples.map((s) => ({ t: s.t_s, v: s.p_wheel_w / 1000 })),
    });
  }
  for (const sig of detail.signals || []) {
    const pts = (sig.samples || []).filter((p) => Number.isFinite(p.t_s) && Number.isFinite(p.v)).map((p) => ({ t: p.t_s, v: p.v }));
    if (pts.length < 2) continue;
    list.push({
      id: sig.id,
      title: titleOf(sig.id),
      unit: sig.unit === "C" ? "°C" : (sig.unit || ""),
      digits: sig.unit === "%" ? 1 : 1,
      kind: sig.kind || "telemetry",
      source: sig.source || "",
      color: "#1d4e89",
      points: pts,
    });
  }
  const pack = packPoints(snapshot, detail.drive);
  if (pack.length >= 2) {
    list.push({
      id: "pack_voltage",
      title: "Pack voltage",
      unit: "V",
      digits: 1,
      kind: "telemetry",
      color: "#1d4e89",
      y0: 0,
      dots: true,
      points: pack,
    });
  }
  return list;
}

function sharpest(samples) {
  let best = null;
  for (let i = 1; i < samples.length; i += 1) {
    const a = samples[i - 1];
    const b = samples[i];
    const dt = b.t_s - a.t_s;
    if (!(dt > 0) || dt > 15) continue;
    const decel = (b.v_dash_ms - a.v_dash_ms) / dt;
    if (!Number.isFinite(decel)) continue;
    if (!best || decel < best.decel) best = { t: b.t_s, decel, speed: a.v_dash_ms * 3.6, dt };
  }
  return best;
}

function brakes(drive) {
  return (drive.events || []).filter((e) => e.kind === "hard_brake" && e.published !== false);
}

function hiddenBrakes(drive) {
  return (drive.events || []).filter((e) => e.kind === "hard_brake" && e.published === false).length;
}

function momentTitle(route, store) {
  const doc = driveDoc(store, route.id);
  if (!doc) return route.key === "slowdown" ? "Slowdown" : "Moment";
  if (route.key === "slowdown") {
    const s = sharpest(doc.samples || []);
    return s ? `Slowdown ${clock(doc.drive.started_at, s.t).time}` : "Slowdown";
  }
  if (String(route.key || "").startsWith("brake-")) {
    const ev = brakes(doc.drive)[+String(route.key).slice(6)];
    return ev ? `Hard brake ${clock(doc.drive.started_at, ev.t_s).time}` : "Hard brake";
  }
  return "Moment";
}

export function crumbItems(route, store) {
  const from = route.from === "drives" ? "drives" : "overview";
  if (route.name === "overview") return [{ label: "Overview" }];
  if (route.name === "drives") return [{ label: "Drives" }];
  if (route.name === "charges") return [{ label: "Charges" }];
  if (route.name === "battery") return [{ label: "Battery" }];
  if (route.name === "lab") return [{ label: "Lab" }];
  if (route.name === "why") {
    const article = (store.wiki || []).find((a) => a.slug === route.slug);
    return [{ label: "Lab", href: "#/lab" }, { label: article ? article.title : "Explainer" }];
  }
  if (route.name === "charge") {
    const session = sessionById(store, route.id);
    const when = session ? clock(session.started_at).date : "Session";
    return [{ label: "Charges", href: "#/charges" }, { label: `Charge ${when}` }];
  }
  if (route.name === "drive" || route.name === "signal" || route.name === "moment") {
    const doc = driveDoc(store, route.id);
    const when = doc ? clock(doc.drive.started_at).date : "Drive";
    const root = from === "drives" ? { label: "Drives", href: "#/drives" } : { label: "Overview", href: "#/" };
    const driveHref = hrefDrive(route.id, from);
    const items = [root, { label: `Drive ${when}`, href: route.name === "drive" ? null : driveHref }];
    if (route.name === "signal") items.push({ label: titleOf(route.key) });
    if (route.name === "moment") items.push({ label: momentTitle(route, store) });
    return items;
  }
  return [{ label: "Overview", href: "#/" }];
}

function latestSpread(lfp) {
  const rows = lfp?.brick_spread || [];
  for (let i = rows.length - 1; i >= 0; i -= 1) if (rows[i].gate_ok) return rows[i];
  return rows[rows.length - 1] || null;
}

function articleBy(store, slug) {
  return (store.wiki || []).find((a) => a.slug === slug);
}

function htmlText(html) {
  const doc = new DOMParser().parseFromString(String(html || ""), "text/html");
  return (doc.body.textContent || "").replace(/\s+/g, " ").trim();
}

function whyCard(store, slug, label) {
  const article = articleBy(store, slug);
  if (!article) return `<p class="meta"><a href="#/why/${esc(slug)}">${esc(label || "Why?")}</a></p>`;
  return `<section class="card why"><p class="kicker">Why?</p><h2>${esc(article.title)}</h2><p>${esc(article.tldr)}</p><p class="meta"><a href="#/why/${esc(article.slug)}">Open this explainer</a></p></section>`;
}

function bindReadout(el, cursor, series, startedAt, scale) {
  const paint = () => {
    const t = cursor.get();
    if (t == null || !el) return;
    const bits = [clock(startedAt, t * (scale || 1)).time];
    series.forEach((s) => {
      const p = nearest(s.points, t);
      if (!p) return;
      const gap = Math.abs(p.t - t);
      bits.push(`${s.title} ${fmt(p.v, s.digits)} ${s.unit}${gap > 15 ? " nearest" : ""}`);
    });
    el.textContent = bits.join(" · ");
  };
  cursor.sub(paint);
  paint();
}

function domainOf(list) {
  const ts = list.flatMap((s) => s.points.map((p) => p.t));
  if (!ts.length) return [0, 1];
  return [Math.min(...ts), Math.max(...ts)];
}

function mountSeries(canvas, series, cursor, domain) {
  if (!canvas || !series) return;
  mountLine(canvas, {
    points: series.points,
    cursor,
    color: series.color,
    zero: series.zero,
    dots: series.dots,
    y0: series.y0,
    y1: series.y1,
    x0: domain[0],
    x1: domain[1],
  });
}

export async function draw(view, route, store) {
  if (route.name === "overview") return drawOverview(view, store);
  if (route.name === "drives") return drawDrives(view, store);
  if (route.name === "drive") return drawDrive(view, route, store);
  if (route.name === "signal") return drawSignal(view, route, store);
  if (route.name === "moment") return drawMoment(view, route, store);
  if (route.name === "charges") return drawCharges(view, store);
  if (route.name === "charge") return drawCharge(view, route, store);
  if (route.name === "battery") return drawBattery(view, store);
  if (route.name === "lab") return drawLab(view, store);
  if (route.name === "why") return drawWhy(view, route, store);
  view.innerHTML = `<p class="empty">That view is not in the shell.</p>`;
}

function drawOverview(view, store) {
  const car = store.car || {};
  const live = store.snapshot?.live || {};
  const band = live.voltage_band || {};
  const soc = car.soc_pct;
  const ring = Number.isFinite(+soc) ? ` style="--p:${Math.max(0, Math.min(100, +soc))}"` : "";
  const lastDrive = drives(store)[0];
  const lastCharge = sessions(store)[0];
  const spread = latestSpread(store.snapshot?.lfp_health);
  const base = store.snapshot?.lfp_health?.baseline;
  const nominal = store.snapshot?.lfp_health?.nominal_full_pack_kwh;
  const chips = [];
  if (band.band) chips.push(chip(`${band.band} bus`));
  if (band.hv_layer_ok === true) chips.push(chip("HV bus ok", "telemetry"));
  if (band.hv_layer_ok === false) chips.push(chip("HV bus not ok", "inferred"));
  if (band.bms_state) chips.push(chip(`BMS ${band.bms_state}`));
  const driveCard = lastDrive ? `<a class="card zoom" href="${hrefDrive(lastDrive.id, "overview")}"><p class="kicker">Last drive</p><h2>${esc(clock(lastDrive.started_at).label)}</h2><p class="sum">${esc(safeText(lastDrive.summary) || "Drive")}</p><p class="meta">${esc(fmt(lastDrive.energy_used_kwh, 2))} kWh · ${esc(sourceLabel(lastDrive.energy_source))}</p><span class="open">Open</span></a>` : `<section class="card"><p class="kicker">Last drive</p><p class="empty">No drive in this record.</p></section>`;
  const chargeCard = lastCharge ? `<a class="card zoom" href="#/charges/${encodeURIComponent(lastCharge.id)}"><p class="kicker">Last charge</p><h2>${esc(clock(lastCharge.started_at).label)}</h2><p class="sum">${esc(fmt(lastCharge.start_soc, 1))}% → ${esc(fmt(lastCharge.end_soc, 1))}%</p><p class="meta">${esc(fmt(lastCharge.energy_added_kwh, 2))} kWh · ${esc(lastCharge.charger_kind || "Charge")} · ${esc(minutes(lastCharge.duration_min))}</p><span class="open">Open</span></a>` : `<section class="card"><p class="kicker">Last charge</p><p class="empty">No charge in this record.</p></section>`;
  let battery = `<section class="card"><p class="kicker">Battery</p><p class="empty">No pack-health samples in this record.</p></section>`;
  if (spread) {
    const delta = base && Number.isFinite(base.spread_mv) ? spread.spread_mv - base.spread_mv : null;
    const deltaText = delta == null ? "" : `${fmt(Math.abs(delta), 2)} mV ${delta >= 0 ? "above" : "below"} the ${esc(base.date_label || "baseline")} baseline`;
    battery = `<a class="card zoom" href="#/battery"><p class="kicker">Battery</p><h2>${esc(fmt(spread.spread_mv, 2))} <small>mV spread</small></h2><p class="sum">${esc(spread.load || "sample")} · pack ${esc(fmt(spread.pack_temp_c, 1))} °C · bus ${esc(fmt(spread.bus_v, 1))} V</p><p class="meta">${delta == null ? "" : `${deltaText} · calculated`}${nominal == null ? "" : `${delta == null ? "" : " · "}nominal pack ${esc(fmt(nominal, 1))} kWh`}</p><span class="open">Open</span></a>`;
  }
  view.innerHTML = `<section class="card hero"><div class="ring"${ring}><div><b>${esc(fmt(soc, 1))}<small>%</small></b><span>${esc(car.state_label || car.phase || "Car")}</span></div></div><div><div class="stats">${stat(fmt(car.range_km, 0), "km", "Range")}${stat(fmt(car.inside_temp_c, 1), "°C", "Inside")}${stat(fmt(car.outside_temp_c, 1), "°C", "Outside")}${stat(fmt(band.latest_v, 1), "V", "Pack voltage")}</div><div class="chips">${chips.join("")}<a class="textlink" href="#/why/hv-contactor-precharge">Why this voltage?</a></div><p class="meta">${esc(age(live.staleness_sec))}</p></div></section><div class="pair">${driveCard}${chargeCard}</div><div class="pair single">${battery}</div>`;
}

function drawDrives(view, store) {
  const rows = drives(store);
  const days = store.timeline?.days;
  const episodes = store.timeline?.episodes?.length;
  const line = days && episodes != null ? `${episodes} episodes in the last ${days} days` : `${rows.length} drives`;
  const list = rows.map((d) => `<a class="card zoom row" href="${hrefDrive(d.id, "drives")}"><div><p class="kicker">${esc(clock(d.started_at).label)}</p><h2>${esc(fmt(d.distance_km, 1))} km · ${esc(minutes(d.duration_min))}</h2><p class="meta">${esc(fmt(d.wh_per_km, 0))} Wh/km calculated · ${esc(fmt(d.energy_used_kwh, 2))} kWh · ${esc(sourceLabel(d.energy_source))}</p></div><span class="open">Open</span></a>`).join("");
  const crit = criticalLine(store);
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(line)}</p><h1>Drives</h1></div></div>${crit ? `<p class="meta">${esc(crit)}</p>` : ""}<div class="rows">${list || `<p class="empty">No drives in this record.</p>`}</div>`;
}

function criticalLine(store) {
  const doc = store.critical;
  if (!doc || !Array.isArray(doc.segments)) return "";
  const th = doc.thresholds?.hard_decel_mps2;
  const n = doc.segments.length;
  if (th == null) return `${n} critical segments`;
  return `${n} critical segment${n === 1 ? "" : "s"} at the ${fmt(th, 1)} m/s² threshold`;
}

function drawDrive(view, route, store) {
  const doc = driveDoc(store, route.id);
  if (!doc) {
    view.innerHTML = `<p class="empty">This drive is not in the record.</p>`;
    return;
  }
  const drive = doc.drive;
  const when = clock(drive.started_at);
  const samples = doc.samples || [];
  const list = seriesFor(doc, store.snapshot);
  const speed = list.find((s) => s.id === "speed");
  const power = list.find((s) => s.id === "power");
  const notes = (drive.notes || []).map(safeText).filter(Boolean);
  const strip = Number.isFinite(+doc.strip_m) ? `${Math.round(+doc.strip_m)} m` : "the end cap";
  const routeNote = drive.track === "withheld" ? "Route withheld for this drive." : `Relative metres, north up. The first and last ${strip} of the trace are withheld.`;
  const slow = sharpest(samples);
  const moments = [];
  brakes(drive).forEach((ev, i) => {
    moments.push(`<a class="drill" href="${hrefMoment(drive.id, `brake-${i}`, route.from)}"><b>Hard brake ${esc(clock(drive.started_at, ev.t_s).time)}</b><span>${esc(fmt(ev.decel_mps2, 2))} m/s² · ${esc(fmt(ev.speed_kmh, 0))} km/h · calculated</span></a>`);
  });
  if (slow) {
    moments.push(`<a class="drill" href="${hrefMoment(drive.id, "slowdown", route.from)}"><b>Slowdown ${esc(clock(drive.started_at, slow.t).time)}</b><span>${esc(fmt(slow.decel, 2))} m/s² over ${esc(fmt(slow.dt, 0))} s · calculated from speed</span></a>`);
  }
  const hidden = hiddenBrakes(drive);
  const signals = list.filter((s) => s.id !== "speed" && s.id !== "power").map((s) => `<a class="drill" href="${hrefSignal(drive.id, s.id, route.from)}"><b>${esc(s.title)}</b><span>${esc(s.kind)}${s.source ? ` · ${esc(s.source)}` : ""} · ${esc(s.unit)}</span></a>`);
  const speedLink = speed ? `<a class="drill" href="${hrefSignal(drive.id, "speed", route.from)}"><b>Speed</b><span>${esc(speed.kind)} · km/h</span></a>` : "";
  const powerLink = power ? `<a class="drill" href="${hrefSignal(drive.id, "power", route.from)}"><b>Wheel power</b><span>${esc(power.kind)} · kW</span></a>` : "";
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(drive.synthetic ? "Synthetic drive" : "Drive")}</p><h1>${esc(when.label)}</h1></div></div><div class="stats headstats">${stat(fmt(drive.distance_km, 1), "km", "Distance")}${stat(minutes(drive.duration_min), "", "Duration")}${stat(fmt(drive.wh_per_km, 0), "Wh/km", "Efficiency")}${stat(fmt(drive.energy_used_kwh, 2), "kWh", "Energy")}</div><p class="meta chips">${chip(sourceLabel(drive.energy_source))}${chip("Wh/km calculated", "calculated")}${drive.grade ? chip(`grade ${drive.grade}`, drive.grade) : ""}${drive.blinkers ? chip(`blinkers ${drive.blinkers}`, drive.blinkers) : ""}${Number.isFinite(+drive.top_speed_kmh) ? chip(`top ${fmt(drive.top_speed_kmh, 0)} km/h`) : ""}</p><div class="grid-2"><section class="card"><div class="card-h"><h2>Route</h2>${chip("relative m")}</div><canvas class="route" id="route" role="img" aria-label="Route in relative metres"></canvas><p class="cap">${esc(routeNote)}</p></section><div class="stack"><section class="card"><div class="card-h"><h2>Speed</h2>${speed ? chip(speed.kind, speed.kind) : ""}</div><canvas class="chart" id="speed" role="img" aria-label="Speed"></canvas></section><section class="card"><div class="card-h"><h2>Wheel power</h2>${power ? chip(power.kind, power.kind) : ""}</div><canvas class="chart" id="power" role="img" aria-label="Wheel power"></canvas></section></div></div><p class="readout card" id="readout" aria-live="polite"></p><div class="grid-2 lower"><section class="card"><div class="card-h"><h2>Energy</h2>${chip("from the record")}</div><div class="stats">${stat(fmt(drive.regen_kwh, 2), "kWh", "Regen")}${stat(fmt(drive.friction_kwh, 2), "kWh", "Friction")}${stat(fmt(drive.avg_speed_kmh, 0), "km/h", "Average speed")}${Number.isFinite(+drive.avg_temp_c) ? stat(fmt(drive.avg_temp_c, 1), "°C", "Average temp") : ""}</div>${notes.length ? `<ul class="notes">${notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul>` : ""}<div class="actions"><a class="btn primary" href="/replay">3D Ride Replay</a><a class="btn" href="#/why/cold-regen-thermal">Why regen?</a></div></section><section class="card"><div class="card-h"><h2>Zoom in</h2></div>${hidden ? `<p class="meta">${hidden} braking peak${hidden === 1 ? "" : "s"} sit in the withheld ends.</p>` : ""}<div class="drills">${moments.join("")}${signals.join("")}${speedLink}${powerLink}</div><p class="meta">${esc(criticalLine(store))}</p></section></div>`;
  const cursor = Cursor();
  const t0 = speed ? speed.points.reduce((a, p) => (p.v > a.v ? p : a), speed.points[0]).t : (samples[0]?.t_s || 0);
  cursor.set(t0);
  const dom = speed ? [speed.points[0].t, speed.points[speed.points.length - 1].t] : [0, 1];
  mountRoute(view.querySelector("#route"), { samples, cursor });
  mountSeries(view.querySelector("#speed"), speed, cursor, dom);
  mountSeries(view.querySelector("#power"), power, cursor, dom);
  if (speed || power) bindReadout(view.querySelector("#readout"), cursor, [speed, power].filter(Boolean), drive.started_at, 1);
}

function drawSignal(view, route, store) {
  const doc = driveDoc(store, route.id);
  if (!doc) {
    view.innerHTML = `<p class="empty">This drive is not in the record.</p>`;
    return;
  }
  const list = seriesFor(doc, store.snapshot);
  const primary = list.find((s) => s.id === route.key);
  if (!primary) {
    view.innerHTML = `<p class="empty">That signal is not in this drive.</p>`;
    return;
  }
  const companion = primary.id === "power" ? list.find((s) => s.id === "speed") : primary.id === "speed" ? list.find((s) => s.id === "power") : list.find((s) => s.id === "speed");
  const during = primary.id === "pack_voltage" ? primary.points.filter((p) => p.t >= 0) : [];
  const before = primary.id === "pack_voltage" ? primary.points.filter((p) => p.t < 0) : [];
  let blurb = "";
  if (primary.id === "pack_voltage") {
    const bits = ["Gate samples from 180 s before the drive to 30 s after."];
    if (during.length) {
      const vs = during.map((p) => p.v);
      bits.push(`${during.length} readings during the drive, ${fmt(Math.min(...vs), 1)}–${fmt(Math.max(...vs), 1)} V.`);
    }
    if (before.length) bits.push(`Latest before the drive: ${fmt(before[before.length - 1].v, 1)} V at ${fmt(before[before.length - 1].t, 0)} s.`);
    blurb = bits.join(" ");
  }
  const why = WHY[primary.id] ? whyCard(store, WHY[primary.id], "Why?") : "";
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(primary.kind)}${primary.source ? ` · ${esc(primary.source)}` : ""} · ${esc(primary.unit || "")}</p><h1>${esc(primary.title)}</h1></div></div>${blurb ? `<p class="sum">${esc(blurb)}</p>` : ""}<div class="stack"><section class="card"><div class="card-h"><h2>${esc(primary.title)}</h2>${chip(primary.kind, primary.kind)}</div><canvas class="chart tall" id="primary" role="img" aria-label="${esc(primary.title)}"></canvas></section>${companion ? `<section class="card"><div class="card-h"><h2>${esc(companion.title)}</h2>${chip(companion.kind, companion.kind)}</div><canvas class="chart" id="companion" role="img" aria-label="${esc(companion.title)}"></canvas></section>` : ""}</div><p class="readout card" id="readout" aria-live="polite"></p><p class="cap">One cursor, both charts.</p>${why}`;
  const cursor = Cursor();
  const dom = domainOf([primary, companion].filter(Boolean));
  const start = primary.points.find((p) => p.t >= 0) || primary.points[Math.floor(primary.points.length / 2)];
  cursor.set(start.t);
  mountSeries(view.querySelector("#primary"), primary, cursor, dom);
  mountSeries(view.querySelector("#companion"), companion, cursor, dom);
  bindReadout(view.querySelector("#readout"), cursor, [primary, companion].filter(Boolean), doc.drive.started_at, 1);
}

function drawMoment(view, route, store) {
  const doc = driveDoc(store, route.id);
  if (!doc) {
    view.innerHTML = `<p class="empty">This drive is not in the record.</p>`;
    return;
  }
  const list = seriesFor(doc, store.snapshot);
  const speed = list.find((s) => s.id === "speed");
  const power = list.find((s) => s.id === "power");
  let t = null;
  let headline = "Moment";
  let detail = "";
  let kind = "calculated";
  if (route.key === "slowdown") {
    const s = sharpest(doc.samples || []);
    if (!s) {
      view.innerHTML = `<p class="empty">No speed samples to measure a slowdown.</p>`;
      return;
    }
    t = s.t;
    headline = `Slowdown ${clock(doc.drive.started_at, s.t).time}`;
    detail = `${fmt(s.decel, 2)} m/s² over ${fmt(s.dt, 0)} s, from ${fmt(s.speed, 0)} km/h. Calculated from neighbouring speed samples. This is the steepest step in the trace, not a hard-brake event unless the record lists one.`;
  } else if (String(route.key || "").startsWith("brake-")) {
    const ev = brakes(doc.drive)[+String(route.key).slice(6)];
    if (!ev) {
      view.innerHTML = `<p class="empty">That hard brake is not in this drive.</p>`;
      return;
    }
    t = ev.t_s;
    headline = `Hard brake ${clock(doc.drive.started_at, ev.t_s).time}`;
    detail = `${fmt(ev.decel_mps2, 2)} m/s² at ${fmt(ev.speed_kmh, 0)} km/h. Calculated by the drive record.`;
  } else {
    view.innerHTML = `<p class="empty">That moment is not in this drive.</p>`;
    return;
  }
  const note = (doc.drive.notes || []).map(safeText).find((n) => /hard brak/i.test(n)) || "";
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(kind)}</p><h1>${esc(headline)}</h1></div></div><p class="sum">${esc(detail)}</p>${note ? `<p class="meta">${esc(note)}</p>` : ""}<div class="stack"><section class="card"><div class="card-h"><h2>Speed</h2>${speed ? chip(speed.kind, speed.kind) : ""}</div><canvas class="chart tall" id="speed" role="img" aria-label="Speed around this moment"></canvas></section><section class="card"><div class="card-h"><h2>Wheel power</h2>${power ? chip(power.kind, power.kind) : ""}</div><canvas class="chart" id="power" role="img" aria-label="Wheel power around this moment"></canvas></section></div><p class="readout card" id="readout" aria-live="polite"></p><p class="cap">Window of 45 s on either side. One cursor.</p>${whyCard(store, "cold-regen-thermal", "Why braking energy splits")}`;
  const cursor = Cursor();
  cursor.set(t);
  const dom = [t - 45, t + 45];
  mountSeries(view.querySelector("#speed"), speed, cursor, dom);
  mountSeries(view.querySelector("#power"), power, cursor, dom);
  bindReadout(view.querySelector("#readout"), cursor, [speed, power].filter(Boolean), doc.drive.started_at, 1);
}

function drawCharges(view, store) {
  const rows = sessions(store);
  const list = rows.map((s) => {
    const brief = chargeBrief(store, s.id);
    const powers = (s.samples || []).map((p) => p.power_kw).filter((v) => Number.isFinite(v));
    const summary = safeText(brief?.summary || "");
    return `<a class="card zoom charge" href="#/charges/${encodeURIComponent(s.id)}"><div><p class="kicker">${esc(clock(s.started_at).label)} · ${esc(s.charger_kind || "Charge")}</p><h2>${esc(fmt(s.start_soc, 1))}% → ${esc(fmt(s.end_soc, 1))}%</h2><p class="sum">${esc(summary)}</p><p class="meta">${esc(fmt(s.energy_added_kwh, 2))} kWh · ${esc(minutes(s.duration_min))}${Number.isFinite(+s.peak_kw) ? ` · peak ${esc(fmt(s.peak_kw, 1))} kW` : ""}</p></div>${spark(powers, "#c2410c")}</a>`;
  }).join("");
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${rows.length} session${rows.length === 1 ? "" : "s"}</p><h1>Charges</h1></div></div><div class="rows">${list || `<p class="empty">No charges in this record.</p>`}</div>`;
}

function drawCharge(view, route, store) {
  const session = sessionById(store, route.id);
  if (!session) {
    view.innerHTML = `<p class="empty">This charge is not in the record.</p>`;
    return;
  }
  const brief = chargeBrief(store, session.id);
  const notes = (brief?.notes || []).map(safeText).filter(Boolean);
  const samples = (session.samples || []).filter((s) => Number.isFinite(s.t_min));
  const soc = { id: "soc", title: "State of charge", unit: "%", digits: 1, kind: "telemetry", color: "#1d7a4a", points: samples.filter((s) => Number.isFinite(s.soc_pct)).map((s) => ({ t: s.t_min, v: s.soc_pct })) };
  const power = { id: "power", title: "Power", unit: "kW", digits: 1, kind: "telemetry", color: "#c2410c", points: samples.filter((s) => Number.isFinite(s.power_kw)).map((s) => ({ t: s.t_min, v: s.power_kw })) };
  const extras = [];
  if (session.preconditioned === true) extras.push(chip("preconditioned"));
  if (Number.isFinite(+session.preheat_minutes)) extras.push(chip(`preheat ${fmt(session.preheat_minutes, 0)} min`));
  if (Number.isFinite(+session.preheat_kwh)) extras.push(chip(`preheat ${fmt(session.preheat_kwh, 2)} kWh`));
  if (Number.isFinite(+session.pack_temp_start_c)) extras.push(chip(`pack start ${fmt(session.pack_temp_start_c, 1)} °C`));
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(session.charger_kind || "Charge")}${session.fast_charger_type ? ` · ${esc(session.fast_charger_type)}` : ""}</p><h1>${esc(clock(session.started_at).label)}</h1></div></div><div class="stats headstats">${stat(fmt(session.energy_added_kwh, 2), "kWh", "Energy added")}${stat(`${fmt(session.start_soc, 0)}–${fmt(session.end_soc, 0)}`, "%", "State of charge")}${stat(minutes(session.duration_min), "", "Duration")}${stat(fmt(session.peak_kw, 1), "kW", "Peak")}</div><p class="chips">${chip(sourceLabel(session.energy_source || brief?.energy_source))}${Number.isFinite(+session.avg_kw_raw) ? chip(`avg ${fmt(session.avg_kw_raw, 1)} kW raw`) : ""}${Number.isFinite(+session.avg_kw_clean) ? chip(`avg ${fmt(session.avg_kw_clean, 1)} kW heater excluded`) : ""}${extras.join("")}</p><div class="stack"><section class="card"><div class="card-h"><h2>State of charge</h2>${chip("sample")}</div><canvas class="chart" id="soc" role="img" aria-label="State of charge during the charge"></canvas></section><section class="card"><div class="card-h"><h2>Power</h2>${chip("sample")}</div><canvas class="chart" id="power" role="img" aria-label="Charge power"></canvas></section></div><p class="readout card" id="readout" aria-live="polite"></p>${notes.length ? `<section class="card"><h2>Record notes</h2><ul class="notes">${notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul></section>` : ""}`;
  if (soc.points.length < 2 && power.points.length < 2) return;
  const cursor = Cursor();
  const dom = domainOf([soc, power].filter((s) => s.points.length));
  const mid = soc.points[Math.floor(soc.points.length / 2)] || power.points[0];
  if (mid) cursor.set(mid.t);
  mountSeries(view.querySelector("#soc"), soc.points.length ? soc : null, cursor, dom);
  mountSeries(view.querySelector("#power"), power.points.length ? power : null, cursor, dom);
  const el = view.querySelector("#readout");
  const paint = () => {
    const t = cursor.get();
    if (t == null) return;
    const when = clock(session.started_at, t * 60);
    const bits = [when.time];
    [soc, power].forEach((s) => {
      if (s.points.length < 1) return;
      const p = nearest(s.points, t);
      bits.push(`${s.title} ${fmt(p.v, s.digits)} ${s.unit}`);
    });
    const sample = samples.reduce((best, s) => (Math.abs(s.t_min - t) < Math.abs((best?.t_min ?? 1e9) - t) ? s : best), null);
    if (sample?.reason) bits.push(String(sample.reason).replaceAll("_", " "));
    el.textContent = bits.join(" · ");
  };
  cursor.sub(paint);
  paint();
}

function drawBattery(view, store) {
  const lfp = store.snapshot?.lfp_health;
  if (!lfp) {
    view.innerHTML = `<p class="empty">No battery record.</p>`;
    return;
  }
  const spread = latestSpread(lfp);
  const base = lfp.baseline || {};
  const delta = spread && Number.isFinite(base.spread_mv) ? spread.spread_mv - base.spread_mv : null;
  const off = offsetFrom(store);
  const rows = (lfp.brick_spread || []).filter((r) => r.gate_ok && Number.isFinite(r.spread_mv));
  const spreadSeries = { title: "Cell spread", unit: "mV", digits: 2, color: "#1d4e89", points: rows.map((r) => ({ t: r.ts, v: r.spread_mv, soc: r.soc_pct, temp: r.pack_temp_c, load: r.load })) };
  const busSeries = { title: "Bus voltage", unit: "V", digits: 1, color: "#1c1915", points: rows.filter((r) => Number.isFinite(r.bus_v)).map((r) => ({ t: r.ts, v: r.bus_v })) };
  const bands = lfp.cold_regen?.by_pack_temp_band || [];
  const resist = lfp.pack_resistance || [];
  const maxOhm = Math.max(1, ...resist.map((r) => (Number.isFinite(r.mohm) ? r.mohm : 0)));
  view.innerHTML = `<div class="page-h"><div><p class="kicker">Pack health</p><h1>${spread ? `${esc(fmt(spread.spread_mv, 2))} mV` : "Battery"}</h1></div></div>${spread ? `<p class="sum">${esc(spread.load || "sample")} · ${esc(fmt(spread.soc_pct, 1))}% · pack ${esc(fmt(spread.pack_temp_c, 1))} °C · bus ${esc(fmt(spread.bus_v, 1))} V${spread.gate_ok ? " · gate ok" : ""}</p>` : ""}<p class="meta">Baseline ${esc(fmt(base.spread_mv, 2))} mV · ${esc(base.date_label || "undated")} · source ${esc(base.source || "unlabeled")}${delta == null ? "" : ` · ${esc(fmt(Math.abs(delta), 2))} mV ${delta >= 0 ? "above" : "below"} baseline, calculated`}${lfp.nominal_full_pack_kwh == null ? "" : ` · nominal pack ${esc(fmt(lfp.nominal_full_pack_kwh, 1))} kWh`}</p><div class="stack"><section class="card"><div class="card-h"><h2>Cell spread</h2>${chip("telemetry", "telemetry")}</div><canvas class="chart" id="spread" role="img" aria-label="Cell spread"></canvas></section><section class="card"><div class="card-h"><h2>Bus voltage</h2>${chip("telemetry", "telemetry")}</div><canvas class="chart" id="bus" role="img" aria-label="Bus voltage"></canvas></section></div><p class="readout card" id="readout" aria-live="polite"></p><section class="card"><h2>Cold regen capture</h2><div class="bars">${bands.map((b) => `<div class="barline"><span>${esc(b.band)}</span><b>${b.capture_pct == null ? "—" : `${esc(fmt(b.capture_pct, 1))}%`}</b><em>${esc(String(b.n))} samples</em></div>`).join("")}</div></section><section class="card"><h2>Pack resistance</h2><div class="bars">${resist.map((r) => `<div class="barline"><span>${esc(r.band)}</span><span class="bar"><i style="width:${Number.isFinite(r.mohm) ? Math.max(4, (r.mohm / maxOhm) * 100) : 0}%"></i></span><em>${r.mohm == null ? "—" : `${esc(fmt(r.mohm, 1))} mΩ`} · ${esc(String(r.n))}</em></div>`).join("")}</div></section><div class="pair">${whyCard(store, "lfp-top-balance", "Why the voltage stays flat")}${whyCard(store, "cold-regen-thermal", "Why cold regen fades")}</div>`;
  if (spreadSeries.points.length < 2) return;
  const cursor = Cursor();
  const dom = domainOf([spreadSeries, busSeries]);
  cursor.set(spreadSeries.points[spreadSeries.points.length - 1].t);
  mountSeries(view.querySelector("#spread"), spreadSeries, cursor, dom);
  mountSeries(view.querySelector("#bus"), busSeries.points.length ? busSeries : null, cursor, dom);
  const el = view.querySelector("#readout");
  const paint = () => {
    const t = cursor.get();
    const p = nearest(spreadSeries.points, t);
    if (!p) return;
    const bus = nearest(busSeries.points, t);
    el.textContent = `${clockTs(p.t, off).label} · spread ${fmt(p.v, 2)} mV · ${fmt(p.soc, 1)}% · pack ${fmt(p.temp, 1)} °C${bus ? ` · bus ${fmt(bus.v, 1)} V` : ""}`;
  };
  cursor.sub(paint);
  paint();
}

async function drawLab(view, store) {
  const articles = store.wiki || [];
  const list = articles.map((a) => `<a class="drill" href="#/why/${esc(a.slug)}"><b>${esc(a.title)}</b><span>${esc(a.category || "")}${a.minutes ? ` · ${esc(String(a.minutes))} min` : ""}</span></a>`).join("");
  view.innerHTML = `<div class="page-h"><div><p class="kicker">Tools</p><h1>Lab</h1></div></div><div class="grid-2"><section class="card"><div class="card-h"><h2>Car model</h2></div><canvas class="stage" id="stage3d" aria-label="3D car model"></canvas><p class="cap">The lab scene, in the shell.</p></section><div class="stack"><section class="card"><h2>3D Ride Replay</h2><p class="sum">Play a drive back with the replay.</p><div class="actions"><a class="btn primary" href="/replay">Open Ride Replay</a></div></section><section class="card"><h2>Dashcam</h2><p class="sum">Read SEI telemetry in a dashcam clip on this machine. Nothing is uploaded.</p><div class="actions"><a class="btn" href="/dashcam">Open dashcam</a></div></section></div></div><section class="card" style="margin-top:14px"><div class="card-h"><h2>Explainers</h2></div><div class="drills">${list || `<p class="empty">Explainers did not load.</p>`}</div></section>`;
  const canvas = view.querySelector("#stage3d");
  try {
    const mod = await import("/lab/scene.js");
    await new Promise((resolve) => requestAnimationFrame(resolve));
    stage = mod.startStage(canvas);
  } catch (e) {
    const cap = canvas?.nextElementSibling;
    if (cap) cap.textContent = "The 3D scene did not start. Ride Replay is still one step away.";
  }
}

function drawWhy(view, route, store) {
  const article = articleBy(store, route.slug);
  if (!article) {
    view.innerHTML = `<p class="empty">That explainer is not in the wiki.</p>`;
    return;
  }
  const section = (article.sections || [])[0];
  const body = section ? htmlText(section.html).slice(0, 900) : "";
  view.innerHTML = `<div class="page-h"><div><p class="kicker">${esc(article.category || "Explainer")}${article.minutes ? ` · ${esc(String(article.minutes))} min` : ""}</p><h1>${esc(article.title)}</h1></div></div><p class="sum">${esc(article.subtitle || "")}</p><section class="card"><p>${esc(article.tldr || "")}</p>${section ? `<h2>${esc(section.heading || "")}</h2><p>${esc(body)}</p>` : ""}<p class="meta"><a href="/wiki#${esc(article.slug)}">Full article</a></p></section>`;
}
