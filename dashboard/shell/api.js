export async function getJson(path) {
  const res = await fetch(path, { cache: "no-store", headers: { Accept: "application/json" } });
  if (!res.ok) {
    let msg = String(res.status);
    try {
      const body = await res.json();
      if (body && typeof body.error === "string") msg = body.error;
    } catch (_) {
      msg = String(res.status);
    }
    const err = new Error(msg);
    err.status = res.status;
    throw err;
  }
  return res.json();
}

export function num(v) {
  return typeof v === "number" && Number.isFinite(v);
}

export function fmt(v, digits) {
  if (!num(v)) return "—";
  return v.toFixed(digits);
}

export function clock(t) {
  if (!num(t)) return "—";
  const s = Math.max(0, Math.round(t));
  return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function when(iso) {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(iso || "");
  if (!m) return iso || "—";
  return MONTHS[Number(m[2]) - 1] + " " + Number(m[3]) + " · " + m[4] + ":" + m[5];
}

export function el(tag, attrs) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value == null || value === false) continue;
      if (key === "class") node.className = value;
      else node.setAttribute(key, value === true ? "" : String(value));
    }
  }
  for (let i = 2; i < arguments.length; i++) append(node, arguments[i]);
  return node;
}

function append(node, kid) {
  if (kid == null || kid === false) return;
  if (Array.isArray(kid)) {
    kid.forEach((item) => append(node, item));
    return;
  }
  node.append(kid.nodeType ? kid : document.createTextNode(String(kid)));
}

export function nearest(rows, t, getT) {
  let best = null;
  let gap = Infinity;
  for (const row of rows) {
    const at = getT(row);
    if (!num(at)) continue;
    const d = Math.abs(at - t);
    if (d < gap) {
      gap = d;
      best = row;
    }
  }
  return best == null ? null : { row: best, gap };
}
