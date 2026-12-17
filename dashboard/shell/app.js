import { getJson, fmt, clock, when, el, num, nearest } from "./api.js";
import { mountSplit, mountRoute } from "./charts.js";
import { GATE, VERDICT, WHY } from "./explain.js";

const S = {
  snap: null,
  car: null,
  list: [],
  sessions: [],
  errors: [],
  detail: null,
  detailKey: "",
  cursor: null,
  viewKey: "",
  charts: [],
  fill: null,
  pal: [],
  palIdx: 0,
};

const SIG = {
  soc_pct: "State of charge",
  pack_voltage: "Pack voltage",
  headwind_kmh: "Headwind",
  pack_min_c: "Pack minimum",
  pack_max_c: "Pack maximum",
  inside_c: "Cabin",
  outside_c: "Outside",
  pedal_pct: "Pedal",
  heading_deg: "Heading",
};

let stage = null;
let sceneGen = 0;
let stream = null;

function drives() {
  return S.list.filter((row) => row.kind === "drive").slice().sort((a, b) => b.started_ts - a.started_ts);
}

function latestDrive() {
  return drives()[0] || null;
}

function driveByTs(ts) {
  return drives().find((row) => String(row.started_ts) === String(ts)) || null;
}

function sessions() {
  return S.sessions.slice().sort((a, b) => (b.started_ts || 0) - (a.started_ts || 0));
}

function sessionByTs(ts) {
  if (ts == null) return sessions()[0] || null;
  return sessions().find((row) => String(row.started_ts) === String(ts)) || null;
}

