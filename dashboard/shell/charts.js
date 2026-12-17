function finite(v) {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function clamp(t, a, b) {
  return Math.min(b, Math.max(a, t));
}

function nearest(points, t) {
  let best = null;
  let bd = Infinity;
  points.forEach((p) => {
    const d = Math.abs(p.t - t);
    if (d < bd) { bd = d; best = p; }
  });
  return best ? { point: best, dt: bd } : null;
}

export function mountRoute(el, points, cursorT) {
  if (!points || points.length < 2) {
    el.innerHTML = '<p class="sub">No relative trace on this drive.</p>';
    return { setCursor() {} };
  }
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  points.forEach((p) => {
    minX = Math.min(minX, p.x); maxX = Math.max(maxX, p.x);
    minY = Math.min(minY, p.y); maxY = Math.max(maxY, p.y);
  });
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const span = Math.max(maxX - minX, maxY - minY, 1);
  const x0 = cx - span / 2;
  const y0 = cy - span / 2;
  const W = 1000;
  const pad = 46;
  const mapX = (x) => pad + ((x - x0) / span) * (W - pad * 2);
  const mapY = (y) => pad + ((y0 + span - y) / span) * (W - pad * 2);
  const d = points.map((p, i) => (i ? "L" : "M") + mapX(p.x).toFixed(1) + " " + mapY(p.y).toFixed(1)).join(" ");
  el.innerHTML = '<svg viewBox="0 0 1000 1000" role="img" aria-label="Route in relative metres">'
    + '<path d="' + d + '" fill="none" stroke="#0f6e56" stroke-width="16" stroke-linejoin="round" stroke-linecap="round"/>'
    + '<circle id="rdot" r="22" fill="#c4552a" stroke="#fffdf9" stroke-width="8"/>'
    + '<text x="40" y="70" fill="#8a7e72" font-size="42" font-family="IBM Plex Mono, monospace">N</text>'
    + '</svg>'
    + '<div class="legend"><span class="chip calculated">calculated</span><span class="chip">relative m · ' + Math.round(span) + ' m across</span></div>';
  const dot = el.querySelector("#rdot");
  function setCursor(t) {
    const hit = nearest(points, t) || { point: points[0] };
    dot.setAttribute("cx", mapX(hit.point.x).toFixed(1));
    dot.setAttribute("cy", mapY(hit.point.y).toFixed(1));
  }
  setCursor(cursorT);
  return { setCursor };
}

export function mountTime(el, spec) {
  const domain = spec.domain || { t0: 0, t1: 1 };
  const span = Math.max(1e-6, domain.t1 - domain.t0);
  let t = clamp(finite(spec.cursorT) == null ? domain.t0 : spec.cursorT, domain.t0, domain.t1);
  el.tabIndex = 0;
  el.setAttribute("role", "slider");
  el.setAttribute("aria-label", spec.label || "Time");
  el.setAttribute("aria-valuemin", "0");
  el.setAttribute("aria-valuemax", "100");
  function xOf(time) {
    return 36 + ((time - domain.t0) / span) * 928;
  }
  function tOf(clientX) {
    const rect = el.querySelector("svg").getBoundingClientRect();
    const x = ((clientX - rect.left) / Math.max(1, rect.width)) * 1000;
    return clamp(domain.t0 + ((x - 36) / 928) * span, domain.t0, domain.t1);
  }
  function frame() {
    const series = (spec.series || []).filter((s) => s.points && s.points.length);
    const axes = { l: [], r: [] };
    series.forEach((s) => {
      s.points.forEach((p) => { if (finite(p.v) != null) axes[s.axis === "r" ? "r" : "l"].push(p.v); });
    });
    function scale(side) {
      const xs = axes[side];
      if (!xs.length) return () => 120;
      let lo = Math.min(...xs);
      let hi = Math.max(...xs);
      if (lo === hi) { lo -= 1; hi += 1; }
      const pad = (hi - lo) * 0.12;
      lo -= pad; hi += pad;
      if (spec.zero && lo > 0) lo = 0;
      if (spec.zero && hi < 0) hi = 0;
      return (v) => 16 + (1 - (v - lo) / (hi - lo)) * 168;
    }
    const yL = scale("l");
    const yR = scale("r");
    let body = "";
    if (spec.zero && axes.l.length) {
      const y0 = yL(0);
      body += '<line x1="36" x2="964" y1="' + y0.toFixed(1) + '" y2="' + y0.toFixed(1) + '" stroke="#e6dccf" stroke-width="2"/>';
    }
    series.forEach((s) => {
      const y = s.axis === "r" ? yR : yL;
      const pts = s.points;
      if (pts.length >= 2) {
        const d = pts.map((p, i) => (i ? "L" : "M") + xOf(p.t).toFixed(1) + " " + y(p.v).toFixed(1)).join(" ");
        body += '<path d="' + d + '" fill="none" stroke="' + s.color + '" stroke-width="' + (s.width || 3) + '" stroke-linejoin="round" stroke-linecap="round"/>';
      }
      if (s.dots) {
        pts.forEach((p) => {
          body += '<circle cx="' + xOf(p.t).toFixed(1) + '" cy="' + y(p.v).toFixed(1) + '" r="7" fill="' + s.color + '"/>';
        });
      }
    });
    const cx = xOf(t);
    body += '<line x1="' + cx.toFixed(1) + '" x2="' + cx.toFixed(1) + '" y1="12" y2="188" stroke="#c4552a" stroke-width="2"/>';
    body += '<circle cx="' + cx.toFixed(1) + '" cy="188" r="6" fill="#c4552a"/>';
    el.innerHTML = '<svg viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden="true">' + body + "</svg>"
      + '<div class="readout"><b></b><span></span></div>';
    const info = spec.describe ? spec.describe(t) : { value: "", note: "" };
    el.querySelector(".readout b").textContent = info.value || "";
    el.querySelector(".readout span").textContent = info.note || "";
    el.setAttribute("aria-valuenow", String(Math.round(((t - domain.t0) / span) * 100)));
    if (spec.onCursor) spec.onCursor(t);
  }
  function move(clientX) {
    t = tOf(clientX);
    frame();
  }
  el.addEventListener("pointerdown", (e) => {
    el.setPointerCapture(e.pointerId);
    move(e.clientX);
  });
  el.addEventListener("pointermove", (e) => {
    if (e.buttons || e.pointerType !== "mouse") move(e.clientX);
    else if (e.pointerType === "mouse") move(e.clientX);
  });
  el.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    e.stopPropagation();
    t = clamp(t + (e.key === "ArrowRight" ? 1 : -1) * span * 0.02, domain.t0, domain.t1);
    frame();
  });
  frame();
  return { set(time) { t = clamp(time, domain.t0, domain.t1); frame(); } };
}

export function nearestPoint(points, t) {
  return nearest(points, t);
}
