import {
  ageLabel, applyLive, clockFromIso, columnKind, defaultMoment, durMin, esc, findCard, findMoment,
  finite, fixed, hashFor, latestOf, loadModel, mmss, openStream, parseHash, pointsOf, relTime, trackNote,
} from "./data.js";
import { mountRoute, mountTime, nearestPoint } from "./charts.js";
import { bindDashcam, dashcamHTML, loadWiki, whyArticle, whyIndex } from "./sheets.js";

const ui = { cursor: {} };
let model = null;
let stream = null;
let renderGen = 0;

function chip(method) {
  const m = method || "recorded";
  return '<i class="chip ' + esc(m) + '">' + esc(m) + "</i>";
}

function metric(label, value, unit, method) {
  return '<div class="stat"><b>' + esc(value) + (unit ? "<small> " + esc(unit) + "</small>" : "") + "</b><span>" + esc(label) + "</span>" + chip(method) + "</div>";
}

function viewName(route) {
  if (route.name === "moment") return "moment";
  if (route.name === "charges" || route.name === "charge") return "charges";
  if (route.name === "drive") return "drive";
  if (route.name === "why") return "why";
  if (route.name === "dashcam") return "dashcam";
  return "overview";
}

function selection(route) {
  const filter = route.name === "drives" ? "drive"
    : (route.name === "charges" || route.name === "charge") ? "charge"
    : (route.name === "parks" || route.name === "park") ? "park"
    : route.name === "moments" ? "moment"
    : "all";
  let open = null;
  if (route.name === "drive") open = findCard(model, "drive", route.a) || latestOf(model, "drive");
  else if (route.name === "charges") open = latestOf(model, "charge");
  else if (route.name === "charge") open = findCard(model, "charge", route.a) || latestOf(model, "charge");
  else if (route.name === "park") open = findCard(model, "park", route.a);
  else if (route.name === "moment") open = findMoment(model, route.a, route.b);
  const parent = open && open.kind === "moment" ? findCard(model, "drive", open.alias) : open;
  const zoomed = !!(parent && parent.kind !== "moment") || route.name === "moment";
  return { filter, open, parent, zoomed };
}

function paintLive() {
  const phase = document.getElementById("now-phase");
  if (phase) phase.textContent = model.car.phase || "";
  const state = document.getElementById("now-state");
  if (state) state.textContent = model.car.stateLabel || "";
  const soc = document.getElementById("now-soc");
  if (soc) soc.textContent = fixed(model.car.soc, 1) + "%";
  const bus = document.getElementById("now-bus");
  if (bus && model.bus.volts != null) {
    const open = model.bus.hvFloor != null && model.bus.volts < model.bus.hvFloor;
    bus.textContent = fixed(model.bus.volts, 0) + " V " + (open ? "open bus" : (model.bus.band || "bus"));
  }
}

