const NS = "http://www.w3.org/2000/svg";

function svgEl(name, attrs) {
  const node = document.createElementNS(NS, name);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, String(value));
  return node;
}

function finite(v) {
  return typeof v === "number" && Number.isFinite(v);
}

function yOf(min, max, top, height, v) {
  let lo = min;
  let hi = max;
  if (lo === hi) {
    lo -= 1;
    hi += 1;
  }
  const p = (v - lo) / (hi - lo);
  return top + height - p * height;
}

function pathOf(points, xOf, yMap) {
  let d = "";
  for (const point of points) {
    if (!finite(point.t) || !finite(point.v)) continue;
    const x = xOf(point.t);
    const y = yMap(point.v);
    d += (d ? "L" : "M") + x.toFixed(2) + " " + y.toFixed(2) + " ";
  }
  return d.trim();
}

function clientToSvg(svg, event) {
  const pt = svg.createSVGPoint();
  pt.x = event.clientX;
  pt.y = event.clientY;
  const ctm = svg.getScreenCTM();
  if (!ctm) return null;
  return pt.matrixTransform(ctm.inverse());
}

export function mountSplit(host, top, bottom, cursorT, onPick) {
  host.replaceChildren();
  const specs = [top, bottom].filter((spec) => spec && (spec.points || []).some((p) => finite(p.t) && finite(p.v)));
  const points = specs.flatMap((spec) => spec.points).filter((p) => finite(p.t) && finite(p.v));
  if (points.length < 2) {
    host.append(note((top && top.empty) || "No samples for this chart."));
    return { setCursor() {} };
  }
  const t0 = Math.min(...points.map((p) => p.t));
  const t1 = Math.max(...points.map((p) => p.t));
  const width = 640;
  const height = specs.length > 1 ? 248 : 220;
  const padL = 48;
  const padR = 14;
  const gap = 22;
  const topY = 18;
  const pane = specs.length > 1 ? 96 : 176;
  const svg = svgEl("svg", {
    viewBox: "0 0 " + width + " " + height,
    class: "chart",
    role: "img",
    "aria-label": specs.map((spec) => spec.label).filter(Boolean).join(" and "),
  });
  const xOf = (t) => {
    const span = t1 - t0 || 1;
    return padL + ((t - t0) / span) * (width - padL - padR);
  };
  const panes = specs.map((spec, index) => ({ spec, y: topY + index * (pane + gap) }));
  const cursorBits = [];
  for (const paneSpec of panes) {
    const vals = (paneSpec.spec.points || []).map((p) => p.v).filter(finite);
    const min = vals.length ? Math.min(...vals) : 0;
    const max = vals.length ? Math.max(...vals) : 1;
    const mapY = (v) => yOf(min, max, paneSpec.y, pane, v);
    svg.append(svgEl("line", {
      x1: padL, x2: width - padR, y1: paneSpec.y + pane, y2: paneSpec.y + pane, class: "axis",
    }));
    const d = pathOf(paneSpec.spec.points || [], xOf, mapY);
    if (d) svg.append(svgEl("path", { d, class: "series " + (paneSpec.spec.tone || "a") }));
    for (const point of paneSpec.spec.points || []) {
      if (!point.hollow || !finite(point.t) || !finite(point.v)) continue;
      svg.append(svgEl("circle", {
        cx: xOf(point.t).toFixed(2),
        cy: mapY(point.v).toFixed(2),
        r: 3.2,
        class: "hollow",
      }));
    }
    const title = (paneSpec.spec.label ? paneSpec.spec.label + " · " : "") + (paneSpec.spec.unit || "");
    if (title.trim()) {
      const widthGuess = Math.min(320, 10 + title.length * 5.4);
      svg.append(svgEl("rect", {
        x: padL - 2,
        y: paneSpec.y + 2,
        width: widthGuess.toFixed(0),
        height: 15,
        rx: 3,
        class: "labelfill",
      }));
      const label = svgEl("text", { x: padL + 2, y: paneSpec.y + 13, class: "ax" });
      label.textContent = title;
      svg.append(label);
    }
    const dot = svgEl("circle", { r: 4.5, class: "dot " + (paneSpec.spec.tone || "a") });
    svg.append(dot);
    cursorBits.push({ spec: paneSpec.spec, mapY, dot });
  }
  const line = svgEl("line", { y1: topY, y2: topY + specs.length * pane + (specs.length - 1) * gap, class: "cursor" });
  svg.append(line);
  const hit = svgEl("rect", { x: 0, y: 0, width, height, class: "hit" });
  svg.append(hit);
  const snap = (t) => {
    let best = points[0];
    let gap = Infinity;
    for (const point of points) {
      const d = Math.abs(point.t - t);
      if (d < gap) {
        gap = d;
        best = point;
      }
    }
    return best.t;
  };
  const place = (t) => {
    const x = xOf(snap(t));
    line.setAttribute("x1", x.toFixed(2));
    line.setAttribute("x2", x.toFixed(2));
    for (const bit of cursorBits) {
      const vals = (bit.spec.points || []).filter((p) => finite(p.t) && finite(p.v));
      let near = null;
      let gap = Infinity;
      for (const point of vals) {
        const d = Math.abs(point.t - t);
        if (d < gap) {
          gap = d;
          near = point;
        }
      }
      if (!near) {
        bit.dot.setAttribute("opacity", "0");
        continue;
      }
      bit.dot.setAttribute("opacity", "1");
      bit.dot.setAttribute("cx", xOf(near.t).toFixed(2));
      bit.dot.setAttribute("cy", bit.mapY(near.v).toFixed(2));
    }
  };
  const pick = (event) => {
    const p = clientToSvg(svg, event);
    if (!p) return;
    const span = t1 - t0 || 1;
    const raw = t0 + ((p.x - padL) / (width - padL - padR)) * span;
    onPick(snap(raw));
  };
  hit.addEventListener("pointerdown", (event) => {
    hit.setPointerCapture(event.pointerId);
    pick(event);
  });
  hit.addEventListener("pointermove", (event) => {
    if (event.buttons) pick(event);
  });
  host.append(svg);
  place(finite(cursorT) ? cursorT : t0);
  return { setCursor: place };
}

