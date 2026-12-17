async function getJSON(url) {
  const res = await fetch(url, { cache: "no-store" });
  if (!res.ok) {
    let detail = "";
    try { detail = await res.text(); } catch (e) { detail = ""; }
    const err = new Error(res.status + " " + url);
    err.status = res.status;
    err.detail = detail.slice(0, 180);
    throw err;
  }
  return res.json();
}

export async function loadShell() {
  const [snapshot, car, charges, drives, tiles] = await Promise.all([
    getJSON("/api/snapshot"),
    getJSON("/api/car"),
    getJSON("/api/charges"),
    getJSON("/api/drives"),
    getJSON("/api/tiles").catch(() => ({ files: [], ready: false })),
  ]);
  return { snapshot, car, charges, drives, tiles };
}

export function loadDrive(alias) {
  return getJSON("/api/drives/" + encodeURIComponent(alias));
}

export async function loadTrack(alias) {
  const res = await fetch("/api/drives/" + encodeURIComponent(alias) + "/track", { cache: "no-store" });
  if (res.status === 404) {
    let body = null;
    try { body = await res.json(); } catch (e) { body = null; }
    return { omitted: true, body };
  }
  if (!res.ok) throw new Error(res.status + " track");
  return { omitted: false, body: await res.json() };
}

export async function loadWiki() {
  const html = await fetch("/wiki", { cache: "no-store" }).then((r) => r.text());
  const doc = new DOMParser().parseFromString(html, "text/html");
  const node = doc.getElementById("wiki-data");
  if (!node) return [];
  const data = JSON.parse(node.textContent);
  return (data.articles || []).map((a) => ({
    slug: a.slug,
    title: a.title,
    subtitle: a.subtitle,
    tldr: a.tldr,
    category: a.category,
    minutes: a.minutes,
  }));
}

export function packVoltageDuring(snapshot, row) {
  const samples = (((snapshot || {}).gate_samples || {}).samples) || [];
  const t0 = row.started_ts;
  const t1 = row.ended_ts;
  if (t0 == null || t1 == null) return [];
  return samples
    .filter((s) => s.signal === "PackVoltage" && s.value_num != null && s.ts >= t0 && s.ts <= t1)
    .map((s) => ({
      t: s.ts - t0,
      v: s.value_num,
      accepted: s.accepted,
      reason: s.reason,
      gate: s.gate_id,
    }));
}
