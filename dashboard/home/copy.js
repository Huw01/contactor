export function placeLine(car) {
  if (!car || car.location == null) return "No location yet";
  if (car.location.label) return String(car.location.label);
  return "Location known";
}

export function tilesNote(ready, hidden) {
  if (hidden) return "Location hidden";
  if (ready) return "";
  return "Map tiles not installed: contactor tiles fetch";
}

function oneDecimal(v, unit) {
  if (v == null || v === "") return "—";
  const n = Number(v);
  if (!Number.isFinite(n)) return "—";
  return `${n.toFixed(1)} ${unit}`;
}

export function kw1(v) {
  return oneDecimal(v, "kW");
}

export function kwh1(v) {
  return oneDecimal(v, "kWh");
}

export function socArrow(start, end) {
  if (start == null || !Number.isFinite(Number(start))) return null;
  const a = Math.round(Number(start));
  if (end == null || !Number.isFinite(Number(end))) return `${a}→—`;
  return `${a}→${Math.round(Number(end))}`;
}

export function socLabeled(start, end) {
  const arrow = socArrow(start, end);
  if (arrow == null) return "";
  if (end == null || !Number.isFinite(Number(end))) return `${Math.round(Number(start))}%→—`;
  return `${arrow}%`;
}

export function socBarStyle(start, end) {
  if (start == null || end == null || !Number.isFinite(Number(start)) || !Number.isFinite(Number(end))) return "";
  const left = Math.max(0, Math.min(100, Number(start)));
  const width = Math.max(0, Math.min(100, Number(end)) - left);
  return `left:${left}%;width:${width}%`;
}
