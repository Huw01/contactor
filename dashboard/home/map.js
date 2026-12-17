import { tilesNote } from "./copy.js";

const registered = { ok: false };

async function kit() {
  const maplibregl = await import("/vendor/maplibre/maplibre-gl.mjs");
  const pm = await import("/vendor/pmtiles/index.js");
  const base = await import("/vendor/basemaps/index.js");
  if (!registered.ok) {
    const protocol = new pm.Protocol();
    maplibregl.addProtocol("pmtiles", protocol.tile);
    registered.ok = true;
  }
  return { maplibregl, layers: base.layers, namedFlavor: base.namedFlavor };
}

function styleFor(flavor, tileName) {
  const dark = flavor !== "light";
  const bg = dark ? "#10141b" : "#e7edf4";
  const grid = dark ? "rgba(255,255,255,.14)" : "rgba(20,28,38,.18)";
  if (!tileName) {
    return {
      version: 8,
      sources: {},
      layers: [{ id: "bg", type: "background", paint: { "background-color": bg } }],
      glyphs: `${location.origin}/vendor/assets/fonts/{fontstack}/{range}.pbf`,
    };
  }
  return {
    version: 8,
    glyphs: `${location.origin}/vendor/assets/fonts/{fontstack}/{range}.pbf`,
    sprite: `${location.origin}/vendor/assets/sprites/v4/${dark ? "dark" : "light"}`,
    sources: {
      protomaps: {
        type: "vector",
        url: `pmtiles://${location.origin}/tiles/${tileName}`,
        attribution: "© OpenStreetMap contributors · Protomaps (self-hosted)",
      },
    },
    layers: null,
    _grid: grid,
  };
}

function localFonts(layers) {
  const walk = (v) => {
    if (Array.isArray(v)) return v.map(walk);
    if (v && typeof v === "object") {
      const out = {};
      Object.keys(v).forEach((k) => { out[k] = walk(v[k]); });
      return out;
    }
    if (v === "Noto Sans Italic" || v === "Noto Sans Devanagari Regular v1") return "Noto Sans Regular";
    return v;
  };
  return walk(layers);
}

export async function mountMap(el, opts) {
  const flavor = opts.flavor || "dark";
  const tileName = opts.tiles || "";
  let map = null;
  let destroyed = false;
  const canvas = document.createElement("canvas");
  canvas.className = "fallback";
  el.appendChild(canvas);
  const note = document.createElement("div");
  note.className = "mapnote";
  el.appendChild(note);
  const drawFallback = (data) => {
    const w = el.clientWidth || 300;
    const h = el.clientHeight || 200;
    const dpr = Math.min(devicePixelRatio || 1, 2);
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    canvas.style.width = "100%";
    canvas.style.height = "100%";
    const g = canvas.getContext("2d");
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    const dark = flavor !== "light";
    g.fillStyle = dark ? "#10141b" : "#e7edf4";
    g.fillRect(0, 0, w, h);
    const pts = collect(data);
    note.textContent = tilesNote(Boolean(tileName), Boolean(data && data.hidden));
    if (!pts.length) return;
    const b = bounds(pts);
    const project = (ll) => {
      const x = 16 + ((ll[0] - b.minX) / b.sx) * (w - 32);
      const y = h - 16 - ((ll[1] - b.minY) / b.sy) * (h - 32);
      return [x, y];
    };
    g.strokeStyle = dark ? "rgba(255,255,255,.16)" : "rgba(20,28,38,.16)";
    g.lineWidth = 1;
    for (let i = 1; i < 6; i += 1) {
      g.beginPath();
      g.moveTo((w / 6) * i, 8);
      g.lineTo((w / 6) * i, h - 8);
      g.moveTo(8, (h / 6) * i);
      g.lineTo(w - 8, (h / 6) * i);
      g.stroke();
    }
    (data.tracks || []).forEach((t) => {
      if (!t.points || t.points.length < 2) return;
      g.beginPath();
      t.points.forEach((p, i) => {
        const [x, y] = project([p.lon, p.lat]);
        if (i) g.lineTo(x, y);
        else g.moveTo(x, y);
      });
      g.strokeStyle = t.color || "#5ff0d8";
      g.lineWidth = opts.small ? 2 : 3;
      g.stroke();
    });
    (data.charges || []).forEach((c) => {
      if (!c.location) return;
      const [x, y] = project([c.location.lon, c.location.lat]);
      g.fillStyle = "#ffc15a";
      g.beginPath();
      g.arc(x, y, opts.small ? 4 : 6, 0, Math.PI * 2);
      g.fill();
    });
    if (data.car) {
      const [x, y] = project([data.car.lon, data.car.lat]);
      g.strokeStyle = data.driving ? "#6fb4ff" : "#c7d0dc";
      g.lineWidth = 3;
      g.beginPath();
      g.arc(x, y, opts.small ? 6 : 9, 0, Math.PI * 2);
      g.stroke();
      g.fillStyle = data.driving ? "#6fb4ff" : "#f4f7fb";
      g.beginPath();
      g.arc(x, y, opts.small ? 3 : 4, 0, Math.PI * 2);
      g.fill();
    }
  };
  let data = { tracks: [], charges: [], car: null, hidden: false, driving: false };
  let lib = null;
  let markers = [];
  drawFallback(data);
  const fit = () => {
    if (!map) return;
    const pts = collect(data);
    if (!pts.length) return;
    const b = bounds(pts);
    if (!Number.isFinite(b.minX)) return;
    map.fitBounds([[b.minX, b.minY], [b.maxX, b.maxY]], { padding: opts.small ? 16 : fitPad(), duration: 0, maxZoom: 15 });
  };
  if (tileName) {
    try {
      const loaded = await kit();
      lib = loaded.maplibregl;
      if (destroyed) return { update() {}, resize() {}, destroy() {} };
      const spec = styleFor(flavor, tileName);
      spec.layers = localFonts(loaded.layers("protomaps", loaded.namedFlavor(flavor === "light" ? "light" : "dark"), { lang: "en" }));
      canvas.remove();
      note.textContent = tilesNote(true, false);
      map = new lib.Map({
        container: el,
        style: spec,
        center: opts.center || [0, 0],
        zoom: opts.zoom || 11,
        attributionControl: { compact: true },
        interactive: !opts.small,
      });
      map.on("load", () => { paintLayers(map, data, opts.small, lib, markers); fit(); });
    } catch (e) {
      note.textContent = tilesNote(false, false);
    }
  }
  function update(next) {
    data = next;
    note.textContent = tilesNote(Boolean(map), Boolean(data && data.hidden));
    if (map && map.isStyleLoaded()) {
      markers.forEach((m) => m.remove());
      markers = [];
      paintLayers(map, data, opts.small, lib, markers);
      fit();
    } else if (!map) drawFallback(data);
  }
  return {
    update,
    resize() { if (map) map.resize(); else drawFallback(data); },
    destroy() { destroyed = true; if (map) map.remove(); },
    canvas,
  };
}

