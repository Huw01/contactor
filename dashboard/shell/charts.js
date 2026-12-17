const cleanups = [];

export function resetCharts() {
  while (cleanups.length) cleanups.pop()();
}

export function Cursor() {
  let t = null;
  const fns = new Set();
  return {
    get: () => t,
    set(v) {
      if (v == null || Number.isNaN(v) || v === t) return;
      t = v;
      fns.forEach((fn) => fn(t));
    },
    sub(fn) {
      fns.add(fn);
      return () => fns.delete(fn);
    },
  };
}

export function nearest(points, t) {
  let best = null;
  let dist = Infinity;
  for (const p of points) {
    const d = Math.abs(p.t - t);
    if (d < dist) {
      dist = d;
      best = p;
    }
  }
  return best;
}

function surface(canvas) {
  const rect = canvas.getBoundingClientRect();
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = Math.max(1, rect.width);
  const h = Math.max(1, rect.height);
  const pw = Math.round(w * dpr);
  const ph = Math.round(h * dpr);
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw;
    canvas.height = ph;
  }
  const g = canvas.getContext("2d");
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { g, w, h };
}

function tick(v) {
  const a = Math.abs(v);
  if (a >= 100) return String(Math.round(v));
  return v.toFixed(a >= 10 ? 1 : 1);
}

function watch(canvas, draw) {
  const ro = new ResizeObserver(draw);
  ro.observe(canvas);
  cleanups.push(() => ro.disconnect());
  draw();
}