function nowHTML(zoomed) {
  const c = model.car;
  const h = model.health;
  const b = model.bus;
  const openBus = b.hvFloor != null && b.volts != null && b.volts < b.hvFloor;
  if (zoomed) {
    return '<button type="button" class="slim" data-go="#/"><b id="now-phase">' + esc(c.phase) + '</b><span id="now-state">' + esc(c.stateLabel) + " · " + esc(fixed(c.soc, 0)) + "%</span><span>Back to now</span></button>";
  }
  const drive = model.lastDrive;
  const charge = model.lastCharge;
  const healthLine = h.spreadMv == null ? "No resting brick spread in this log" : fixed(h.spreadMv, 1) + " mV spread at rest";
  const healthSub = (h.nominalKwh == null ? "" : "Nominal pack " + fixed(h.nominalKwh, 1) + " kWh")
    + (h.packTemp == null ? "" : " · pack " + fixed(h.packTemp, 1) + "°");
  const busLine = b.volts == null ? "No bus voltage" : fixed(b.volts, 1) + " V " + (openBus ? "on an open bus" : (b.band ? b.band + " bus" : "on the bus"));
  return '<article class="now">'
    + '<div class="now-top"><div><p class="kicker">Now</p><h2 class="phase" id="now-phase">' + esc(c.phase) + '</h2><p class="sub" id="now-state">' + esc(c.stateLabel) + (c.gear ? " · gear " + esc(c.gear) : "") + "</p></div>"
    + '<div class="clock">' + esc(clockFromIso(c.asOf)) + "<br>" + esc(relTime(model.nowTs, c.asOfTs) || "") + "</div></div>"
    + '<div class="now-stats">'
    + '<div class="stat soc"><b id="now-soc">' + esc(fixed(c.soc, 1)) + '%</b><span>State of charge</span></div>'
    + '<div class="stat"><b>' + esc(fixed(c.rangeKm, 0)) + '<small> km</small></b><span>Range</span></div>'
    + '<div class="stat"><b>' + esc(fixed(c.inside, 0)) + "° <small>/ " + esc(fixed(c.outside, 0)) + '°</small></b><span>Inside / outside</span></div>'
    + "</div>"
    + '<div class="health"><div><b>' + esc(healthLine) + "</b><p>" + esc(healthSub) + '</p></div>' + chip(h.method || "recorded") + '<button type="button" data-go="' + esc(hashFor(["why", "lfp-top-balance"])) + '">Why?</button></div>'
    + '<div class="bus"><div><b id="now-bus">' + esc(busLine) + "</b><p>" + esc(ageLabel(b.ageSec)) + '</p></div>' + chip("telemetry") + '<button type="button" data-go="' + esc(hashFor(["why", "hv-contactor-precharge"])) + '">Why?</button></div>'
    + '<div class="twins">'
    + twin(drive, "Last drive", drive ? hashFor(["drive", drive.alias]) : "#/drives")
    + twin(charge, "Last charge", charge ? hashFor(["charge", charge.alias]) : "#/charges")
    + "</div></article>";
}

function twin(card, label, go) {
  if (!card) return '<div class="twin"><i>' + esc(label) + '</i><b>None in this log</b><span>The feed has no ' + esc(label.toLowerCase()) + " yet.</span></div>";
  return '<button type="button" class="twin" data-go="' + esc(go) + '"><i>' + esc(label) + "</i><b>" + esc(card.title) + "</b><span>" + esc(card.line) + "</span></button>";
}

function banner() {
  const bits = [];
  if (model.demoLabel) bits.push(model.demoLabel);
  else if (model.synthetic) bits.push("Synthetic");
  if (model.privacy) bits.push("Privacy on");
  if (model.car.provenance) bits.push("Car readings · " + model.car.provenance);
  return '<p class="banner">' + bits.map((b) => esc(b)).join(" · ") + "</p>";
}

function cardHTML(card, route, parent) {
  const isOpen = parent && parent.key === card.key;
  let go = hashFor([card.kind === "moment" ? "moment" : card.kind, card.alias]);
  if (card.kind === "moment") go = hashFor(["moment", card.alias, card.signal]);
  if (card.kind === "drive" && !card.alias) go = "#/drives";
  if (isOpen && route.name === "moment") go = hashFor(["drive", card.alias]);
  else if (isOpen) go = "#/";
  const kicker = card.kind === "moment" ? card.method : card.kind;
  return '<article class="card ' + esc(card.kind) + (isOpen ? " open" : "") + '" id="card-' + esc(card.key) + '">'
    + '<button type="button" class="card-h" data-go="' + esc(go) + '" aria-expanded="' + (isOpen ? "true" : "false") + '">'
    + '<i class="dot" aria-hidden="true"></i><div><p class="kicker">' + esc(kicker) + "</p><h3>" + esc(card.title) + '</h3><p class="sub">' + esc(card.line || "") + "</p></div>"
    + '<span class="when">' + esc(card.when || relTime(model.nowTs, card.startTs)) + "</span></button>"
    + (isOpen ? detailHTML(card) : "")
    + "</article>";
}

function detailHTML(card) {
  if (card.kind === "drive") return driveDetail(card);
  if (card.kind === "charge") return chargeDetail(card);
  if (card.kind === "park") return parkDetail(card);
  return "";
}

