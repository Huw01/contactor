import { esc, finite, fixed } from "./data.js";

let wikiPromise;

export function loadWiki() {
  if (!wikiPromise) {
    wikiPromise = fetch("/wiki", { cache: "no-store" }).then((r) => {
      if (!r.ok) throw new Error("wiki " + r.status);
      return r.text();
    }).then((html) => {
      const m = html.match(/<script type="application\/json" id="wiki-data">([\s\S]*?)<\/script>/);
      if (!m) throw new Error("wiki");
      return JSON.parse(m[1]);
    });
  }
  return wikiPromise;
}

function bindValue(snap, path) {
  const parts = String(path || "").split(".");
  let cur = snap;
  for (const p of parts) {
    const key = p.toLowerCase();
    if (key === "lat" || key === "lon" || key === "vin" || key === "home" || key === "latitude" || key === "longitude" || key === "gps") return null;
    if (cur == null || typeof cur !== "object") return null;
    cur = cur[p];
  }
  if (cur == null || typeof cur === "object") return null;
  return cur;
}

export function whyIndex(data) {
  const articles = (data && data.articles) || [];
  const items = articles.map((a) => '<button type="button" data-go="' + esc("#/why/" + a.slug) + '"><b>' + esc(a.title) + '</b><span>' + esc(a.subtitle || "") + '</span></button>').join("");
  return '<button type="button" class="back" data-go="#/">Back</button>'
    + '<p class="kicker">Explainers</p>'
    + '<h2>Why the numbers look like this</h2>'
    + '<p class="sub">Same articles as the wiki, opened on the thing you were looking at.</p>'
    + '<div class="why-list">' + items + "</div>";
}

export function whyArticle(data, slug, snap) {
  const articles = (data && data.articles) || [];
  const article = articles.find((a) => a.slug === slug);
  if (!article) return whyIndex(data) + '<p class="err">That explainer is not in the wiki.</p>';
  const binds = (article.bindings || []).map((b) => {
    const v = bindValue(snap, b.path);
    if (v == null) return "";
    const shown = typeof v === "number" ? (Number.isInteger(v) ? String(v) : fixed(v, 1)) : String(v);
    return '<div><b>' + esc(shown) + (b.unit ? '<small> ' + esc(b.unit) + '</small>' : '') + '</b><span>' + esc(b.label || "") + '</span></div>';
  }).join("");
  const sections = (article.sections || []).slice(0, 3).map((s) => '<h3>' + esc(s.heading || "") + '</h3><div class="prose">' + (s.html || "") + '</div>').join("");
  return '<button type="button" class="back" data-go="#/why">All explainers</button>'
    + '<p class="kicker">' + esc(article.category || "Explainer") + '</p>'
    + '<h2>' + esc(article.title) + '</h2>'
    + '<p class="sub">' + esc(article.tldr || article.subtitle || "") + '</p>'
    + (binds ? '<div class="binds">' + binds + '</div>' : '')
    + '<div class="why">' + sections + '</div>';
}

export function dashcamHTML() {
  return '<button type="button" class="back" data-go="#/">Back</button>'
    + '<p class="kicker">Dashcam</p>'
    + '<h2>Clip on this device</h2>'
    + '<p class="sub">The same wasm parser as the dashcam page. The file stays in the browser. A parked clip may have no telemetry.</p>'
    + '<div class="drop"><div>Drop an MP4 here</div><input type="file" accept="video/mp4,.mp4" aria-label="Dashcam MP4"></div>'
    + '<div class="clip"></div>';
}

function cell(v) {
  if (v == null || v === "") return "";
  if (typeof v === "number" && Number.isFinite(v)) return String(Math.round(v * 1000) / 1000);
  if (typeof v === "boolean") return v ? "yes" : "no";
  if (typeof v === "string") return v;
  return "";
}

function paintClip(out, name, doc) {
  out.replaceChildren();
  const h = document.createElement("h3");
  h.textContent = name;
  out.appendChild(h);
  const p = document.createElement("p");
  p.className = "sub";
  if (!doc || doc.result === "error") {
    p.className = "err";
    p.textContent = (doc && (doc.message || doc.error)) || "Could not read that clip.";
    out.appendChild(p);
    return;
  }
  const frames = Array.isArray(doc.frames) ? doc.frames : [];
  const bits = [doc.result || "ok", frames.length + " frames"];
  const video = doc.video || {};
  if (video.duration_s != null) bits.push(video.duration_s + " s");
  p.textContent = bits.join(" · ");
  out.appendChild(p);
  if (doc.explanation) {
    const e = document.createElement("p");
    e.className = "sub";
    e.textContent = String(doc.explanation);
    out.appendChild(e);
  }
  const rows = frames.slice(0, 8);
  if (!rows.length) return;
  const table = document.createElement("table");
  const head = document.createElement("tr");
  ["#", "t", "gear", "km/h", "brake", "autopilot"].forEach((label) => {
    const th = document.createElement("th");
    th.textContent = label;
    head.appendChild(th);
  });
  const thead = document.createElement("thead");
  thead.appendChild(head);
  table.appendChild(thead);
  const body = document.createElement("tbody");
  rows.forEach((r) => {
    const sei = r.sei || {};
    const tr = document.createElement("tr");
    [r.index, r.t_s, sei.gear_state, finite(r.speed_kmh) == null ? sei.vehicle_speed_mps : r.speed_kmh, sei.brake_applied, sei.autopilot_state].forEach((value) => {
      const td = document.createElement("td");
      td.textContent = cell(value);
      tr.appendChild(td);
    });
    body.appendChild(tr);
  });
  table.appendChild(body);
  out.appendChild(table);
}

export function bindDashcam(root) {
  const drop = root.querySelector(".drop");
  const input = root.querySelector("input");
  const out = root.querySelector(".clip");
  if (!drop || !input || !out) return;
  let parseMp4 = null;
  async function parser() {
    if (!parseMp4) {
      const mod = await import("/dashcam/contactor_dashcam.js");
      await mod.default();
      parseMp4 = mod.parse_mp4;
    }
    return parseMp4;
  }
  async function run(file) {
    if (!file) return;
    out.replaceChildren();
    const p = document.createElement("p");
    p.className = "sub";
    p.textContent = "Reading " + file.name + "…";
    out.appendChild(p);
    try {
      const parse = await parser();
      const bytes = new Uint8Array(await file.arrayBuffer());
      const doc = JSON.parse(parse(bytes));
      paintClip(out, file.name, doc);
    } catch (e) {
      out.replaceChildren();
      const err = document.createElement("p");
      err.className = "err";
      err.textContent = String(e && e.message ? e.message : e);
      out.appendChild(err);
    }
  }
  input.addEventListener("change", () => run(input.files && input.files[0]));
  drop.addEventListener("dragover", (e) => { e.preventDefault(); drop.classList.add("over"); });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (e) => {
    e.preventDefault();
    drop.classList.remove("over");
    const file = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
    run(file);
  });
}
