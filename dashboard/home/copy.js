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