export function mountRoute(host, samples, cursorT, onPick) {
  host.replaceChildren();
  const pts = (samples || []).filter((s) => finite(s.x_m) && finite(s.y_m) && finite(s.t_s));
  if (pts.length < 2) {
    host.append(note("No kept trace. A route shorter than the strip is withheld."));
    return { setCursor() {} };
  }
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const p of pts) {
    minX = Math.min(minX, p.x_m);
    maxX = Math.max(maxX, p.x_m);
    minY = Math.min(minY, p.y_m);
    maxY = Math.max(maxY, p.y_m);
  }
  const span = Math.max(maxX - minX, maxY - minY, 1);
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const size = 400;
  const pad = 22;
  const X = (x) => pad + ((x - (cx - span / 2)) / span) * (size - pad * 2);
  const Y = (y) => pad + (((cy + span / 2) - y) / span) * (size - pad * 2);
  const svg = svgEl("svg", {
    viewBox: "0 0 " + size + " " + size,
    class: "chart route",
    role: "img",
    "aria-label": "Route in relative metres, north up",
  });
  let d = "";
  for (const p of pts) {
    d += (d ? "L" : "M") + X(p.x_m).toFixed(2) + " " + Y(p.y_m).toFixed(2) + " ";
  }
  svg.append(svgEl("path", { d: d.trim(), class: "series a" }));
  const start = pts[0];
  const end = pts[pts.length - 1];
  svg.append(svgEl("circle", { cx: X(start.x_m).toFixed(2), cy: Y(start.y_m).toFixed(2), r: 4, class: "end" }));
  svg.append(svgEl("circle", { cx: X(end.x_m).toFixed(2), cy: Y(end.y_m).toFixed(2), r: 4, class: "dot b" }));
  const cursor = svgEl("circle", { r: 6, class: "dot cursor-dot" });
  svg.append(cursor);
  const hit = svgEl("rect", { x: 0, y: 0, width: size, height: size, class: "hit" });
  svg.append(hit);
  const place = (t) => {
    let best = pts[0];
    let gap = Infinity;
    for (const p of pts) {
      const dist = Math.abs(p.t_s - t);
      if (dist < gap) {
        gap = dist;
        best = p;
      }
    }
    cursor.setAttribute("cx", X(best.x_m).toFixed(2));
    cursor.setAttribute("cy", Y(best.y_m).toFixed(2));
  };
  const pick = (event) => {
    const p = clientToSvg(svg, event);
    if (!p) return;
    let best = pts[0];
    let gap = Infinity;
    for (const sample of pts) {
      const dx = X(sample.x_m) - p.x;
      const dy = Y(sample.y_m) - p.y;
      const dist = dx * dx + dy * dy;
      if (dist < gap) {
        gap = dist;
        best = sample;
      }
    }
    onPick(best.t_s);
  };
  hit.addEventListener("pointerdown", (event) => {
    hit.setPointerCapture(event.pointerId);
    pick(event);
  });
  hit.addEventListener("pointermove", (event) => {
    if (event.buttons) pick(event);
  });
  host.append(svg);
  place(finite(cursorT) ? cursorT : start.t_s);
  return { setCursor: place };
}

export function mountLine(host, spec, cursorT, onPick) {
  return mountSplit(host, spec, null, cursorT, onPick);
}

function note(text) {
  const p = document.createElement("p");
  p.className = "empty";
  p.textContent = text;
  return p;
}
