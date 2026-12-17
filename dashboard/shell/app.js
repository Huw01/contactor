import { crumbItems, draw, esc, feedText, railFoot, teardown } from "/shell/views.js";

const TABS = [
  ["overview", "#/", "Overview", '<circle cx="12" cy="12" r="8"/><path d="M12 12 16.5 9"/>'],
  ["drives", "#/drives", "Drives", '<path d="M4 16c2.2-1 3-4 6-4s3.2 3 6 3 3.2-3 4-3"/><circle cx="4.5" cy="16" r="1.3" fill="currentColor" stroke="none"/><circle cx="19.5" cy="12" r="1.3" fill="currentColor" stroke="none"/>'],
  ["charges", "#/charges", "Charges", '<path d="M13 2.5 5.5 13H11l-1 8.5L18.5 10H13l0-7.5z"/>'],
  ["battery", "#/battery", "Battery", '<rect x="3" y="7" width="16" height="10" rx="2"/><path d="M19 10h2v4h-2"/>'],
  ["lab", "#/lab", "Lab", '<path d="M9 3h6M10 3v5.5L5.5 20h13L14 8.5V3"/>'],
];

const store = {
  snapshot: null,
  car: null,
  drivesDoc: null,
  chargesDoc: null,
  timeline: null,
  critical: null,
  detail: null,
  details: new Map(),
  wiki: null,
  streamLabel: "",
  base: null,
};

function icon(body) {
  return `<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
}

function navHtml() {
  return TABS.map(([id, href, label, body]) => `<a href="${href}" data-tab="${id}">${icon(body)}<span>${label}</span></a>`).join("");
}

async function get(path) {
  const res = await fetch(path);
  if (!res.ok) {
    const err = new Error(res.status === 404 ? "Nothing in the record matches that link." : "The car record did not load.");
    err.status = res.status;
    throw err;
  }
  return res.json();
}

async function ensureBase() {
  if (!store.base) {
    store.base = Promise.all([
      get("/api/snapshot"),
      get("/api/car"),
      get("/api/drives"),
      get("/api/charges"),
      get("/api/timeline?days=30"),
      get("/api/critical-segments?decel=-3.5").catch(() => null),
    ]).then(([snapshot, car, drivesDoc, chargesDoc, timeline, critical]) => {
      store.snapshot = snapshot;
      store.car = car;
      store.drivesDoc = drivesDoc;
      store.chargesDoc = chargesDoc;
      store.timeline = timeline;
      store.critical = critical;
    });
    openStream();
  }
  await store.base;
}

async function ensureDetail(id) {
  if (!store.details.has(id)) {
    const pending = get(`/api/drives/${encodeURIComponent(id)}`);
    store.details.set(id, pending);
    pending.catch(() => store.details.delete(id));
  }
  store.detail = await store.details.get(id);
}

async function ensureWiki() {
  if (store.wiki) return;
  try {
    const res = await fetch("/wiki");
    if (!res.ok) throw new Error("wiki");
    const doc = new DOMParser().parseFromString(await res.text(), "text/html");
    const node = doc.getElementById("wiki-data");
    const data = JSON.parse(node.textContent);
    store.wiki = (data.articles || []).filter((a) => a.slug !== "zero-wake-economics");
  } catch (e) {
    store.wiki = [];
  }
}

function parseRoute() {
  const raw = (location.hash || "#/").replace(/^#/, "") || "/";
  const [path, query] = raw.split("?");
  const from = new URLSearchParams(query || "").get("from") || "";
  let parts = [];
  try {
    parts = path.split("/").filter(Boolean).map((s) => decodeURIComponent(s));
  } catch (e) {
    parts = path.split("/").filter(Boolean);
  }
  const head = parts[0] || "";
  if (!head) return { name: "overview", tab: "overview", deep: false, from };
  if (head === "drives" && parts.length === 1) return { name: "drives", tab: "drives", deep: false, from };
  if (head === "drives" && parts[1] && (parts[2] === "signal" || parts[2] === "moment")) {
    return { name: parts[2], tab: "drives", id: parts[1], key: parts[3] || "", from: from || "overview", deep: true };
  }
  if (head === "drives" && parts[1]) return { name: "drive", tab: "drives", id: parts[1], from: from || "overview", deep: true };
  if (head === "charges" && parts[1]) return { name: "charge", tab: "charges", id: parts[1], deep: true, from };
  if (head === "charges") return { name: "charges", tab: "charges", deep: false, from };
  if (head === "battery") return { name: "battery", tab: "battery", deep: false, from };
  if (head === "lab") return { name: "lab", tab: "lab", deep: false, from };
  if (head === "why" && /^[a-z0-9-]+$/.test(parts[1] || "")) return { name: "why", tab: "lab", slug: parts[1], deep: true, from };
  return { name: "overview", tab: "overview", deep: false, from };
}

function parentOf(route) {
  const from = route.from === "drives" ? "drives" : "overview";
  if (route.name === "signal" || route.name === "moment") return `#/drives/${encodeURIComponent(route.id)}?from=${encodeURIComponent(from)}`;
  if (route.name === "drive") return from === "drives" ? "#/drives" : "#/";
  if (route.name === "charge") return "#/charges";
  if (route.name === "why") return "#/lab";
  return "#/";
}