function driveDetail(card) {
  const bag = model.byAlias[card.alias] || {};
  const detail = bag.detail;
  const drive = (detail && detail.drive) || bag.row || {};
  if (!detail) return '<div class="detail"><p class="sub">This drive has a summary only. The sample trace did not load.</p></div>';
  const moments = bag.moments || [];
  const losses = drive.losses || {};
  const rows = [["Aero", losses.aero_wh_km], ["Rolling", losses.rolling_wh_km], ["Grade", losses.grade_wh_km], ["Heat", losses.hvac_wh_km]]
    .filter((pair) => finite(pair[1]) != null);
  const max = rows.reduce((m, pair) => Math.max(m, Math.abs(pair[1])), 1);
  const lossHTML = rows.map((pair) => {
    const neg = pair[1] < 0;
    const w = Math.round(Math.abs(pair[1]) / max * 100);
    return '<div class="loss' + (neg ? " neg" : "") + '"><span>' + esc(pair[0]) + '</span><div class="bar"><i style="width:' + w + '%"></i></div><b>' + esc(fixed(pair[1], 0)) + "</b></div>";
  }).join("");
  const notes = (Array.isArray(drive.notes) ? drive.notes : []).slice(0, 2).map((n) => "<li>" + esc(n) + "</li>").join("");
  const momentBtns = moments.map((m) => '<button type="button" data-go="' + esc(hashFor(["moment", card.alias, m.signal])) + '"><b>' + esc(m.title) + "</b><span>" + esc(fixed(m.value, m.unit === "V" || m.unit === "kW" ? 1 : 2)) + " " + esc(m.unit) + " · " + esc(m.method) + "</span></button>").join("");
  const actions = '<div class="actions"><a class="primary" href="/replay?trip=' + encodeURIComponent(card.alias) + '">3D Ride Replay</a>'
    + '<button type="button" data-go="' + esc(hashFor(["why", "pitot-aero-heater-bias"])) + '">Why this efficiency?</button>'
    + '<button type="button" data-go="' + esc(hashFor(["why", "cold-regen-thermal"])) + '">Why regen?</button></div>';
  return '<div class="detail"><div class="metrics">'
    + metric("Distance", fixed(drive.distance_km, 1), "km", "recorded")
    + metric("Energy", fixed(drive.energy_used_kwh, 2), "kWh", card.energyMethod || "recorded")
    + metric("Efficiency", finite(drive.wh_per_km) == null ? "withheld" : fixed(drive.wh_per_km, 0), finite(drive.wh_per_km) == null ? "" : "Wh/km", "calculated")
    + metric("Top speed", fixed(drive.top_speed_kmh, 0), "km/h", "calculated")
    + "</div>" + actions
    + '<div class="split"><div class="panel"><h4>Route · relative metres</h4><div id="route-plot" class="route"></div><p class="sub" id="track-note">Checking the published track…</p></div>'
    + '<div class="panel"><h4>Energy</h4>'
    + '<p class="sub">Regen ' + esc(fixed(drive.regen_kwh, 2)) + " kWh · friction " + esc(fixed(drive.friction_kwh, 2)) + " kWh " + chip("calculated") + "</p>"
    + lossHTML
    + (lossHTML ? '<p class="sub">Loss split ' + chip("calculated") + "</p>" : "")
    + "</div></div>"
    + '<div class="panel"><h4>Speed and power</h4><div id="time-plot" class="chart"></div>'
    + '<div class="legend">' + chip(columnKind(detail, "v_dash_ms")) + "<span class=\"chip\">speed</span>" + chip(columnKind(detail, "p_wheel_w")) + "<span class=\"chip\">power</span></div></div>"
    + (notes ? '<ul class="notes">' + notes + "</ul>" : "")
    + (momentBtns ? '<div class="moments">' + momentBtns + "</div>" : "")
    + "</div>";
}