function fitPad() {
  return window.innerWidth < 760
    ? { top: 70, bottom: Math.round(window.innerHeight * 0.42), left: 24, right: 24 }
    : { top: 80, bottom: 40, left: 40, right: 380 };
}

function collect(data) {
  const pts = [];
  (data.tracks || []).forEach((t) => (t.points || []).forEach((p) => pts.push([p.lon, p.lat])));
  (data.charges || []).forEach((c) => { if (c.location) pts.push([c.location.lon, c.location.lat]); });
  if (data.car) pts.push([data.car.lon, data.car.lat]);
  return pts;
}

function bounds(pts) {
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  pts.forEach(([x, y]) => { minX = Math.min(minX, x); minY = Math.min(minY, y); maxX = Math.max(maxX, x); maxY = Math.max(maxY, y); });
  if (!Number.isFinite(minX)) return { minX: 0, minY: 0, sx: 1, sy: 1, maxX: 1, maxY: 1 };
  const padX = Math.max((maxX - minX) * 0.15, 0.01);
  const padY = Math.max((maxY - minY) * 0.15, 0.01);
  return { minX: minX - padX, minY: minY - padY, maxX: maxX + padX, maxY: maxY + padY, sx: (maxX - minX + padX * 2) || 1, sy: (maxY - minY + padY * 2) || 1 };
}

const COLORS = ["#5ff0d8", "#6fb4ff", "#c39bff"];

function paintLayers(map, data, small, maplibregl, markers) {
  const features = (data.tracks || []).map((t, i) => ({
    type: "Feature",
    properties: { color: COLORS[i % COLORS.length], alias: t.alias },
    geometry: { type: "LineString", coordinates: (t.points || []).map((p) => [p.lon, p.lat]) },
  })).filter((f) => f.geometry.coordinates.length > 1);
  const fc = { type: "FeatureCollection", features };
  if (map.getSource("tracks")) map.getSource("tracks").setData(fc);
  else {
    map.addSource("tracks", { type: "geojson", data: fc });
    map.addLayer({ id: "tracks", type: "line", source: "tracks", paint: { "line-color": ["get", "color"], "line-width": small ? 2 : 3.5 }, layout: { "line-cap": "round", "line-join": "round" } });
  }
  if (!maplibregl || !markers) return;
  if (data.car && Number.isFinite(data.car.lon) && Number.isFinite(data.car.lat)) {
    const el = document.createElement("div");
    const phase = String(data.car.phase || (data.driving ? "driving" : "parked")).toLowerCase();
    el.className = `mk ${phase}`;
    markers.push(new maplibregl.Marker({ element: el }).setLngLat([data.car.lon, data.car.lat]).addTo(map));
  }
  (data.charges || []).forEach((c) => {
    if (!c.location || !Number.isFinite(c.location.lon) || !Number.isFinite(c.location.lat)) return;
    const el = document.createElement("div");
    el.className = "mkc";
    markers.push(new maplibregl.Marker({ element: el }).setLngLat([c.location.lon, c.location.lat]).addTo(map));
  });
}
