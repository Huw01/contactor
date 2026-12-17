export const BOX_TOL_M = 0.005;
export const DRIVE_ROAD_HALF_M = 3.6;
export const LANE_INSET_M = 0.18;

export const PAINTS = {
  stealth: { color: 0x46494d, metalness: 0.65, roughness: 0.3, clearcoat: 1, clearcoatRoughness: 0.05 },
  quicksilver: { color: 0x9a9ea2, metalness: 0.8, roughness: 0.22, clearcoat: 1, clearcoatRoughness: 0.05 },
};

export function paintFor(search) {
  const q = search == null ? "" : String(search);
  return new URLSearchParams(q).get("paint") === "quicksilver" ? PAINTS.quicksilver : PAINTS.stealth;
}

export function resolveBody(doc) {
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

export function bodyDelta(measured, spec) {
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

function studioRoom(THREE) {
  // Studio PMREM room. Same layout as three.js r170 RoomEnvironment (MIT), from model-viewer EnvironmentScene.
  const geometry = new THREE.BoxGeometry();
  geometry.deleteAttribute("uv");
  const roomMaterial = new THREE.MeshStandardMaterial({ color: 0xbdbdbd, roughness: 1, metalness: 0, side: THREE.BackSide });
  const boxMaterial = new THREE.MeshStandardMaterial({ color: 0x8a8a8a, roughness: 0.92, metalness: 0 });
  const env = new THREE.Scene();
  const mainLight = new THREE.PointLight(0xffffff, 900, 28, 2);
  mainLight.position.set(0.418, 16.199, 0.300);
  env.add(mainLight);
  const room = new THREE.Mesh(geometry, roomMaterial);
  room.position.set(-0.757, 13.219, 0.717);
  room.scale.set(31.713, 28.305, 28.591);
  env.add(room);
  [
    [-10.906, 2.009, 1.846, 0, -0.195, 0, 2.328, 7.905, 4.651],
    [-5.607, -0.754, -0.758, 0, 0.994, 0, 1.970, 1.534, 3.955],
    [6.167, 0.857, 7.803, 0, 0.561, 0, 3.927, 6.285, 3.687],
    [-2.017, 0.018, 6.124, 0, 0.333, 0, 2.002, 4.566, 2.064],
    [2.291, -0.756, -2.621, 0, -0.286, 0, 1.546, 1.552, 1.496],
    [-2.193, -0.369, -5.547, 0, 0.516, 0, 3.875, 3.487, 2.986],
  ].forEach((b) => {
    const mesh = new THREE.Mesh(geometry, boxMaterial);
    mesh.position.set(b[0], b[1], b[2]);
    mesh.rotation.set(b[3], b[4], b[5]);
    mesh.scale.set(b[6], b[7], b[8]);
    env.add(mesh);
  });
  const area = (intensity, x, y, z, sx, sy, sz) => {
    const material = new THREE.MeshBasicMaterial();
    material.color.setScalar(intensity);
    const mesh = new THREE.Mesh(geometry, material);
    mesh.position.set(x, y, z);
    mesh.scale.set(sx, sy, sz);
    env.add(mesh);
  };
  area(50, -16.116, 14.37, 8.208, 0.1, 2.428, 2.739);
  area(50, -16.109, 18.021, -8.207, 0.1, 2.425, 2.751);
  area(17, 14.904, 12.198, -1.832, 0.15, 4.265, 6.331);
  area(43, -0.462, 8.89, 14.520, 4.38, 5.441, 0.088);
  area(20, 3.235, 11.486, -12.541, 2.5, 2.0, 0.1);
  area(100, 0.0, 20.0, 0.0, 1.0, 0.1, 1.0);
  env.dispose = () => {
    const resources = new Set();
    env.traverse((object) => {
      if (!object.isMesh) return;
      resources.add(object.geometry);
      resources.add(object.material);
    });
    resources.forEach((resource) => resource.dispose());
  };
  return env;
}

export function studioTexture(THREE, renderer) {
  const room = studioRoom(THREE);
  const pmrem = new THREE.PMREMGenerator(renderer);
  const tex = pmrem.fromScene(room, 0.04).texture;
  room.dispose();
  pmrem.dispose();
  return tex;
}

export function roadRibbon(THREE, path) {
  const east = path.east || [];
  const north = path.north || [];
  const up = path.up || [];
  const n = east.length;
  const half = path.half;
  const min = path.minSegment == null ? 0 : path.minSegment;
  const lift = path.lift || 0;
  const pos = [];
  const idx = [];
  let tx = 0;
  let tz = 1;
  for (let i = 0; i < n; i += 1) {
    const last = i >= n - 1;
    const de = last ? 0 : east[i + 1] - east[i];
    const dn = last ? 0 : north[i + 1] - north[i];
    const m = Math.hypot(de, dn);
    if (m > min) {
      tx = de / m;
      tz = dn / m;
    }
    const fx = tx;
    const fz = -tz;
    const len = Math.hypot(fx, fz) || 1;
    const rx = -fz / len;
    const rz = fx / len;
    const y = (up[i] || 0) + lift;
    const x = east[i];
    const z = -north[i];
    pos.push(x + rx * half, y, z + rz * half, x - rx * half, y, z - rz * half);
  }
  for (let i = 0; i < n - 1; i += 1) {
    const a = i * 2;
    idx.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(idx);
  geo.computeVertexNormals();
  return new THREE.Mesh(geo, path.material);
}