function chargeDetail(card) {
  const session = card.session || {};
  const row = card.row || {};
  const samples = Array.isArray(session.samples) ? session.samples : [];
  const gated = samples.filter((s) => s && s.gate_accepted === false).length;
  const reasons = [...new Set(samples.map((s) => s && s.reason).filter(Boolean))];
  const notes = (Array.isArray(row.notes) ? row.notes : []).slice(0, 3).map((n) => "<li>" + esc(n) + "</li>").join("");
  return '<div class="detail"><div class="metrics">'
    + metric("Added", fixed(row.energy_added_kwh != null ? row.energy_added_kwh : session.energy_added_kwh, 2), "kWh", card.energyMethod || "recorded")
    + metric("Peak", fixed(row.peak_kw != null ? row.peak_kw : session.peak_kw, 1), "kW", "telemetry")
    + metric("Average", fixed(row.avg_kw != null ? row.avg_kw : session.avg_kw_raw, 1), "kW", "calculated")
    + metric("Clean avg", fixed(row.avg_kw_clean != null ? row.avg_kw_clean : session.avg_kw_clean, 1), "kW", "calculated")
    + '</div><div class="panel"><h4>State of charge and power</h4><div id="charge-plot" class="chart"></div>'
    + '<div class="legend">' + chip("telemetry") + "<span class=\"chip\">soc</span>" + chip("telemetry") + "<span class=\"chip\">power</span></div>"
    + (gated ? '<p class="sub">' + gated + " of " + samples.length + " samples were gated" + (reasons.length ? " (" + esc(reasons.join(", ")) + ")" : "") + ".</p>" : "")
    + "</div>"
    + (notes ? '<ul class="notes">' + notes + "</ul>" : '<p class="sub">' + esc(row.summary || card.summary || "") + "</p>")
    + '<div class="actions"><button type="button" data-go="' + esc(hashFor(["why", "lfp-top-balance"])) + '">Why the top of the charge?</button></div></div>';
}

function parkDetail(card) {
  const f = card.fields || {};
  const drain = finite(f.energy_drain_kwh);
  return '<div class="detail"><div class="metrics">'
    + metric("Duration", durMin(f.duration_min), "", "recorded")
    + metric("Charge", fixed(f.start_soc, 0) + "–" + (finite(f.end_soc) == null ? "…" : fixed(f.end_soc, 0)), "%", "telemetry")
    + metric("Drain", drain == null ? "—" : fixed(drain, 2), drain == null ? "" : "kWh", "recorded")
    + metric("Per day", finite(f.phantom_drain_kwh_per_day) == null ? "—" : fixed(f.phantom_drain_kwh_per_day, 2), finite(f.phantom_drain_kwh_per_day) == null ? "" : "kWh", "calculated")
    + "</div><p class=\"sub\">" + (f.included_charging ? "A charge sits inside this park." : "No charge inside this park.") + (card.open ? " Still open." : "") + "</p></div>";
}

function spineHTML(route, sel) {
  const cards = model.cards.filter((c) => sel.filter === "all" || c.kind === sel.filter);
  if (!cards.length) return '<p class="empty">Nothing in this slice of the log.</p>';
  return '<div class="spine">' + cards.map((c) => cardHTML(c, route, sel.parent)).join("") + "</div>";
}

function domainOf(points, fallback) {
  if (!points.length) return { t0: 0, t1: fallback || 1 };
  let t0 = points[0].t;
  let t1 = points[0].t;
  points.forEach((p) => { t0 = Math.min(t0, p.t); t1 = Math.max(t1, p.t); });
  if (t1 <= t0) t1 = t0 + 1;
  return { t0, t1 };
}

function mountDriveCharts(card) {
  const bag = model.byAlias[card.alias];
  if (!bag || !bag.detail) return;
  const samples = bag.detail.samples || [];
  const speed = pointsOf(samples, "t_s", "v_dash_ms", (v) => v * 3.6);
  const power = pointsOf(samples, "t_s", "p_wheel_w", (v) => v / 1000);
  const routePts = samples.map((s) => ({ t: finite(s.t_s), x: finite(s.x_m), y: finite(s.y_m) })).filter((p) => p.t != null && p.x != null && p.y != null);
  const domain = domainOf(speed.length ? speed : power, (finite((bag.detail.drive || {}).duration_min) || 1) * 60);
  const key = card.alias;
  if (ui.cursor[key] == null) {
    const peak = power.reduce((b, p) => (!b || p.v > b.v ? p : b), null);
    ui.cursor[key] = peak ? peak.t : (domain.t0 + domain.t1) / 2;
  }
  const route = mountRoute(document.getElementById("route-plot"), routePts, ui.cursor[key]);
  const host = document.getElementById("time-plot");
  if (!host) return;
  mountTime(host, {
    domain, cursorT: ui.cursor[key], zero: true, label: "Time along the drive",
    series: [
      { points: speed, color: "#0f6e56", axis: "l", width: 3 },
      { points: power, color: "#c4552a", axis: "r", width: 3 },
    ],
    describe(t) {
      const sp = nearestPoint(speed, t);
      const pw = nearestPoint(power, t);
      return {
        value: (sp ? sp.point.v.toFixed(0) + " km/h" : "—") + " · " + (pw ? pw.point.v.toFixed(1) + " kW" : "—"),
        note: "T+" + mmss(t) + " · nearest sample · " + columnKind(bag.detail, "v_dash_ms"),
      };
    },
    onCursor(t) { ui.cursor[key] = t; route.setCursor(t); },
  });
}