export function mountLine(canvas, opts) {
  const pts = (opts.points || []).filter((p) => Number.isFinite(p.t) && Number.isFinite(p.v));
  const drawEmpty = (text) => {
    const paint = () => {
      const { g, w, h } = surface(canvas);
      g.clearRect(0, 0, w, h);
      g.fillStyle = "#6e675d";
      g.font = "13px Segoe UI, system-ui, sans-serif";
      g.fillText(text, 12, h / 2);
    };
    watch(canvas, paint);
  };
  if (!pts.length) {
    drawEmpty("No samples");
    return;
  }
  const pad = { l: 46, r: 14, t: 16, b: 22 };
  let x0 = opts.x0;
  let x1 = opts.x1;
  if (x0 == null) x0 = Math.min(...pts.map((p) => p.t));
  if (x1 == null) x1 = Math.max(...pts.map((p) => p.t));
  if (!(x1 > x0)) x1 = x0 + 1;
  const visible = pts.filter((p) => p.t >= x0 && p.t <= x1);
  const ys = (visible.length ? visible : pts).map((p) => p.v);
  let y0 = opts.y0 != null ? opts.y0 : Math.min(...ys);
  let y1 = opts.y1 != null ? opts.y1 : Math.max(...ys);
  if (!(y1 > y0)) {
    y0 -= 1;
    y1 += 1;
  }
  const span = y1 - y0;
  if (opts.y0 == null) y0 -= span * 0.1;
  if (opts.y1 == null) y1 += span * 0.12;

  const paint = () => {
    const { g, w, h } = surface(canvas);
    g.clearRect(0, 0, w, h);
    const iw = Math.max(1, w - pad.l - pad.r);
    const ih = Math.max(1, h - pad.t - pad.b);
    const X = (t) => pad.l + ((t - x0) / (x1 - x0)) * iw;
    const Y = (v) => pad.t + (1 - (v - y0) / (y1 - y0)) * ih;
    g.font = "11px Segoe UI, system-ui, sans-serif";
    g.fillStyle = "#6e675d";
    g.strokeStyle = "rgba(28,25,21,.08)";
    g.lineWidth = 1;
    for (let i = 0; i < 3; i += 1) {
      const v = y0 + ((y1 - y0) * i) / 2;
      const y = Y(v);
      g.beginPath();
      g.moveTo(pad.l, y);
      g.lineTo(w - pad.r, y);
      g.stroke();
      g.fillText(tick(v), 4, y + 3);
    }
    if (opts.zero && y0 < 0 && y1 > 0) {
      g.strokeStyle = "rgba(28,25,21,.28)";
      g.beginPath();
      g.moveTo(pad.l, Y(0));
      g.lineTo(w - pad.r, Y(0));
      g.stroke();
    }
    g.save();
    g.beginPath();
    g.rect(pad.l, pad.t, iw, ih);
    g.clip();
    const sparse = opts.dots && pts.length < 12;
    if (!sparse) {
      g.beginPath();
      let moved = false;
      pts.forEach((p) => {
        const x = X(p.t);
        const y = Y(p.v);
        if (!moved) {
          g.moveTo(x, y);
          moved = true;
        } else g.lineTo(x, y);
      });
      g.strokeStyle = opts.color || "#1c1915";
      g.lineWidth = 2;
      g.lineJoin = "round";
      g.stroke();
    }
    if (opts.dots || pts.length < 12) {
      g.fillStyle = opts.color || "#1c1915";
      pts.forEach((p) => {
        if (p.t < x0 || p.t > x1) return;
        g.beginPath();
        g.arc(X(p.t), Y(p.v), 4, 0, Math.PI * 2);
        g.fill();
      });
    }
    g.restore();
    const t = opts.cursor ? opts.cursor.get() : null;
    if (t != null) {
      const x = Math.max(pad.l, Math.min(w - pad.r, X(t)));
      g.strokeStyle = "#e39b3b";
      g.lineWidth = 1.5;
      g.beginPath();
      g.moveTo(x, pad.t);
      g.lineTo(x, pad.t + ih);
      g.stroke();
      const p = nearest(pts, t);
      if (p) {
        g.fillStyle = "#fffdf9";
        g.strokeStyle = "#e39b3b";
        g.lineWidth = 2;
        g.beginPath();
        g.arc(Math.max(pad.l, Math.min(w - pad.r, X(p.t))), Math.max(pad.t, Math.min(pad.t + ih, Y(p.v))), 5, 0, Math.PI * 2);
        g.fill();
        g.stroke();
      }
    }
  };
  watch(canvas, paint);
  if (!opts.cursor) return;
  cleanups.push(opts.cursor.sub(paint));
  const pick = (ev) => {
    const rect = canvas.getBoundingClientRect();
    const iw = Math.max(1, rect.width - pad.l - pad.r);
    let frac = (ev.clientX - rect.left - pad.l) / iw;
    frac = Math.max(0, Math.min(1, frac));
    const t = x0 + frac * (x1 - x0);
    const p = nearest(pts, t);
    if (p) opts.cursor.set(p.t);
  };
  const down = (ev) => {
    if (canvas.setPointerCapture) canvas.setPointerCapture(ev.pointerId);
    pick(ev);
  };
  const move = (ev) => {
    if (ev.pointerType === "mouse" || ev.buttons) pick(ev);
  };
  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  cleanups.push(() => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
  });
}

