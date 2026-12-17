function finite(v) {
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

export function paintGraph(canvas, spec) {
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = Math.max(1, canvas.clientWidth || spec.width || 320);
  const h = Math.max(1, canvas.clientHeight || spec.height || 148);
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const g = canvas.getContext("2d");
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  const right = (spec.series || []).some((s) => s.axis === "r");
  const pad = { l: 46, r: right ? 48 : 14, t: 14, b: 22 };
  const t0 = finite(spec.t0);
  const t1 = finite(spec.t1);
  const spanT = t1 != null && t0 != null && t1 > t0 ? t1 - t0 : 1;
  const X = (t) => pad.l + ((t - (t0 || 0)) / spanT) * (w - pad.l - pad.r);
  const axes = { l: null, r: null };
  (spec.series || []).forEach((s) => {
    const axis = s.axis === "r" ? "r" : "l";
    s.pts.forEach((p) => {
      const v = finite(p[1]);
      if (v == null) return;
      if (!axes[axis]) axes[axis] = { min: v, max: v };
      axes[axis].min = Math.min(axes[axis].min, v);
      axes[axis].max = Math.max(axes[axis].max, v);
    });
  });
  ["l", "r"].forEach((k) => {
    const a = axes[k];
    if (!a) return;
    if (a.max === a.min) {
      a.min -= 1;
      a.max += 1;
    }
    const padV = (a.max - a.min) * 0.12;
    a.min -= padV;
    a.max += padV;
  });
  const Y = (axis, v) => {
    const a = axes[axis] || { min: 0, max: 1 };
    return pad.t + (1 - (v - a.min) / (a.max - a.min || 1)) * (h - pad.t - pad.b);
  };
  g.strokeStyle = "rgba(255,255,255,.08)";
  g.lineWidth = 1;
  g.font = "10px 'IBM Plex Mono', ui-monospace, monospace";
  for (let i = 0; i <= 3; i++) {
    const y = pad.t + ((h - pad.t - pad.b) * i) / 3;
    g.beginPath();
    g.moveTo(pad.l, y);
    g.lineTo(w - pad.r, y);
    g.stroke();
  }
  function ticks(axis, side) {
    const a = axes[axis];
    if (!a) return;
    g.fillStyle = "rgba(210,220,230,.72)";
    g.textAlign = side === "r" ? "left" : "right";
    for (let i = 0; i <= 3; i++) {
      const v = a.max - ((a.max - a.min) * i) / 3;
      const y = pad.t + ((h - pad.t - pad.b) * i) / 3;
      g.fillText(v.toFixed(v >= 100 || v <= -10 ? 0 : 1), side === "r" ? w - pad.r + 6 : pad.l - 6, y + 3);
    }
  }
  ticks("l", "l");
  ticks("r", "r");
  (spec.series || []).forEach((s) => {
    const axis = s.axis === "r" ? "r" : "l";
    const pts = s.pts.filter((p) => finite(p[0]) != null && finite(p[1]) != null);
    if (pts.length < 1) return;
    g.beginPath();
    pts.forEach((p, i) => {
      const x = X(p[0]);
      const y = Y(axis, p[1]);
      if (i) g.lineTo(x, y);
      else g.moveTo(x, y);
    });
    g.strokeStyle = s.color || "#5ff0d8";
    g.lineWidth = s.width || 2;
    g.stroke();
    if (s.dots) {
      pts.forEach((p) => {
        g.beginPath();
        g.fillStyle = p[2] === false ? "#ff8b6a" : (s.color || "#5ff0d8");
        g.arc(X(p[0]), Y(axis, p[1]), 4.5, 0, Math.PI * 2);
        g.fill();
      });
    }
  });
  (spec.marks || []).forEach((m) => {
    const x = X(m.t);
    g.strokeStyle = m.color || "#ff8b6a";
    g.setLineDash([3, 3]);
    g.beginPath();
    g.moveTo(x, pad.t);
    g.lineTo(x, h - pad.b);
    g.stroke();
    g.setLineDash([]);
  });
  if (spec.cursor != null && finite(spec.cursor) != null) {
    const x = X(spec.cursor);
    g.strokeStyle = "#f4f7fb";
    g.lineWidth = 1.5;
    g.beginPath();
    g.moveTo(x, pad.t);
    g.lineTo(x, h - pad.b);
    g.stroke();
    g.fillStyle = "#f4f7fb";
    g.beginPath();
    g.arc(x, pad.t + 4, 3, 0, Math.PI * 2);
    g.fill();
  }
  if (t0 != null && t1 != null) {
    g.fillStyle = "rgba(210,220,230,.55)";
    g.textAlign = "left";
    g.fillText(axisLabel(t0, spec.unit), pad.l, h - 6);
    g.textAlign = "right";
    g.fillText(axisLabel(t1, spec.unit), w - pad.r, h - 6);
  }
  canvas._hit = { t0: t0 || 0, t1: t1 == null ? (t0 || 0) + 1 : t1, pad, w };
}

function axisLabel(t, unit) {
  if (unit === "min") return Math.round(t) + " min";
  const s = Math.max(0, Math.round(t));
  const m = Math.floor(s / 60);
  return m + ":" + String(s % 60).padStart(2, "0");
}

export function timeAt(canvas, clientX) {
  const hit = canvas._hit;
  if (!hit) return null;
  const rect = canvas.getBoundingClientRect();
  const x = clientX - rect.left;
  const inner = hit.w - hit.pad.l - hit.pad.r;
  const u = (x - hit.pad.l) / (inner || 1);
  const clamped = Math.min(1, Math.max(0, u));
  return hit.t0 + clamped * (hit.t1 - hit.t0);
}

export function nearest(pts, t) {
  let best = null;
  let dist = Infinity;
  pts.forEach((p) => {
    const d = Math.abs(p[0] - t);
    if (d < dist) {
      dist = d;
      best = p;
    }
  });
  return best;
}