function mountChargeChart(card) {
  const samples = (card.session && card.session.samples) || [];
  const soc = pointsOf(samples, "t_min", "soc_pct");
  const power = pointsOf(samples, "t_min", "power_kw");
  const host = document.getElementById("charge-plot");
  if (!host) return;
  const domain = domainOf(soc.length ? soc : power, 1);
  const key = "c:" + card.alias;
  if (ui.cursor[key] == null) ui.cursor[key] = domain.t1;
  mountTime(host, {
    domain, cursorT: ui.cursor[key], label: "Time along the charge",
    series: [
      { points: soc, color: "#0f6e56", axis: "l", width: 3 },
      { points: power, color: "#a16207", axis: "r", width: 3 },
    ],
    describe(t) {
      const s = nearestPoint(soc, t);
      const p = nearestPoint(power, t);
      return {
        value: (s ? s.point.v.toFixed(1) + "%" : "—") + " · " + (p ? p.point.v.toFixed(1) + " kW" : "—"),
        note: Math.round(t) + " min · nearest sample · telemetry",
      };
    },
    onCursor(t) { ui.cursor[key] = t; },
  });
}

function signalBundle(alias, signal) {
  const bag = model.byAlias[alias];
  if (!bag || !bag.detail) return null;
  const detail = bag.detail;
  const drive = detail.drive || {};
  const samples = detail.samples || [];
  const speed = pointsOf(samples, "t_s", "v_dash_ms", (v) => v * 3.6);
  const power = pointsOf(samples, "t_s", "p_wheel_w", (v) => v / 1000);
  const t0 = finite(drive.started_ts);
  const t1 = finite(drive.ended_ts);
  const voltage = model.volts.filter((s) => t0 != null && t1 != null && s.ts >= t0 && s.ts <= t1).map((s) => ({ t: s.ts - t0, v: s.value_num }));
  const sig = (name) => (detail.signals || []).find((s) => s.id === name);
  const fromSig = (name) => {
    const s = sig(name);
    if (!s) return [];
    return (s.samples || []).map((p) => ({ t: finite(p.t_s), v: finite(p.v) })).filter((p) => p.t != null && p.v != null);
  };
  const catalog = [];
  if (power.length) catalog.push({ id: "power", label: "Power", short: "Power", method: columnKind(detail, "p_wheel_w"), unit: "kW", points: power });
  if (speed.length) catalog.push({ id: "speed", label: "Speed", short: "Speed", method: columnKind(detail, "v_dash_ms"), unit: "km/h", points: speed });
  if (voltage.length) catalog.push({ id: "PackVoltage", label: "Pack voltage", short: "Volts", method: "telemetry", unit: "V", points: voltage, dots: true });
  const soc = fromSig("soc_pct");
  if (soc.length) catalog.push({ id: "soc_pct", label: "State of charge", short: "Charge", method: (sig("soc_pct") || {}).kind || "telemetry", unit: "%", points: soc });
  const wind = fromSig("headwind_kmh");
  if (wind.length) catalog.push({ id: "headwind_kmh", label: "Headwind", short: "Wind", method: (sig("headwind_kmh") || {}).kind || "inferred", unit: "km/h", points: wind, dots: true });
  const events = (drive.events || []).filter((e) => e && e.published !== false && finite(e.t_s) != null);
  if (events.length) catalog.push({ id: "brake", label: "Hard brake", method: "calculated", unit: "m/s²", points: speed, events });
  const chosen = catalog.find((c) => c.id === signal) || catalog.find((c) => c.id === "PackVoltage") || catalog[0];
  const domain = domainOf(speed.length ? speed : (chosen ? chosen.points : []), (finite(drive.duration_min) || 1) * 60);
  return { drive, detail, speed, power, catalog, chosen, domain, events };
}