export function mountRoute(canvas, opts) {
  const pts = (opts.samples || []).filter((s) => Number.isFinite(s.x_m) && Number.isFinite(s.y_m) && Number.isFinite(s.t_s));
  const paintEmpty = () => {
    const { g, w, h } = surface(canvas);
    g.clearRect(0, 0, w, h);
    g.fillStyle = "#6e675d";
    g.font = "13px Segoe UI, system-ui, sans-serif";
    g.fillText("Route withheld", 12, h / 2);
  };
  if (pts.length < 2) {
    watch(canvas, paintEmpty);
    return;
  }
  const paint = () => {
    const { g, w, h } = surface(canvas);
    g.clearRect(0, 0, w, h);
    const pad = 28;
    const xs = pts.map((p) => p.x_m);
    const ys = pts.map((p) => p.y_m);
    const minX = Math.min(...xs);
    const maxX = Math.max(...xs);
    const minY = Math.min(...ys);
    const maxY = Math.max(...ys);
    const dx = Math.max(1, maxX - minX);
    const dy = Math.max(1, maxY - minY);
    const iw = Math.max(1, w - pad * 2);
    const ih = Math.max(1, h - pad * 2);
    const scale = Math.min(iw / dx, ih / dy);
    const ox = pad + (iw - dx * scale) / 2;
    const oy = pad + (ih - dy * scale) / 2;
    const X = (x) => ox + (x - minX) * scale;
    const Y = (y) => oy + (maxY - y) * scale;
    g.strokeStyle = "rgba(28,25,21,.06)";
    g.lineWidth = 1;
    for (let i = 1; i < 4; i += 1) {
      g.beginPath();
      g.moveTo(pad, pad + (ih * i) / 4);
      g.lineTo(w - pad, pad + (ih * i) / 4);
      g.moveTo(pad + (iw * i) / 4, pad);
      g.lineTo(pad + (iw * i) / 4, h - pad);
      g.stroke();
    }
    g.beginPath();
    pts.forEach((p, i) => {
      const x = X(p.x_m);
      const y = Y(p.y_m);
      if (i) g.lineTo(x, y);
      else g.moveTo(x, y);
    });
    g.strokeStyle = "#1c1915";
    g.lineWidth = 2.4;
    g.lineJoin = "round";
    g.stroke();
    g.fillStyle = "#1d7a4a";
    g.beginPath();
    g.arc(X(pts[0].x_m), Y(pts[0].y_m), 4, 0, Math.PI * 2);
    g.fill();
    const t = opts.cursor ? opts.cursor.get() : null;
    const hit = t == null ? pts[Math.floor(pts.length / 2)] : nearest(pts.map((p) => ({ t: p.t_s, v: 0, p })), t);
    const sample = hit && hit.p ? hit.p : hit;
    if (sample && Number.isFinite(sample.x_m)) {
      g.fillStyle = "#fffdf9";
      g.strokeStyle = "#e39b3b";
      g.lineWidth = 2;
      g.beginPath();
      g.arc(X(sample.x_m), Y(sample.y_m), 6, 0, Math.PI * 2);
      g.fill();
      g.stroke();
    }
  };
  watch(canvas, paint);
  if (!opts.cursor) return;
  cleanups.push(opts.cursor.sub(paint));
  const pick = (ev) => {
    const rect = canvas.getBoundingClientRect();
    const pad = 28;
    const w = rect.width;
    const h = rect.height;
    const xs = pts.map((p) => p.x_m);
    const ys = pts.map((p) => p.y_m);
    const minX = Math.min(...xs);
    const maxX = Math.max(...xs);
    const minY = Math.min(...ys);
    const maxY = Math.max(...ys);
    const dx = Math.max(1, maxX - minX);
    const dy = Math.max(1, maxY - minY);
    const iw = Math.max(1, w - pad * 2);
    const ih = Math.max(1, h - pad * 2);
    const scale = Math.min(iw / dx, ih / dy);
    const ox = pad + (iw - dx * scale) / 2;
    const oy = pad + (ih - dy * scale) / 2;
    const mx = ev.clientX - rect.left;
    const my = ev.clientY - rect.top;
    let best = pts[0];
    let dist = Infinity;
    for (const p of pts) {
      const x = ox + (p.x_m - minX) * scale;
      const y = oy + (maxY - p.y_m) * scale;
      const d = (x - mx) ** 2 + (y - my) ** 2;
      if (d < dist) {
        dist = d;
        best = p;
      }
    }
    opts.cursor.set(best.t_s);
  };
  const down = (ev) => {
    if (canvas.setPointerCapture) canvas.setPointerCapture(ev.pointerId);
    pick(ev);
  };
  const move = (ev) => {
    if (ev.pointerType === "mouse" || ev.buttons) pick(ev);
  };
  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  cleanups.push(() => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
  });
}

export function spark(values, color) {
  const nums = (values || []).filter((v) => Number.isFinite(v));
  if (nums.length < 2) return "";
  const min = Math.min(...nums);
  const max = Math.max(...nums);
  const span = max - min || 1;
  const w = 96;
  const h = 28;
  const d = nums
    .map((v, i) => {
      const x = (i / (nums.length - 1)) * w;
      const y = h - 3 - ((v - min) / span) * (h - 6);
      return `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`;
    })
    .join(" ");
  return `<svg class="spark" viewBox="0 0 ${w} ${h}" aria-hidden="true"><path d="${d}" fill="none" stroke="${color}" stroke-width="1.7" stroke-linejoin="round" stroke-linecap="round"/></svg>`;
}