function view() {
  const parts = location.hash.replace(/^#/, "").split("/").filter(Boolean).map(decodeURIComponent);
  const why = parts[parts.length - 1] === "why";
  const p = why ? parts.slice(0, -1) : parts.slice();
  if (!p.length) return { name: "overview", why };
  if (p[0] === "d") {
    if (!p[1]) return { name: "drive", card: "drive", missing: true, why };
    let focus = null;
    let pinT = null;
    if (p[2] === "m") {
      focus = { kind: "moment" };
      if (p[3] != null && p[3] !== "") pinT = Number(p[3]);
    } else if (p[2] === "s" && p[3]) focus = { kind: "signal", id: p[3] };
    return {
      name: focus ? "moment" : "drive",
      card: "drive",
      ts: p[1],
      focus,
      pinT: Number.isFinite(pinT) ? pinT : null,
      why,
    };
  }
  if (p[0] === "charges" || p[0] === "c") return { name: "charges", card: "charge", ts: p[1] || null, why };
  if (p[0] === "car") return { name: "car", card: "car", why };
  if (p[0] === "battery") return { name: "battery", card: "battery", why };
  if (p[0] === "efficiency") return { name: "efficiency", card: "efficiency", why };
  if (p[0] === "dashcam") return { name: "dashcam", card: "dashcam", why };
  return { name: "overview", why };
}

function go(hash) {
  const next = hash ? "#" + hash : "";
  if ((location.hash || "") === next || (!hash && (location.hash === "" || location.hash === "#"))) {
    paint();
    return;
  }
  location.hash = next;
}

function back() {
  const v = view();
  if (v.why) {
    go(location.hash.replace(/^#/, "").replace(/\/why$/, ""));
    return;
  }
  if (v.focus && v.ts) {
    go("d/" + v.ts);
    return;
  }
  go("");
}

function live() {
  return (S.snap && S.snap.live) || {};
}

function health() {
  return (S.snap && S.snap.lfp_health) || {};
}

function maskedVin(value) {
  return typeof value === "string" && /^\*{13}[A-Za-z0-9]{0,4}$/.test(value) ? value : "";
}

function tag(text, cls) {
  return el("span", { class: "tag" + (cls ? " " + cls : "") }, text);
}

function kindClass(kind) {
  if (kind === "telemetry" || kind === "measured") return "meas";
  if (kind === "inferred") return "inf";
  if (kind === "synthetic") return "syn";
  if (kind === "rejected") return "bad";
  return "";
}

function whyBlock(id, open) {
  const item = WHY[id];
  if (!item) return null;
  const box = el("details", { class: "why" });
  if (open) box.open = true;
  box.append(el("summary", {}, item.title));
  box.append(el("p", {}, item.body));
  if (item.wiki) {
    const p = el("p", {}, "Wiki · ");
    p.append(el("a", { href: "/wiki#" + item.wiki }, item.wikiTitle));
    box.append(p);
  }
  return box;
}

function cardButton(kicker, number, unit, line, hash) {
  const button = el("button", { type: "button", class: "card" });
  button.append(el("span", { class: "kicker" }, kicker));
  const numEl = el("p", { class: "num" });
  numEl.append(number);
  if (unit) numEl.append(el("small", {}, unit));
  button.append(numEl);
  button.append(el("p", { class: "sub" }, line));
  button.append(el("span", { class: "zoom", "aria-hidden": "true" }, "↗"));
  button.addEventListener("click", () => go(hash));
  return button;
}

function carBits() {
  const car = S.car || {};
  const soc = num(car.soc_pct) ? fmt(car.soc_pct, 1) : "—";
  const bits = [car.state_label || car.phase || "No state"];
  if (num(car.range_km)) bits.push(fmt(car.range_km, 1) + " km");
  return { soc, line: bits.join(" · ") };
}

function driveBits(row) {
  if (!row) return { num: "—", unit: "", line: "No drive yet" };
  return {
    num: num(row.distance_km) ? fmt(row.distance_km, 1) : "—",
    unit: "km",
    line: [num(row.wh_per_km) ? fmt(row.wh_per_km, 1) + " Wh/km" : "Wh/km withheld", num(row.duration_min) ? fmt(row.duration_min, 1) + " min" : ""].filter(Boolean).join(" · "),
  };
}

function chargeBits(row) {
  if (!row) return { num: "—", unit: "", line: "No charge yet" };
  const soc = num(row.start_soc) && num(row.end_soc) ? fmt(row.start_soc, 1) + "% to " + fmt(row.end_soc, 1) + "%" : "Charge";
  return {
    num: num(row.energy_added_kwh) ? fmt(row.energy_added_kwh, 1) : "—",
    unit: num(row.energy_added_kwh) ? "kWh" : "",
    line: [soc, row.charger_kind || ""].filter(Boolean).join(" · "),
  };
}

function spreadRows() {
  return ((health().brick_spread) || []).filter((row) => row.gate_ok && num(row.spread_mv)).slice().sort((a, b) => a.ts - b.ts);
}

function batteryBits() {
  const rows = spreadRows();
  const last = rows[rows.length - 1];
  const base = health().baseline;
  const line = [];
  if (last) line.push("latest gate-ok " + fmt(last.spread_mv, 2) + " mV");
  if (base && num(base.spread_mv)) line.push("baseline " + fmt(base.spread_mv, 1) + " mV");
  return {
    num: last ? fmt(last.spread_mv, 2) : base && num(base.spread_mv) ? fmt(base.spread_mv, 2) : "—",
    unit: "mV",
    line: line.join(" · ") || "No cell-spread samples",
  };
}

function efficiencyBits() {
  const row = latestDrive();
  if (!row) return { num: "—", unit: "", line: "No drive yet" };
  const verdict = VERDICT[row.baseline && row.baseline.verdict] || "";
  return {
    num: num(row.wh_per_km) ? fmt(row.wh_per_km, 1) : "—",
    unit: num(row.wh_per_km) ? "Wh/km" : "",
    line: ["last drive", verdict].filter(Boolean).join(" · "),
  };
}

function renderOverview() {
  const car = carBits();
  const drive = driveBits(latestDrive());
  const charge = chargeBits(sessionByTs(null));
  const bat = batteryBits();
  const eff = efficiencyBits();
  const last = latestDrive();
  const stage = document.getElementById("stage");
  stage.replaceChildren(
    cardButton("Car now", car.soc, "%", car.line, "car"),
    cardButton("Last drive", drive.num, drive.unit, drive.line, last ? "d/" + last.started_ts : "d"),
    cardButton("Charging", charge.num, charge.unit, charge.line, "charges"),
    cardButton("Battery", bat.num, bat.unit, bat.line, "battery"),
    cardButton("Efficiency", eff.num, eff.unit, eff.line, "efficiency"),
    cardButton("Dashcam", "Local", "", "Parser runs in this browser", "dashcam"),
  );
  stage.className = "canvas";
}

function rail(active) {
  const nav = el("nav", { class: "rail", "aria-label": "Cards" });
  const items = [
    ["", "Overview", "All six cards"],
    ["car", "Car now", carBits().line],
    [latestDrive() ? "d/" + latestDrive().started_ts : "d", "Last drive", driveBits(latestDrive()).line],
    ["charges", "Charging", chargeBits(sessionByTs(null)).line],
    ["battery", "Battery", batteryBits().line],
    ["efficiency", "Efficiency", efficiencyBits().line],
    ["dashcam", "Dashcam", "On this device"],
  ];
  const currentHash = active === "car" ? "car" : active === "charge" ? "charges" : active === "battery" ? "battery" : active === "efficiency" ? "efficiency" : active === "dashcam" ? "dashcam" : active === "drive" ? (latestDrive() ? "d/" + latestDrive().started_ts : "d") : "";
  for (const [hash, title, hint] of items) {
    const button = el("button", { type: "button" });
    if (hash === currentHash && active) button.setAttribute("aria-current", "true");
    if (!active && hash === "") button.setAttribute("aria-current", "true");
    button.append(el("b", {}, title), el("span", {}, hint));
    button.addEventListener("click", () => go(hash));
    nav.append(button);
  }
  return nav;
}

function sheetWrap(active, node) {
  const stage = document.getElementById("stage");
  stage.className = "canvas open";
  stage.replaceChildren(rail(active), node);
}

function stat(value, label, field) {
  const box = el("div", { class: "stat" });
  const b = el("b", field ? { "data-field": field } : {}, value);
  box.append(b, el("span", {}, label));
  return box;
}

function choices(buttons) {
  const row = el("div", { class: "choices" });
  for (const item of buttons) {
    const button = el("button", { type: "button", class: "choice" + (item.on ? " on" : "") }, item.label);
    button.addEventListener("click", () => go(item.hash));
    row.append(button);
  }
  return row;
}

function slowing(samples) {
  let best = null;
  for (let i = 1; i < samples.length; i++) {
    const a = samples[i - 1];
    const b = samples[i];
    const dt = b.t_s - a.t_s;
    if (!(dt > 0) || dt > 15 || !num(a.v_dash_ms) || !num(b.v_dash_ms)) continue;
    const decel = (b.v_dash_ms - a.v_dash_ms) / dt;
    if (!best || decel < best.decel) best = { decel, t: b.t_s, dt, from: a.v_dash_ms, to: b.v_dash_ms };
  }
  return best;
}

function stepAt(samples, t) {
  let index = 0;
  let gap = Infinity;
  for (let i = 0; i < samples.length; i++) {
    const d = Math.abs(samples[i].t_s - t);
    if (d < gap) {
      gap = d;
      index = i;
    }
  }
  if (index <= 0) return null;
  const a = samples[index - 1];
  const b = samples[index];
  const dt = b.t_s - a.t_s;
  if (!(dt > 0) || dt > 15 || !num(a.v_dash_ms) || !num(b.v_dash_ms)) return null;
  return { decel: (b.v_dash_ms - a.v_dash_ms) / dt, dt, t: b.t_s, from: a.v_dash_ms, to: b.v_dash_ms };
}

function packSeries(drive) {
  const all = (((S.snap || {}).gate_samples || {}).samples || []).filter((row) => row.signal === "PackVoltage" && num(row.value_num));
  const inside = [];
  let outside = 0;
  for (const row of all) {
    if (row.ts >= drive.started_ts && row.ts <= drive.ended_ts) {
      inside.push({
        t: row.ts - drive.started_ts,
        v: row.value_num,
        hollow: row.accepted !== true,
        accepted: row.accepted === true,
        reason: row.reason || null,
      });
    } else outside += 1;
  }
  inside.sort((a, b) => a.t - b.t);
  return { inside, outside, total: all.length };
}

function signalSeries(detail, id) {
  const found = (detail.signals || []).find((row) => row.id === id);
  if (!found) return null;
  return {
    meta: found,
    points: (found.samples || []).filter((row) => num(row.t_s) && num(row.v)).map((row) => ({ t: row.t_s, v: row.v })),
  };
}

function columnLine(columns) {
  if (!columns) return "";
  const names = {
    t_s: "time",
    v_dash_ms: "dash speed",
    p_wheel_w: "wheel power",
    x_m: "east",
    y_m: "north",
    z_m: "height",
    brake: "brake",
    regen: "regen flag",
    heading_rad: "heading",
    grade_pct: "grade",
    steering_deg: "steering",
    blinker_on_left: "left blinker",
    blinker_on_right: "right blinker",
  };
  const say = (arr) => (arr || []).map((key) => names[key] || key).join(", ");
  return "Calculated: " + say(columns.calculated) + ". Inferred: " + say(columns.inferred) + ".";
}

function traceCaption(doc) {
  const bits = ["north up", "east →"];
  if (doc.coordinates) bits.push(String(doc.coordinates).replace(/_/g, " "));
  if (doc.ends_stripped && num(doc.strip_m)) bits.push("first and last " + fmt(doc.strip_m, 0) + " m removed");
  if (doc.thinned) bits.push("thinned");
  return bits.join(" · ");
}

function hookChart(chart) {
  if (chart) S.charts.push(chart);
}

function onPick(t) {
  S.cursor = t;
  syncCursor();
}

function syncCursor() {
  for (const chart of S.charts) chart.setCursor(S.cursor);
  const host = document.getElementById("readout");
  if (host && S.fill) host.replaceChildren(S.fill(S.cursor));
}

function defaultCursor(v) {
  if (v.name === "charges") {
    const session = sessionByTs(v.ts);
    const samples = (session && session.samples) || [];
    let best = null;
    for (const sample of samples) {
      if (!num(sample.power_kw) || !num(sample.t_min)) continue;
      if (!best || sample.power_kw > best.power_kw) best = sample;
    }
    return best ? best.t_min : 0;
  }
  if (v.name === "battery") {
    const rows = spreadRows();
    if (!rows.length) return 0;
    return rows[rows.length - 1].ts - rows[0].ts;
  }
  const detail = S.detail;
  const samples = (detail && detail.samples) || [];
  if (v.focus && v.focus.kind === "signal" && v.focus.id === "pack_voltage" && detail && detail.drive) {
    const series = packSeries(detail.drive).inside;
    if (series.length) return series[Math.floor(series.length / 2)].t;
  }
  if (v.focus && v.focus.kind === "signal" && detail) {
    const series = signalSeries(detail, v.focus.id);
    if (series && series.points.length) return series.points[Math.floor(series.points.length / 2)].t;
  }
  const published = ((detail && detail.drive && detail.drive.events) || []).filter((row) => row.kind === "hard_brake" && row.published);
  if (published.length) {
    let worst = published[0];
    for (const row of published) if (num(row.decel_mps2) && row.decel_mps2 < worst.decel_mps2) worst = row;
    return worst.t_s;
  }
  const slow = slowing(samples);
  if (slow) return slow.t;
  return samples.length ? samples[Math.floor(samples.length / 2)].t_s : 0;
}

function driveReadout(detail, hero) {
  return (t) => {
    const samples = detail.samples || [];
    const hit = nearest(samples, t, (row) => row.t_s);
    const sample = hit && hit.row;
    const box = el("div");
    const published = ((detail.drive && detail.drive.events) || []).filter((row) => row.kind === "hard_brake" && row.published && Math.abs(row.t_s - t) < 1);
    if (published.length) {
      box.append(el("p", { class: hero ? "big" : "" }, fmt(published[0].decel_mps2, 2) + " m/s²"));
      box.append(el("p", {}, "Published hard brake · from " + fmt(published[0].speed_kmh, 1) + " km/h"));
    } else {
      const step = stepAt(samples, t);
      if (step && hero) {
        box.append(el("p", { class: "big" }, fmt(step.decel, 2) + " m/s²"));
        box.append(el("p", {}, "Calculated from dash speed over " + fmt(step.dt, 1) + " s · not a published hard brake"));
      }
    }
    if (sample) {
      const speed = num(sample.v_dash_ms) ? fmt(sample.v_dash_ms * 3.6, 1) + " km/h" : "—";
      const power = num(sample.p_wheel_w) ? fmt(sample.p_wheel_w / 1000, 1) + " kW" : "—";
      box.append(el("p", {}, clock(sample.t_s) + " into the drive"));
      box.append(el("p", {}, "Dash speed " + speed + " · calculated"));
      box.append(el("p", {}, "Wheel power " + power + " · calculated"));
    }
    const soc = signalSeries(detail, "soc_pct");
    if (soc) {
      const near = nearest(soc.points, t, (row) => row.t);
      if (near && near.gap <= 30) box.append(el("p", {}, "State of charge " + fmt(near.row.v, 1) + "% · telemetry · " + fmt(near.gap, 0) + " s from cursor"));
      else box.append(el("p", {}, "No state-of-charge sample within 30 s of the cursor"));
    }
    if (detail.drive) {
      const pack = packSeries(detail.drive);
      const near = nearest(pack.inside, t, (row) => row.t);
      if (near && near.gap <= 30) {
        const reason = near.row.reason ? " · " + (GATE[near.row.reason] || near.row.reason) : "";
        box.append(el("p", {}, "Pack voltage " + fmt(near.row.v, 1) + " V · " + (near.row.accepted ? "accepted" : "rejected") + reason));
      } else if (!pack.inside.length) box.append(el("p", {}, "No PackVoltage sample inside this drive" + (pack.total ? " · " + pack.total + " elsewhere in the gate log" : "")));
    }
    return box;
  };
}

function renderDrive(v) {
  const doc = S.detail;
  const sheet = el("article", { class: "sheet" });
  if (!doc || !doc.drive) {
    sheet.append(el("h1", {}, "Drive"), el("p", { class: "empty" }, S.detailError || "That drive is not in this replay."));
    sheetWrap("drive", sheet);
    return;
  }
  const drive = doc.drive;
  const head = el("div", { class: "head" });
  const title = el("div");
  const leaf = v.focus && v.focus.kind === "signal" ? (SIG[v.focus.id] || v.focus.id) : v.focus ? "Strongest slowing" : when(drive.started_at);
  title.append(el("div", { class: "kicker" }, v.focus ? "Drive · " + when(drive.started_at) : "Drive"));
  title.append(el("h1", {}, leaf));
  head.append(title);
  const tags = el("div", { class: "tags" });
  if (drive.synthetic) tags.append(tag("synthetic", "syn"));
  if (drive.energy_source) tags.append(tag(String(drive.energy_source)));
  else tags.append(tag("source unlabeled"));
  if (drive.grade) tags.append(tag("grade " + drive.grade, kindClass(drive.grade)));
  if (drive.blinkers) tags.append(tag("blinkers " + drive.blinkers, kindClass(drive.blinkers)));
  head.append(tags);
  sheet.append(head);
  const chips = drives().map((row) => ({
    label: when(row.started_at) + " · " + fmt(row.distance_km, 1) + " km",
    hash: "d/" + row.started_ts + (v.focus ? (v.focus.kind === "signal" ? "/s/" + encodeURIComponent(v.focus.id) : "/m") : ""),
    on: String(row.started_ts) === String(drive.started_ts),
  }));
  sheet.append(choices(chips));
  const stats = el("div", { class: "stats" });
  stats.append(stat(fmt(drive.distance_km, 2) + " km", "distance"));
  stats.append(stat(fmt(drive.duration_min, 1) + " min", "duration"));
  stats.append(stat(num(drive.wh_per_km) ? fmt(drive.wh_per_km, 1) : "—", num(drive.wh_per_km) ? "Wh/km" : "Wh/km withheld"));
  stats.append(stat(num(drive.energy_used_kwh) ? fmt(drive.energy_used_kwh, 3) : "—", "kWh · " + (drive.energy_source || "source unlabeled")));
  sheet.append(stats);
  if (drive.summary) sheet.append(el("p", { class: "sub" }, drive.summary));
  const published = (drive.events || []).filter((row) => row.kind === "hard_brake" && row.published);
  const heldBack = (drive.events || []).filter((row) => row.kind === "hard_brake" && !row.published);
  const note = published.length
    ? published.length + " published hard brake" + (published.length === 1 ? "" : "s") + " at or below −3.5 m/s²."
    : "No published hard brake. The server's line is −3.5 m/s².";
  sheet.append(el("p", { class: "sub" }, note + (heldBack.length ? " " + heldBack.length + " fell outside the kept trace." : "")));

  const work = el("div", { class: "work" + (v.focus ? " inspect" : "") });
  const routeCol = el("div");
  const routeHost = el("div", { class: "plot routebox" });
  routeCol.append(routeHost);
  routeCol.append(el("p", { class: "figcap" }, traceCaption(doc)));
  hookChart(mountRoute(routeHost, doc.samples || [], S.cursor, onPick));

  const inspector = el("div", { class: "inspector" });
  if (v.focus && v.focus.kind === "signal") inspector.append(signalBlock(v, doc));
  else inspector.append(speedBlock(doc, v.focus && v.focus.kind === "moment"));
  work.append(routeCol, inspector);
  sheet.append(work);

  const jumps = [
    { label: "Moment", hash: "d/" + drive.started_ts + "/m", on: v.focus && v.focus.kind === "moment" },
    { label: "State of charge", hash: "d/" + drive.started_ts + "/s/soc_pct", on: v.focus && v.focus.id === "soc_pct" },
    { label: "Pack voltage", hash: "d/" + drive.started_ts + "/s/pack_voltage", on: v.focus && v.focus.id === "pack_voltage" },
  ];
  for (const signal of doc.signals || []) {
    if (signal.id === "soc_pct") continue;
    jumps.push({
      label: SIG[signal.id] || signal.id,
      hash: "d/" + drive.started_ts + "/s/" + encodeURIComponent(signal.id),
      on: v.focus && v.focus.id === signal.id,
    });
  }
  sheet.append(choices(jumps));
  sheet.append(el("p", { class: "figcap" }, columnLine(doc.columns)));
  const alias = drive.alias || drive.id;
  sheet.append(el("a", { class: "go", href: "/replay?trip=" + encodeURIComponent(alias) }, "Open 3D Ride Replay"));
  const whyId = v.focus && v.focus.kind === "signal" ? (v.focus.id === "pack_voltage" ? "pack" : v.focus.id === "soc_pct" ? "soc" : "speed") : v.focus ? "brake" : "trace";
  sheet.append(whyBlock(whyId, v.why));
  if (Array.isArray(drive.notes) && drive.notes.length) {
    const notes = el("details", { class: "why" });
    notes.append(el("summary", {}, "Server notes"));
    for (const line of drive.notes) notes.append(el("p", {}, line));
    sheet.append(notes);
  }
  sheetWrap("drive", sheet);
}

function speedBlock(doc, moment) {
  const box = el("div");
  if (moment) box.append(el("div", { class: "kicker" }, "Moment"));
  const samples = doc.samples || [];
  const host = el("div", { class: "plot" });
  box.append(host);
  hookChart(mountSplit(host, {
    label: "Dash speed",
    unit: "km/h · calculated",
    tone: "a",
    empty: "No speed samples on this drive.",
    points: samples.filter((row) => num(row.t_s) && num(row.v_dash_ms)).map((row) => ({ t: row.t_s, v: row.v_dash_ms * 3.6 })),
  }, {
    label: "Wheel power",
    unit: "kW · calculated",
    tone: "b",
    points: samples.filter((row) => num(row.t_s) && num(row.p_wheel_w)).map((row) => ({ t: row.t_s, v: row.p_wheel_w / 1000 })),
  }, S.cursor, onPick));
  box.append(el("p", { class: "figcap" }, moment ? "Drag the cursor. It snaps to a published sample." : "Speed and power over the kept trace. Drag to scrub."));
  const readout = el("div", { class: "readout", id: "readout" });
  S.fill = driveReadout(doc, moment);
  readout.append(S.fill(S.cursor));
  box.append(readout);
  if (moment) box.append(whyBlock("speed", false));
  return box;
}

function signalBlock(v, doc) {
  const box = el("div");
  const id = v.focus.id;
  let spec = null;
  if (id === "pack_voltage") {
    const series = packSeries(doc.drive);
    spec = {
      label: "Pack voltage",
      unit: "V · gate sample",
      tone: "a",
      empty: series.total ? "No PackVoltage sample landed inside this drive. " + series.total + " sit elsewhere in the gate log." : "No PackVoltage samples in the gate log.",
      points: series.inside,
    };
    box.append(el("div", { class: "kicker" }, "Pack voltage"));
  } else {
    const series = signalSeries(doc, id);
    const meta = series && series.meta;
    spec = {
      label: SIG[id] || id,
      unit: ((meta && meta.unit) || "") + (meta ? " · " + meta.kind : ""),
      tone: "a",
      empty: "This drive has no " + (SIG[id] || id) + " series.",
      points: series ? series.points : [],
    };
    const title = el("div", { class: "head" });
    title.append(el("div", { class: "kicker" }, SIG[id] || id));
    if (meta) {
      const tags = el("div", { class: "tags" });
      tags.append(tag(meta.kind || "series", kindClass(meta.kind)));
      if (meta.held) tags.append(tag("held"));
      if (meta.source) tags.append(tag(String(meta.source), "inf"));
      title.append(tags);
    }
    box.append(title);
  }
  const host = el("div", { class: "plot" });
  box.append(host);
  hookChart(mountSplit(host, spec, null, S.cursor, onPick));
  box.append(el("p", { class: "figcap" }, id === "pack_voltage" ? "Hollow points were rejected. Drag to move the cursor." : "Drag the cursor. It snaps to a published sample."));
  const readout = el("div", { class: "readout", id: "readout" });
  S.fill = (t) => {
    const wrap = el("div");
    if (id === "pack_voltage") {
      const near = nearest(spec.points, t, (row) => row.t);
      if (!near) {
        wrap.append(el("p", {}, "No sample."));
        return wrap;
      }
      wrap.append(el("p", { class: "big" }, fmt(near.row.v, 2) + " V"));
      wrap.append(el("p", {}, clock(near.row.t) + " · " + (near.row.accepted ? "accepted" : "rejected")));
      if (near.row.reason) wrap.append(el("p", {}, GATE[near.row.reason] || near.row.reason));
      return wrap;
    }
    const near = nearest(spec.points, t, (row) => row.t);
    if (!near) {
      wrap.append(el("p", {}, "No sample."));
      return wrap;
    }
    const unit = (signalSeries(doc, id) && signalSeries(doc, id).meta.unit) || "";
    wrap.append(el("p", { class: "big" }, fmt(near.row.v, 2) + (unit ? " " + unit : "")));
    wrap.append(el("p", {}, clock(near.row.t) + " into the drive"));
    return wrap;
  };
  readout.append(S.fill(S.cursor));
  box.append(readout);
  return box;
}

function renderCar(v) {
  const car = S.car || {};
  const sheet = el("article", { class: "sheet" });
  const vehicle = (S.snap && S.snap.source && S.snap.source.vehicle) || {};
  const head = el("div", { class: "head" });
  const title = el("div");
  title.append(el("div", { class: "kicker" }, "Car now"));
  title.append(el("h1", { "data-field": "state" }, car.state_label || car.headline || "No state"));
  const who = [vehicle.model, vehicle.firmware, maskedVin(vehicle.vin)].filter(Boolean).join(" · ");
  if (who) title.append(el("p", { class: "sub" }, who));
  head.append(title);
  const tags = el("div", { class: "tags" });
  if (car.phase) tags.append(tag(car.phase, "meas"));
  if (S.snap && S.snap.source && S.snap.source.synthetic) tags.append(tag("synthetic", "syn"));
  const prov = car.provenance || {};
  if (prov.soc_pct && prov.soc_pct !== "omitted") tags.append(tag("soc " + prov.soc_pct, kindClass(prov.soc_pct)));
  head.append(tags);
  sheet.append(head);
  const stats = el("div", { class: "stats" });
  stats.append(stat(num(car.soc_pct) ? fmt(car.soc_pct, 1) + "%" : "—", "state of charge", "soc"));
  stats.append(stat(num(car.range_km) ? fmt(car.range_km, 1) + " km" : "—", "range", "range"));
  stats.append(stat(num(car.inside_temp_c) ? fmt(car.inside_temp_c, 1) + "°" : "—", "cabin", "in"));
  stats.append(stat(num(car.outside_temp_c) ? fmt(car.outside_temp_c, 1) + "°" : "—", "outside", "out"));
  sheet.append(stats);
  const bits = [];
  if (car.gear) bits.push("Gear " + car.gear);
  const volt = voltText(live());
  if (volt) bits.push(volt);
  const inv = invariantText(live());
  if (inv) bits.push(inv);
  if (car.as_of) bits.push(car.as_of);
  if (bits.length) sheet.append(el("p", { class: "sub" }, bits.join(" · ")));
  if (car.charging && typeof car.charging === "object") {
    const ch = car.charging;
    sheet.append(el("p", {}, "Charging " + (num(ch.power_kw) ? fmt(ch.power_kw, 1) + " kW" : "") + (ch.charger_kind ? " · " + ch.charger_kind : "")));
  }
  const quality = S.snap && S.snap.source && S.snap.source.data_quality;
  if (quality) {
    const keys = ["rows_out_of_range", "rows_non_numeric", "rows_implausible_ts", "rows_non_integer_ts", "wake_frames_quarantined", "odometer_rollbacks"];
    const tripped = keys.filter((key) => num(quality[key]) && quality[key] > 0).map((key) => key + " " + quality[key]);
    sheet.append(el("p", { class: "sub" }, tripped.length ? tripped.join(" · ") : "Ingest counters are zero."));
  }
  const follow = el("button", { type: "button", class: "ghost", id: "follow" }, stream ? "Stop following" : "Follow the stream");
  follow.addEventListener("click", toggleStream);
  sheet.append(el("p", { class: "sub", id: "follow-note" }, stream ? "Following. This does not send commands." : "The stream is off. Following does not wake the car or send commands."));
  sheet.append(follow);
  const canvas = el("canvas", { class: "stage3d", width: "640", height: "360", "aria-label": "Vehicle model" });
  sheet.append(canvas);
  sheet.append(el("p", { class: "figcap" }, "Lab model. It does not play a drive."));
  sheet.append(whyBlock("model", v.why));
  sheetWrap("car", sheet);
  mountScene(canvas);
}

function voltText(row) {
  const band = row && row.voltage_band;
  if (!band) return "";
  const bits = [];
  if (num(band.latest_v)) bits.push(fmt(band.latest_v, 1) + " V");
  if (band.band) bits.push(String(band.band));
  if (num(band.age_sec)) bits.push(fmt(band.age_sec, 0) + " s old");
  return bits.join(" · ");
}

function invariantText(row) {
  const list = (row && row.invariants) || [];
  if (!list.length) return "";
  const bad = list.filter((item) => item.status && item.status !== "hold");
  if (!bad.length) return list.length + " invariants hold";
  return bad.map((item) => item.id + " " + item.status).join(" · ");
}

function toggleStream() {
  const note = document.getElementById("follow-note");
  const button = document.getElementById("follow");
  if (stream) {
    stream.close();
    stream = null;
    if (note) note.textContent = "Stream closed. Nothing was sent to the car.";
    if (button) button.textContent = "Follow the stream";
    return;
  }
  stream = new EventSource("/api/stream?interval=2");
  if (note) note.textContent = "Connecting. This does not send commands.";
  if (button) button.textContent = "Stop following";
  stream.addEventListener("car", (event) => {
    try {
      S.car = JSON.parse(event.data);
      applyFields();
    } catch (_) {
      if (note) note.textContent = "The car event could not be read.";
    }
  });
  stream.addEventListener("hello", () => {
    if (note) note.textContent = "Following the stream. This does not wake the car.";
  });
  stream.onerror = () => {
    if (note) note.textContent = "The stream interrupted.";
  };
}

function applyFields() {
  const car = S.car || {};
  const map = {
    state: car.state_label || car.headline || "No state",
    soc: num(car.soc_pct) ? fmt(car.soc_pct, 1) + "%" : "—",
    range: num(car.range_km) ? fmt(car.range_km, 1) + " km" : "—",
    in: num(car.inside_temp_c) ? fmt(car.inside_temp_c, 1) + "°" : "—",
    out: num(car.outside_temp_c) ? fmt(car.outside_temp_c, 1) + "°" : "—",
  };
  document.querySelectorAll("[data-field]").forEach((node) => {
    const value = map[node.dataset.field];
    if (value != null) node.textContent = value;
  });
}

async function mountScene(canvas) {
  const gen = ++sceneGen;
  if (stage) {
    stage.stop();
    stage = null;
  }
  try {
    const mod = await import("/lab/scene.js");
    if (gen !== sceneGen) return;
    stage = mod.startStage(canvas);
  } catch (_) {
    if (gen === sceneGen) canvas.replaceWith(el("p", { class: "empty" }, "The vehicle model did not start."));
  }
}

function renderCharges(v) {
  const sheet = el("article", { class: "sheet" });
  const rows = sessions();
  const session = sessionByTs(v.ts);
  sheet.append(el("div", { class: "kicker" }, "Charging"));
  if (!session) {
    sheet.append(el("h1", {}, "No charge yet"), el("p", { class: "empty" }, S.chargeError || "This replay has no charge session."));
    sheetWrap("charge", sheet);
    return;
  }
  const head = el("div", { class: "head" });
  head.append(el("h1", {}, when(session.started_at)));
  const tags = el("div", { class: "tags" });
  if (session.synthetic) tags.append(tag("synthetic", "syn"));
  if (session.charger_kind) tags.append(tag(String(session.charger_kind), "meas"));
  if (session.fast_charger_type) tags.append(tag(String(session.fast_charger_type)));
  tags.append(tag(session.energy_source ? String(session.energy_source) : "source unlabeled"));
  head.append(tags);
  sheet.append(head);
  if (rows.length > 1) {
    sheet.append(choices(rows.map((row) => ({
      label: when(row.started_at),
      hash: "charges/" + row.started_ts,
      on: String(row.started_ts) === String(session.started_ts),
    }))));
  }
  const stats = el("div", { class: "stats" });
  const soc = num(session.start_soc) && num(session.end_soc) ? fmt(session.start_soc, 1) + "→" + fmt(session.end_soc, 1) + "%" : "—";
  stats.append(stat(soc, "state of charge"));
  stats.append(stat(num(session.energy_added_kwh) ? fmt(session.energy_added_kwh, 2) + " kWh" : "—", "energy added"));
  stats.append(stat(num(session.peak_kw) ? fmt(session.peak_kw, 2) + " kW" : "—", "peak"));
  const avg = num(session.avg_kw_clean) ? session.avg_kw_clean : session.avg_kw;
  stats.append(stat(num(avg) ? fmt(avg, 2) + " kW" : "—", num(session.avg_kw_clean) ? "average, heater excluded" : "average"));
  sheet.append(stats);
  const extra = [];
  if (num(session.avg_kw_raw)) extra.push("Average with heater " + fmt(session.avg_kw_raw, 2) + " kW");
  if (num(session.duration_min)) extra.push(fmt(session.duration_min, 0) + " min");
  if (num(session.preheat_kwh)) extra.push("Preheat " + fmt(session.preheat_kwh, 3) + " kWh");
  if (num(session.preheat_minutes)) extra.push(fmt(session.preheat_minutes, 0) + " min of preheat");
  if (num(session.pack_temp_start_c)) extra.push("Pack start " + fmt(session.pack_temp_start_c, 1) + "°");
  if (num(session.outside_temp_c)) extra.push("Outside " + fmt(session.outside_temp_c, 1) + "°");
  if (session.reached_100 === true) extra.push("Reached 100%");
  if (session.reached_100 === false) extra.push("Did not reach 100%");
  if (extra.length) sheet.append(el("p", { class: "sub" }, extra.join(" · ")));
  const samples = session.samples || [];
  const host = el("div", { class: "plot" });
  sheet.append(host);
  const socPts = samples.filter((row) => num(row.t_min) && num(row.soc_pct)).map((row) => ({ t: row.t_min, v: row.soc_pct, hollow: row.gate_accepted === false, reason: row.reason }));
  const powPts = samples.filter((row) => num(row.t_min) && num(row.power_kw)).map((row) => ({ t: row.t_min, v: row.power_kw, hollow: row.gate_accepted === false, reason: row.reason }));
  hookChart(mountSplit(host, {
    label: "State of charge",
    unit: "% · session",
    points: socPts,
    empty: "This session has no samples.",
  }, {
    label: "Power",
    unit: "kW · session",
    tone: "b",
    points: powPts,
  }, S.cursor, onPick));
  const rejected = samples.filter((row) => row.gate_accepted === false).length;
  sheet.append(el("p", { class: "figcap" }, "Minutes from plug-in. Hollow points were rejected" + (rejected ? " (" + rejected + ")" : "") + "."));
  const readout = el("div", { class: "readout", id: "readout" });
  S.fill = (t) => {
    const wrap = el("div");
    const near = nearest(samples.filter((row) => num(row.t_min)), t, (row) => row.t_min);
    if (!near) {
      wrap.append(el("p", {}, "No sample."));
      return wrap;
    }
    const row = near.row;
    wrap.append(el("p", { class: "big" }, (num(row.power_kw) ? fmt(row.power_kw, 2) + " kW" : "—")));
    const bits = [fmt(row.t_min, 0) + " min"];
    if (num(row.soc_pct)) bits.push(fmt(row.soc_pct, 1) + "%");
    bits.push(row.gate_accepted === false ? "rejected" : "accepted");
    wrap.append(el("p", {}, bits.join(" · ")));
    if (row.reason) wrap.append(el("p", {}, GATE[row.reason] || row.reason));
    if (num(row.pack_temp_c)) wrap.append(el("p", {}, "Pack " + fmt(row.pack_temp_c, 1) + "°"));
    return wrap;
  };
  readout.append(S.fill(S.cursor));
  sheet.append(readout);
  sheet.append(whyBlock("charge", v.why));
  sheetWrap("charge", sheet);
}

function renderBattery(v) {
  const sheet = el("article", { class: "sheet" });
  const h = health();
  const rows = spreadRows();
  const base = h.baseline;
  sheet.append(el("div", { class: "kicker" }, "Battery"));
  sheet.append(el("h1", {}, batteryBits().num + " mV"));
  const bits = [];
  if (rows.length) bits.push("Latest gate-ok spread " + fmt(rows[rows.length - 1].spread_mv, 2) + " mV");
  if (base && num(base.spread_mv)) bits.push("Baseline " + fmt(base.spread_mv, 1) + " mV" + (base.date_label ? " · " + base.date_label : ""));
  if (num(h.nominal_full_pack_kwh)) bits.push("Nominal full pack " + fmt(h.nominal_full_pack_kwh, 1) + " kWh");
  sheet.append(el("p", { class: "sub" }, bits.join(" · ") || "No battery series in this snapshot."));
  if (rows.length > 1) {
    const t0 = rows[0].ts;
    const host = el("div", { class: "plot" });
    sheet.append(host);
    hookChart(mountSplit(host, {
      label: "Cell spread",
      unit: "mV · gate ok",
      points: rows.map((row) => ({ t: row.ts - t0, v: row.spread_mv, raw: row })),
      empty: "No gate-ok spread samples.",
    }, null, S.cursor, onPick));
    sheet.append(el("p", { class: "figcap" }, "Seconds from the first gate-ok sample. Rejected spreads are not drawn."));
    const readout = el("div", { class: "readout", id: "readout" });
    const points = rows.map((row) => ({ t: row.ts - t0, v: row.spread_mv, raw: row }));
    S.fill = (t) => {
      const wrap = el("div");
      const near = nearest(points, t, (row) => row.t);
      if (!near) return wrap;
      const raw = near.row.raw;
      wrap.append(el("p", { class: "big" }, fmt(raw.spread_mv, 2) + " mV"));
      const line = ["gate ok", raw.load || ""];
      if (num(raw.soc_pct)) line.push(fmt(raw.soc_pct, 1) + "%");
      if (num(raw.bus_v)) line.push(fmt(raw.bus_v, 1) + " V");
      if (num(raw.pack_temp_c)) line.push("pack " + fmt(raw.pack_temp_c, 1) + "°");
      wrap.append(el("p", {}, line.filter(Boolean).join(" · ")));
      return wrap;
    };
    readout.append(S.fill(S.cursor));
    sheet.append(readout);
  }
  const bands = (h.cold_regen && h.cold_regen.by_pack_temp_band) || [];
  const regen = bands.filter((row) => row.n > 0);
  if (regen.length) {
    sheet.append(el("h2", { class: "kicker" }, "Cold regen capture"));
    for (const row of regen) {
      sheet.append(el("p", { class: "sub" }, row.band + " · n " + row.n + (num(row.capture_pct) ? " · capture " + fmt(row.capture_pct, 1) + "%" : "")));
    }
  }
  const ohms = (h.pack_resistance || []).filter((row) => row.n > 0 && num(row.mohm));
  if (ohms.length) {
    sheet.append(el("h2", { class: "kicker" }, "Pack resistance"));
    for (const row of ohms) sheet.append(el("p", { class: "sub" }, row.band + " · " + fmt(row.mohm, 1) + " mΩ · n " + row.n));
  }
  sheet.append(whyBlock("spread", v.why));
  sheetWrap("battery", sheet);
}

function renderEfficiency(v) {
  const sheet = el("article", { class: "sheet" });
  const rows = drives();
  sheet.append(el("div", { class: "kicker" }, "Efficiency"));
  const top = efficiencyBits();
  sheet.append(el("h1", {}, top.num + (top.unit ? " " + top.unit : "")));
  sheet.append(el("p", { class: "sub" }, top.line));
  if (!rows.length) {
    sheet.append(el("p", { class: "empty" }, "No drives to compare."));
    sheetWrap("efficiency", sheet);
    return;
  }
  const max = Math.max(...rows.map((row) => (num(row.wh_per_km) ? row.wh_per_km : 0)), 1);
  for (const row of rows) {
    const meter = el("div", { class: "meter" });
    const label = el("span", {}, when(row.started_at));
    const bar = el("i");
    const width = num(row.wh_per_km) ? Math.max(2, Math.round((row.wh_per_km / max) * 100)) : 0;
    bar.append(el("span", { style: "width:" + width + "%" }));
    const value = el("b", {}, num(row.wh_per_km) ? fmt(row.wh_per_km, 1) : "—");
    meter.append(label, bar, value);
    sheet.append(meter);
    const temp = num(row.avg_temp_c) ? fmt(row.avg_temp_c, 1) + "°" : "temperature unlabeled";
    const verdict = VERDICT[row.baseline && row.baseline.verdict] || "";
    sheet.append(el("p", { class: "figcap" }, [temp, verdict, row.baseline && row.baseline.note].filter(Boolean).join(" · ")));
  }
  const cold = rows.filter((row) => num(row.avg_temp_c)).slice().sort((a, b) => a.avg_temp_c - b.avg_temp_c)[0];
  if (cold && num(cold.wh_per_km)) {
    sheet.append(el("p", {}, "Lowest temperature on file: " + fmt(cold.avg_temp_c, 1) + "° at " + fmt(cold.wh_per_km, 1) + " Wh/km."));
  }
  const drive = S.detail && S.detail.drive;
  if (drive && drive.losses) {
    sheet.append(el("h2", { class: "kicker" }, "Loss split · calculated"));
    const parts = [
      ["Aero", drive.losses.aero_wh_km],
      ["Grade", drive.losses.grade_wh_km],
      ["Cabin and pack heat", drive.losses.hvac_wh_km],
      ["Rolling", drive.losses.rolling_wh_km],
    ].filter((pair) => num(pair[1]));
    const peak = Math.max(...parts.map((pair) => Math.abs(pair[1])), 1);
    for (const [name, value] of parts) {
      const meter = el("div", { class: "meter b" });
      const bar = el("i");
      bar.append(el("span", { style: "width:" + Math.max(2, Math.round((Math.abs(value) / peak) * 100)) + "%" }));
      meter.append(el("span", {}, name), bar, el("b", {}, fmt(value, 1)));
      sheet.append(meter);
    }
    sheet.append(el("p", { class: "figcap" }, "Wh/km on " + when(drive.started_at) + ". Regen " + fmt(drive.regen_kwh, 3) + " kWh · friction " + fmt(drive.friction_kwh, 3) + " kWh, both calculated."));
  }
  if (latestDrive()) sheet.append(el("button", { type: "button", class: "go", id: "open-drive" }, "Open the last drive"));
  const opener = sheet.querySelector("#open-drive");
  if (opener && latestDrive()) opener.addEventListener("click", () => go("d/" + latestDrive().started_ts));
  sheet.append(whyBlock("wh", v.why));
  sheet.append(whyBlock("energy", false));
  sheetWrap("efficiency", sheet);
}

function renderDashcam(v) {
  const sheet = el("article", { class: "sheet" });
  sheet.append(el("div", { class: "kicker" }, "Dashcam"));
  sheet.append(el("h1", {}, "On this device"));
  sheet.append(el("p", { class: "sub" }, "Drop an MP4. The dashcam module reads it here. Nothing is uploaded."));
  const drop = el("div", { class: "drop", id: "drop" });
  drop.append(el("div", {}, "Drop an MP4 here"));
  const input = el("input", { id: "file", type: "file", accept: "video/mp4,.mp4" });
  drop.append(input);
  sheet.append(drop);
  sheet.append(el("p", { class: "sub", id: "dash-status" }, "Loading the parser…"));
  sheet.append(el("div", { id: "dash-out" }));
  sheet.append(whyBlock("dashcam", v.why));
  sheetWrap("dashcam", sheet);
  mountDashcam(drop, input);
}

async function mountDashcam(drop, input) {
  const status = document.getElementById("dash-status");
  const out = document.getElementById("dash-out");
  let parse = null;
  try {
    const mod = await import("/dashcam/contactor_dashcam.js");
    await mod.default();
    parse = mod.parse_mp4;
    if (status) status.textContent = "Parser ready on this device.";
  } catch (_) {
    if (status) status.textContent = "The dashcam parser did not load.";
    return;
  }
  const run = async (files) => {
    if (!out) return;
    out.replaceChildren();
    for (const file of files) {
      const section = el("section");
      section.append(el("h2", {}, file.name));
      try {
        const bytes = new Uint8Array(await file.arrayBuffer());
        const doc = JSON.parse(parse(bytes));
        if (doc.result === "error") {
          section.append(el("p", { class: "err" }, doc.message || doc.error || "parse error"));
        } else {
          const video = doc.video || {};
          const frames = doc.frames || [];
          const bits = [doc.result || "parsed", frames.length + " frames"];
          if (video.width && video.height) bits.push(video.width + "×" + video.height);
          if (video.duration_s != null) bits.push(video.duration_s + " s");
          section.append(el("p", { class: "sub" }, bits.join(" · ")));
          if (doc.explanation) section.append(el("p", {}, doc.explanation));
          const shown = frames.slice(0, 8);
          if (shown.length) {
            const table = el("table");
            const head = el("tr");
            ["#", "t", "gear", "m/s", "km/h", "brake"].forEach((label) => head.append(el("th", {}, label)));
            table.append(el("thead", {}, head));
            const body = el("tbody");
            for (const frame of shown) {
              const sei = frame.sei || {};
              const tr = el("tr");
              [frame.index, frame.t_s, sei.gear_state, sei.vehicle_speed_mps, frame.speed_kmh, sei.brake_applied].forEach((value) => {
                tr.append(el("td", {}, value == null ? "" : String(value)));
              });
              body.append(tr);
            }
            table.append(body);
            section.append(table);
            if (frames.length > shown.length) section.append(el("p", { class: "sub" }, "Showing " + shown.length + " of " + frames.length + "."));
          }
        }
      } catch (err) {
        section.append(el("p", { class: "err" }, file.name + ": " + err));
      }
      out.append(section);
    }
  };
  input.addEventListener("change", () => { if (input.files && input.files.length) run(input.files); });
  drop.addEventListener("dragover", (event) => { event.preventDefault(); drop.classList.add("over"); });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (event) => {
    event.preventDefault();
    drop.classList.remove("over");
    if (event.dataTransfer && event.dataTransfer.files.length) run(event.dataTransfer.files);
  });
}

function renderCrumbs(v) {
  const nav = document.getElementById("crumbs");
  nav.replaceChildren();
  const add = (label, hash, here) => {
    if (nav.childNodes.length) nav.append(el("i", {}, "/"));
    if (here) nav.append(el("b", {}, label));
    else {
      const button = el("button", { type: "button" }, label);
      button.addEventListener("click", () => go(hash));
      nav.append(button);
    }
  };
  const names = { car: "Car now", charges: "Charging", battery: "Battery", efficiency: "Efficiency", dashcam: "Dashcam" };
  add("Overview", "", v.name === "overview");
  if (v.name === "drive" || v.name === "moment") {
    add("Last drive", v.ts ? "d/" + v.ts : "d", v.name === "drive");
    if (v.name === "moment") {
      const leaf = v.focus && v.focus.kind === "signal" ? (SIG[v.focus.id] || v.focus.id) : "Moment";
      add(leaf, "", true);
    }
  } else if (names[v.name]) add(names[v.name], v.name === "charges" ? "charges" : v.name, true);
}

function renderBanner() {
  const banner = document.getElementById("banner");
  const source = (S.snap && S.snap.source) || {};
  const bits = [];
  if (source.mode) bits.push(source.mode === "replay" ? "Replay" : source.mode);
  if (source.synthetic) bits.push(source.demo_label || "Synthetic");
  if (S.errors.length) bits.push(S.errors[0]);
  if (!bits.length) {
    banner.hidden = true;
    return;
  }
  banner.hidden = false;
  banner.textContent = bits.join(" · ");
}

function paletteItems() {
  const items = [
    { label: "Overview", hint: "Six cards", hash: "" },
    { label: "Car now", hint: carBits().line, hash: "car" },
    { label: "Battery", hint: batteryBits().line, hash: "battery" },
    { label: "Efficiency", hint: efficiencyBits().line, hash: "efficiency" },
    { label: "Dashcam", hint: "Parse a clip on this device", hash: "dashcam" },
  ];
  const last = latestDrive();
  if (last) {
    items.splice(2, 0, { label: "Last drive", hint: driveBits(last).line, hash: "d/" + last.started_ts });
    items.push({ label: "3D Ride Replay", hint: "Opens this drive in the player", href: "/replay?trip=" + encodeURIComponent(last.alias || last.id) });
  }
  for (const row of drives()) {
    if (last && row.started_ts === last.started_ts) continue;
    items.push({ label: "Drive · " + when(row.started_at), hint: fmt(row.distance_km, 1) + " km", hash: "d/" + row.started_ts });
  }
  items.push({ label: "Charging", hint: chargeBits(sessionByTs(null)).line, hash: "charges" });
  for (const row of sessions()) items.push({ label: "Charge · " + when(row.started_at), hint: chargeBits(row).line, hash: "charges/" + row.started_ts });
  const open = view();
  const ts = (open.ts && driveByTs(open.ts) && open.ts) || (last && last.started_ts);
  if (ts) {
    items.push({ label: "Moment · strongest slowing", hint: "Cursor on the drive", hash: "d/" + ts + "/m" });
    items.push({ label: "Signal · state of charge", hint: "Telemetry series", hash: "d/" + ts + "/s/soc_pct" });
    items.push({ label: "Signal · Pack voltage", hint: "Gate samples on the drive", hash: "d/" + ts + "/s/pack_voltage" });
    const detail = S.detail && S.detail.drive && String(S.detail.drive.started_ts) === String(ts) ? S.detail : null;
    for (const signal of (detail && detail.signals) || []) {
      if (signal.id === "soc_pct") continue;
      items.push({ label: "Signal · " + (SIG[signal.id] || signal.id), hint: signal.kind || "", hash: "d/" + ts + "/s/" + encodeURIComponent(signal.id) });
    }
  }
  items.push({ label: "Why the route has no map", hint: "Explainer", hash: ts ? "d/" + ts + "/why" : "" });
  items.push({ label: "Why PackVoltage lies while the contactors are open", hint: "Wiki", hash: ts ? "d/" + ts + "/s/pack_voltage/why" : "car" });
  return items;
}

function drawPalette() {
  const q = (document.getElementById("pal-q").value || "").trim().toLowerCase();
  const items = paletteItems().filter((item) => !q || (item.label + " " + item.hint).toLowerCase().includes(q));
  S.pal = items;
  if (S.palIdx >= items.length) S.palIdx = 0;
  const list = document.getElementById("pal-list");
  list.replaceChildren();
  if (!items.length) {
    list.append(el("li", {}, el("p", { class: "empty" }, "Nothing matches.")));
    return;
  }
  items.forEach((item, index) => {
    const button = el("button", { type: "button", role: "option", id: "pal-opt-" + index }, item.label);
    button.append(el("small", {}, item.hint));
    if (index === S.palIdx) button.setAttribute("aria-selected", "true");
    button.addEventListener("click", () => {
      S.palIdx = index;
      activatePal();
    });
    list.append(el("li", {}, button));
  });
}

function openPal() {
  const dialog = document.getElementById("pal");
  S.palIdx = 0;
  document.getElementById("pal-q").value = "";
  drawPalette();
  if (!dialog.open) dialog.showModal();
  document.getElementById("pal-q").focus();
}

function closePal() {
  const dialog = document.getElementById("pal");
  if (dialog.open) dialog.close();
}

function activatePal() {
  const item = S.pal[S.palIdx];
  if (!item) return;
  closePal();
  if (item.href) location.assign(item.href);
  else go(item.hash);
}

function movePal(step) {
  if (!S.pal.length) return;
  S.palIdx = (S.palIdx + step + S.pal.length) % S.pal.length;
  drawPalette();
  const current = document.getElementById("pal-opt-" + S.palIdx);
  if (current) current.scrollIntoView({ block: "nearest" });
}

function chargeView(raw) {
  if (!raw || typeof raw !== "object") return null;
  const keep = ["alias", "id", "started_ts", "ended_ts", "started_at", "ended_at", "duration_min", "charger_kind", "fast_charger_type", "peak_kw", "avg_kw", "avg_kw_raw", "avg_kw_clean", "energy_added_kwh", "energy_source", "start_soc", "end_soc", "rated_range_added_km", "synthetic", "samples", "preconditioned", "preheat_minutes", "preheat_kwh", "pack_temp_start_c", "outside_temp_c", "charge_limit_soc", "reached_100", "summary", "notes"];
  const out = {};
  for (const key of keep) if (key in raw) out[key] = raw[key];
  if (Array.isArray(out.samples)) {
    out.samples = out.samples.map((sample) => ({
      t_min: sample.t_min,
      soc_pct: sample.soc_pct,
      power_kw: sample.power_kw,
      pack_temp_c: sample.pack_temp_c,
      preheat: sample.preheat,
      gate_accepted: sample.gate_accepted,
      reason: sample.reason,
    }));
  }
  return out;
}

let paintGen = 0;

async function paint() {
  const gen = ++paintGen;
  const v = view();
  S.charts = [];
  S.fill = null;
  if (v.name !== "car") {
    sceneGen += 1;
    if (stage) {
      stage.stop();
      stage = null;
    }
  }
  const row = v.ts ? driveByTs(v.ts) : v.name === "efficiency" || v.name === "drive" || v.name === "moment" ? latestDrive() : null;
  if ((v.name === "drive" || v.name === "moment") && v.ts && !row) {
    S.detail = null;
    S.detailKey = "";
    S.detailError = "That drive is not in this replay.";
  } else if ((v.name === "drive" || v.name === "moment" || v.name === "efficiency") && row) {
    const key = row.alias || row.id;
    if (S.detailKey !== key) {
      try {
        const doc = await getJson("/api/drives/" + encodeURIComponent(key));
        if (gen !== paintGen) return;
        S.detail = doc;
        S.detailKey = key;
        S.detailError = "";
      } catch (err) {
        if (gen !== paintGen) return;
        S.detail = null;
        S.detailKey = key;
        S.detailError = err.message;
      }
    }
  }
  if (gen !== paintGen) return;
  const key = [v.name, v.ts || "", v.focus ? v.focus.kind + ":" + (v.focus.id || "") : "", v.pinT != null ? String(v.pinT) : ""].join("|");
  if (S.viewKey !== key) {
    S.viewKey = key;
    S.cursor = v.pinT != null ? v.pinT : null;
  }
  if (S.cursor == null) S.cursor = defaultCursor(v);
  renderCrumbs(v);
  renderBanner();
  if (v.name === "overview") renderOverview();
  else if (v.name === "car") renderCar(v);
  else if (v.name === "drive" || v.name === "moment") renderDrive(v);
  else if (v.name === "charges") renderCharges(v);
  else if (v.name === "battery") renderBattery(v);
  else if (v.name === "efficiency") renderEfficiency(v);
  else if (v.name === "dashcam") renderDashcam(v);
  else renderOverview();
  document.body.dataset.view = v.name;
  document.body.dataset.ready = "1";
  const theme = document.getElementById("theme");
  const dark = document.documentElement.getAttribute("data-theme") === "obsidian";
  theme.textContent = dark ? "Obsidian" : "Daylight";
  theme.setAttribute("aria-pressed", dark ? "true" : "false");
}

function bind() {
  document.getElementById("home").addEventListener("click", () => go(""));
  document.getElementById("jump").addEventListener("click", openPal);
  document.getElementById("theme").addEventListener("click", () => {
    const dark = document.documentElement.getAttribute("data-theme") === "obsidian";
    const next = dark ? "daylight" : "obsidian";
    document.documentElement.setAttribute("data-theme", next);
    document.querySelector("meta[name=color-scheme]").setAttribute("content", next === "obsidian" ? "dark" : "light");
    try { localStorage.setItem("contactor-theme", next); } catch (_) {}
    paint();
  });
  document.getElementById("pal-q").addEventListener("input", () => {
    S.palIdx = 0;
    drawPalette();
  });
  document.getElementById("pal").addEventListener("click", (event) => {
    if (event.target === document.getElementById("pal")) closePal();
  });
  document.getElementById("pal").addEventListener("cancel", (event) => {
    event.preventDefault();
    closePal();
  });
  document.addEventListener("keydown", (event) => {
    const typing = event.target && event.target.closest && event.target.closest("input, textarea");
    if ((event.key === "k" && (event.metaKey || event.ctrlKey)) || (event.key === "/" && !typing && !event.metaKey && !event.ctrlKey && !event.altKey)) {
      event.preventDefault();
      if (document.getElementById("pal").open) closePal();
      else openPal();
      return;
    }
    if (!document.getElementById("pal").open) {
      if (event.key === "Escape" && view().name !== "overview") back();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      movePal(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      activatePal();
    }
  });
  window.addEventListener("hashchange", () => paint());
}

async function boot() {
  const jobs = [
    ["/api/snapshot", "snap"],
    ["/api/car", "car"],
    ["/api/drives", "drives"],
    ["/api/charges", "charges"],
  ];
  const out = {};
  await Promise.all(jobs.map(async ([url, key]) => {
    try {
      out[key] = await getJson(url);
    } catch (err) {
      out[key] = null;
      S.errors.push(key + ": " + err.message);
    }
  }));
  S.snap = out.snap;
  S.car = out.car;
  S.list = (out.drives && out.drives.drives) || [];
  S.sessions = ((out.charges && out.charges.sessions) || []).map(chargeView).filter(Boolean);
  S.chargeError = S.errors.find((line) => line.startsWith("charges:")) || "";
  bind();
  await paint();
}

boot();