function signalHTML(card) {
  const bundle = signalBundle(card.alias, card.signal);
  if (!bundle || !bundle.chosen) {
    return '<button type="button" class="back" data-go="' + esc(hashFor(["drive", card.alias])) + '">Back to the drive</button><p class="sub">No samples for this signal.</p>';
  }
  const c = bundle.chosen;
  const switches = bundle.catalog.map((item) => '<button type="button" data-go="' + esc(hashFor(["moment", card.alias, item.id])) + '"' + (item.id === c.id ? ' class="on"' : "") + ">" + esc(item.short || item.label) + "</button>").join("");
  const why = c.id === "PackVoltage" ? "hv-contactor-precharge"
    : c.id === "headwind_kmh" ? "pitot-aero-heater-bias"
    : c.id === "soc_pct" ? "lfp-top-balance"
    : c.id === "brake" ? "cold-regen-thermal"
    : "pitot-aero-heater-bias";
  return '<button type="button" class="back" data-go="' + esc(hashFor(["drive", card.alias])) + '">Back to the drive</button>'
    + '<p class="kicker">' + esc(c.method) + "</p>"
    + "<h2>" + esc(c.label) + "</h2>"
    + '<p class="sub">' + esc(bundle.drive.summary || "Scrub the drive. The readout is the nearest published sample, not a fit.") + "</p>"
    + '<div class="sig-switch">' + switches + "</div>"
    + '<div id="sig-chart" class="chart"></div>'
    + '<p class="sub">Lines join samples. Dots are the measurements. ' + chip(c.method) + "</p>"
    + '<div class="actions"><button type="button" data-go="' + esc(hashFor(["why", why])) + '">Why?</button>'
    + '<a href="/replay?trip=' + encodeURIComponent(card.alias) + '">3D Ride Replay</a></div>';
}

function mountSignal(card) {
  const bundle = signalBundle(card.alias, card.signal);
  const host = document.getElementById("sig-chart");
  if (!bundle || !bundle.chosen || !host) return;
  const c = bundle.chosen;
  const key = card.alias + ":" + c.id;
  if (ui.cursor[key] == null) {
    if (c.id === "brake" && bundle.events.length) ui.cursor[key] = finite(bundle.events[0].t_s);
    else if (c.id === "PackVoltage") {
      const low = c.points.reduce((b, p) => (!b || p.v < b.v ? p : b), null);
      ui.cursor[key] = low ? low.t : bundle.domain.t0;
    } else if (c.id === "power") {
      const peak = c.points.reduce((b, p) => (!b || p.v > b.v ? p : b), null);
      ui.cursor[key] = peak ? peak.t : bundle.domain.t0;
    } else ui.cursor[key] = (bundle.domain.t0 + bundle.domain.t1) / 2;
  }
  const series = [];
  if (c.id !== "speed" && bundle.speed.length) series.push({ points: bundle.speed, color: "rgba(15,110,86,.35)", axis: "l", width: 2 });
  series.push({ points: c.points, color: "#9a3412", axis: c.id === "speed" ? "l" : "r", width: 3, dots: !!c.dots || c.points.length < 8 });
  mountTime(host, {
    domain: bundle.domain, cursorT: ui.cursor[key], label: c.label,
    series,
    describe(t) {
      const hit = nearestPoint(c.id === "brake" ? bundle.speed : c.points, t);
      const ev = c.id === "brake" ? bundle.events.slice().sort((a, b) => Math.abs(a.t_s - t) - Math.abs(b.t_s - t))[0] : null;
      if (c.id === "brake" && ev) {
        return { value: fixed(ev.decel_mps2, 2) + " m/s²", note: "T+" + mmss(ev.t_s) + " · from " + fixed(ev.speed_kmh, 0) + " km/h · calculated" };
      }
      const dt = hit ? Math.abs(hit.dt) : null;
      return {
        value: hit ? (hit.point.v.toFixed(c.unit === "km/h" ? 0 : 1) + " " + c.unit) : "—",
        note: "T+" + mmss(t) + (dt == null ? "" : " · sample " + (dt < 0.5 ? "at the cursor" : Math.round(dt) + " s away")) + " · " + c.method,
      };
    },
    onCursor(t) { ui.cursor[key] = t; },
  });
}

function filters(route, sel) {
  const chipOn = route.name === "moment" ? "moment" : (sel.filter === "all" ? "all" : sel.filter);
  document.querySelectorAll("#filters a").forEach((a) => {
    const on = a.getAttribute("data-filter") === chipOn;
    a.classList.toggle("on", on);
    if (on) a.setAttribute("aria-current", "page");
    else a.removeAttribute("aria-current");
  });
}