function back() {
  const route = parseRoute();
  if (!route.deep) return;
  const parent = parentOf(route);
  location.replace(`${location.pathname}${location.search}${parent}`);
}

function paintChrome(route) {
  document.querySelectorAll("[data-tab]").forEach((el) => {
    const on = el.dataset.tab === route.tab;
    el.classList.toggle("on", on);
    if (on) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  const items = crumbItems(route, store);
  document.getElementById("crumb").innerHTML = items.map((item, i) => {
    const last = i === items.length - 1;
    const body = !last && item.href ? `<a href="${item.href}">${esc(item.label)}</a>` : `<span>${esc(item.label)}</span>`;
    return `<li>${body}</li>`;
  }).join("");
  document.getElementById("back").hidden = !route.deep;
  document.getElementById("feed").textContent = feedText(store);
  document.getElementById("rail-foot").textContent = railFoot(store);
  const model = store.snapshot?.source?.vehicle?.model;
  if (model) document.getElementById("brand-sub").textContent = model;
  const last = items[items.length - 1];
  document.title = last ? `Contactor · ${last.label}` : "Contactor";
  document.documentElement.dataset.view = route.name;
}

function openStream() {
  if (store.es) return;
  const es = new EventSource("/api/stream?interval=5");
  store.es = es;
  es.addEventListener("car", (ev) => {
    try {
      const car = JSON.parse(ev.data);
      const label = car.state_label || car.phase;
      if (!label) return;
      store.streamLabel = `Playhead ${label}`;
      if (document.documentElement.dataset.ready === "1") document.getElementById("feed").textContent = feedText(store);
    } catch (e) { /* ignore a bad frame */ }
  });
}

let generation = 0;

async function render() {
  const token = ++generation;
  const route = parseRoute();
  document.documentElement.dataset.ready = "0";
  paintChrome(route);
  teardown();
  const view = document.getElementById("view");
  view.innerHTML = `<p class="loading">Loading the car…</p>`;
  try {
    await ensureBase();
    if (token !== generation) return;
    if (route.id && (route.name === "drive" || route.name === "signal" || route.name === "moment")) await ensureDetail(route.id);
    else store.detail = null;
    if (route.name === "why" || route.name === "lab" || route.name === "signal" || route.name === "moment" || route.name === "battery") await ensureWiki();
    if (token !== generation) return;
    paintChrome(route);
    await draw(view, route, store);
    if (token !== generation) return;
    document.documentElement.dataset.ready = "1";
  } catch (err) {
    if (token !== generation) return;
    teardown();
    view.textContent = err.message || "The car record did not load.";
    view.className = "";
    const p = document.createElement("p");
    p.className = "empty";
    p.textContent = err.message || "The car record did not load.";
    view.replaceChildren(p);
    document.documentElement.dataset.ready = "1";
  }
}

let swipe = null;
document.addEventListener("touchstart", (ev) => {
  const t = ev.changedTouches[0];
  swipe = t.clientX <= 28 ? { x: t.clientX, y: t.clientY } : null;
}, { passive: true });
document.addEventListener("touchend", (ev) => {
  if (!swipe) return;
  const t = ev.changedTouches[0];
  const dx = t.clientX - swipe.x;
  const dy = t.clientY - swipe.y;
  swipe = null;
  if (dx > 72 && Math.abs(dy) < 48) back();
}, { passive: true });
document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape") back();
});

document.getElementById("rail-nav").innerHTML = navHtml();
document.getElementById("tabs").innerHTML = navHtml();
document.getElementById("back").addEventListener("click", back);
window.addEventListener("hashchange", render);
render();
