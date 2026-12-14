export const BOX_TOL_M = 0.005;

export function resolveJuniper(doc) {
  if (!doc || !doc.variants) return null;
  const name = doc.default_variant || "standard";
  const variant = doc.variants[name];
  if (!variant) return null;
  const spec = Object.assign({ variant: name }, doc.shared || {}, variant);
  if (spec.track_front_mm == null) spec.track_front_mm = spec.track_mm;
  if (spec.track_rear_mm == null) spec.track_rear_mm = spec.track_front_mm;
  if (spec.tire_width_mm == null) spec.tire_width_mm = 255;
  if (spec.front_light_bar == null) spec.front_light_bar = false;
  return spec;
}

export function juniperDelta(measured, spec) {
  const length = spec.length_mm / 1000;
  const height = spec.height_mm / 1000;
  const widths = [spec.width_excl_mirrors_mm, spec.width_mirrors_out_mm]
    .filter((n) => Number.isFinite(n))
    .map((n) => n / 1000);
  const dL = Math.abs(measured.length_m - length);
  const dH = Math.abs(measured.height_m - height);
  let dW = Infinity;
  widths.forEach((w) => {
    const d = Math.abs(measured.width_m - w);
    if (d < dW) dW = d;
  });
  return {
    length_mm: dL * 1000,
    width_mm: dW * 1000,
    height_mm: dH * 1000,
    off: dL > BOX_TOL_M || dH > BOX_TOL_M || dW > BOX_TOL_M,
  };
}