function footer() {
  const bits = ["Read only", "No commands are sent to the car"];
  if (model.criticalCount > 0) bits.push(model.criticalCount + " critical segments in the log");
  return '<p class="foot">' + bits.map((b) => esc(b)).join(" · ") + "</p>";
}

async function fillSheet(route, sel) {
  const sheet = document.getElementById("sheet");
  const name = route.name;
  if (name !== "moment" && name !== "why" && name !== "dashcam") {
    sheet.hidden = true;
    sheet.innerHTML = "";
    document.body.classList.remove("sheet-on");
    return;
  }
  document.body.classList.add("sheet-on");
  sheet.hidden = false;
  if (name === "moment" && sel.open) {
    sheet.innerHTML = signalHTML(sel.open);
    mountSignal(sel.open);
    return;
  }
  if (name === "dashcam") {
    sheet.innerHTML = dashcamHTML();
    bindDashcam(sheet);
    return;
  }
  sheet.innerHTML = '<p class="sub">Opening the explainer…</p>';
  try {
    const data = await loadWiki();
    sheet.innerHTML = route.a ? whyArticle(data, route.a, model.snap) : whyIndex(data);
  } catch (e) {
    sheet.innerHTML = '<button type="button" class="back" data-go="#/">Back</button><p class="err">' + esc(e.message || e) + "</p>";
  }
}

async function render() {
  const gen = ++renderGen;
  const route = parseHash(location.hash);
  const app = document.getElementById("app");
  document.body.dataset.view = viewName(route);
  if (!model || model.error) {
    app.innerHTML = '<p class="empty">The car feed did not load. ' + esc(model && model.error ? model.error : "") + "</p>";
    document.body.dataset.ready = "1";
    return;
  }
  const sel = selection(route);
  filters(route, sel);
  const pill = document.getElementById("live-pill");
  if (pill && !pill.classList.contains("on")) {
    pill.classList.add("on");
    pill.querySelector("b").textContent = model.synthetic ? "Replay" : "Live";
  }
  app.innerHTML = banner() + nowHTML(sel.zoomed && route.name !== "overview") + spineHTML(route, sel) + footer();
  if (sel.parent && sel.parent.kind === "drive") mountDriveCharts(sel.parent);
  if (sel.parent && sel.parent.kind === "charge") mountChargeChart(sel.parent);
  await fillSheet(route, sel);
  if (gen !== renderGen) return;
  if (sel.parent && sel.parent.kind === "drive") {
    const note = document.getElementById("track-note");
    if (note) {
      try { note.textContent = await trackNote(sel.parent.alias); }
      catch (e) { note.textContent = ""; }
    }
  }
  if (gen !== renderGen) return;
  const open = document.querySelector(".card.open");
  if (open && route.name !== "overview" && route.name !== "moment") open.scrollIntoView({ block: "start" });
  document.body.dataset.ready = "1";
}

document.addEventListener("click", (e) => {
  const el = e.target.closest("[data-go]");
  if (!el) return;
  const href = el.getAttribute("href") || "";
  if (href.startsWith("/replay") || href.startsWith("/dashcam")) return;
  e.preventDefault();
  const go = el.getAttribute("data-go");
  if (!go) return;
  if (location.hash === go) render();
  else location.hash = go;
});

document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  const route = parseHash(location.hash);
  if (route.name === "overview" || route.name === "") return;
  if (route.name === "moment" && route.a) location.hash = hashFor(["drive", route.a]);
  else if (route.name === "why" && route.a) location.hash = "#/why";
  else location.hash = "#/";
});

window.addEventListener("hashchange", () => { render(); });

async function boot() {
  if (!location.hash) history.replaceState(null, "", location.pathname + "#/");
  model = await loadModel();
  await render();
  if (model && !model.error && !stream) {
    stream = openStream((live) => {
      applyLive(model, live);
      paintLive();
    }, (mode) => {
      const pill = document.getElementById("live-pill");
      if (!pill) return;
      pill.classList.add("on");
      pill.querySelector("b").textContent = mode === "replay" ? "Replay" : (mode || "Live");
    });
  }
}

boot();
