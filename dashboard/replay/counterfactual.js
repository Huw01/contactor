const STOPS = [
  { t: 0, r: 0.16, g: 0.145, b: 0.13, e: 0.05 },
  { t: 70, r: 0.34, g: 0.15, b: 0.08, e: 0.28 },
  { t: 180, r: 0.72, g: 0.1, b: 0.03, e: 1.25 },
  { t: 340, r: 0.92, g: 0.24, b: 0.05, e: 1.35 },
  { t: 520, r: 1, g: 0.36, b: 0.08, e: 1.9 },
  { t: 700, r: 1, g: 0.48, b: 0.16, e: 2.35 },
];

const LOOKS = [
  { id: "regen-only", color: 0x7ee0ff },
  { id: "cold-road", color: 0x9db4ff },
  { id: "speed-capped", color: 0xf0b45a },
];

export const LEGAL_PRESET = "/replay/legal-speed.json";

export function rotorColor(deltaT) {
  const t = Number.isFinite(deltaT) ? Math.max(0, deltaT) : 0;
  let i = 1;
  while (i < STOPS.length && STOPS[i].t < t) i += 1;
  const b = STOPS[Math.min(i, STOPS.length - 1)];
  const a = STOPS[Math.min(i, STOPS.length - 1) - 1] || b;
  const u = b.t === a.t ? 1 : Math.min(1, Math.max(0, (t - a.t) / (b.t - a.t)));
  const m = (x, y) => x + (y - x) * u;
  return { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), intensity: m(a.e, b.e) };
}

export function loadLegalPreset() {
  return fetch(LEGAL_PRESET).then((r) => {
    if (!r.ok) throw new Error("preset");
    return r.text();
  });
}

export function attachCounterfactuals(env) {
  const { THREE, scene, realCar, makeWire, place, button } = env;
  const slots = LOOKS.map((look) => {
    const group = makeWire(look.color);
    group.visible = false;
    group.renderOrder = 3;
    scene.add(group);
    return { id: look.id, color: look.color, group };
  });
  let ribbons = [];
  let scenarios = [];
  let read = null;
  let enabled = false;
  let hoverUntil = 0;

  function paintRotor(mat, rim, dt) {
    const c = rotorColor(dt);
    if (mat) {
      mat.color.setRGB(c.r * 0.7, c.g * 0.7, c.b * 0.7);
      mat.emissive.setRGB(c.r, c.g, c.b);
      mat.emissiveIntensity = c.intensity;
    }
    if (rim) {
      rim.color.setRGB(0.12 + c.r * 0.55, 0.11 + c.g * 0.3, 0.1 + c.b * 0.15);
      rim.emissive.setRGB(c.r * 0.9, c.g * 0.45, c.b * 0.2);
      rim.emissiveIntensity = c.intensity * 0.7;
    }
  }

  function mixField(name, i, u) {
    if (!read) return 0;
    const a = read(i, name);
    const b = read(Math.max(i, 0) + 1, name);
    if (!Number.isFinite(a) || !Number.isFinite(b)) return Number.isFinite(a) ? a : 0;
    return a * (1 - u) + b * u;
  }

  function clearRibbons() {
    ribbons.forEach((mesh) => {
      scene.remove(mesh);
      mesh.geometry.dispose();
      mesh.material.dispose();
    });
    ribbons = [];
  }

  function buildRibbon(series, color, lift) {
    const east = series.ribbon_east_m || [];
    const north = series.ribbon_north_m || [];
    const up = series.ribbon_up_m || [];
    if (east.length < 2 || east.length !== north.length || east.length !== up.length) return;
    const half = 0.38;
    const pos = [];
    const idx = [];
    let px = 0;
    let pz = 1;
    for (let k = 0; k < east.length; k += 1) {
      const tx = k < east.length - 1 ? east[k + 1] - east[k] : px;
      const tz = k < east.length - 1 ? -(north[k + 1] - north[k]) : pz;
      const len = Math.hypot(tx, tz) || 1;
      px = tx;
      pz = tz;
      const lx = -tz / len;
      const lz = tx / len;
      const x = east[k];
      const y = up[k] + 0.04 + lift;
      const z = -north[k];
      pos.push(x + lx * half, y, z + lz * half, x - lx * half, y, z - lz * half);
    }
    for (let k = 0; k < east.length - 1; k += 1) {
      const a = k * 2;
      idx.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
    geo.setIndex(idx);
    const mesh = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: 0.5,
      depthWrite: false,
      side: THREE.DoubleSide,
    }));
    mesh.renderOrder = 1;
    mesh.visible = enabled;
    scene.add(mesh);
    ribbons.push(mesh);
  }

  function applyVis() {
    slots.forEach((slot) => {
      const series = scenarios.find((s) => s.id === slot.id);
      slot.group.visible = enabled && !!series;
    });
    ribbons.forEach((mesh) => { mesh.visible = enabled; });
    if (button) button.classList.toggle("on", enabled);
  }

  function clear() {
    scenarios = [];
    read = null;
    clearRibbons();
    slots.forEach((slot) => { slot.group.visible = false; });
    paintRotor(realCar.userData.rotorFront, realCar.userData.rimFront, 0);
    paintRotor(realCar.userData.rotorRear, realCar.userData.rimRear, 0);
  }

  function ingest(summary, reader) {
    clearRibbons();
    read = reader;
    const pack = summary && summary.counterfactuals;
    scenarios = pack && Array.isArray(pack.scenarios) ? pack.scenarios.slice(0, 3) : [];
    scenarios.forEach((series, n) => {
      const look = LOOKS.find((item) => item.id === series.id);
      buildRibbon(series, look ? look.color : 0x9ec4de, n * 0.012);
    });
    applyVis();
    pose(0, 0);
  }

  function sample(arr, i, u) {
    if (!arr || arr.length === 0) return 0;
    const i0 = Math.max(0, Math.min(arr.length - 1, i));
    const i1 = Math.max(0, Math.min(arr.length - 1, i + 1));
    return arr[i0] * (1 - u) + arr[i1] * u;
  }

  function pose(i, u) {
    const uu = Math.min(1, Math.max(0, u || 0));
    slots.forEach((slot) => {
      const series = scenarios.find((s) => s.id === slot.id);
      if (!series || !series.east_m || series.east_m.length < 2) {
        slot.group.visible = false;
        return;
      }
      slot.group.visible = enabled;
      place(
        slot.group,
        sample(series.east_m, i, uu),
        sample(series.north_m, i, uu),
        sample(series.up_m, i, uu),
        sample(series.yaw, i, uu),
        sample(series.sin_grade, i, uu)
      );
      slot.group.position.y += 0.025 * (LOOKS.findIndex((item) => item.id === slot.id) + 1);
    });
    paintRotor(realCar.userData.rotorFront, realCar.userData.rimFront, mixField("rotor_front_dt_c", i, uu));
    paintRotor(realCar.userData.rotorRear, realCar.userData.rimRear, mixField("rotor_rear_dt_c", i, uu));
  }

  function camera(origin, yaw) {
    let back = 8.2;
    let rise = 2.2;
    const side = 3.4;
    if (enabled) {
      let rear = 0;
      const fx = Math.sin(yaw);
      const fz = -Math.cos(yaw);
      slots.forEach((slot) => {
        if (!slot.group.visible) return;
        const along = (slot.group.position.x - origin.x) * fx + (slot.group.position.z - origin.z) * fz;
        if (along < 0) rear = Math.max(rear, -along);
      });
      const need = Math.max(8.2, Math.min(rear, 12) + 8);
      back = Math.min(18, need);
      rise = 2.2 + (back - 8.2) * 0.14;
    }
    return new THREE.Vector3(
      origin.x - Math.sin(yaw) * back + Math.cos(yaw) * side,
      origin.y + rise,
      origin.z + Math.cos(yaw) * back + Math.sin(yaw) * side
    );
  }

  function hud(flags) {
    if (!button) return;
    const hover = performance.now() < hoverUntil;
    const show = !flags.bench && (flags.paused || hover);
    button.classList.toggle("show", show);
    button.classList.toggle("on", enabled);
    button.setAttribute("aria-hidden", show ? "false" : "true");
  }

  function toggle() {
    enabled = !enabled;
    applyVis();
    hoverUntil = performance.now() + 1600;
  }

  if (button) {
    button.addEventListener("click", toggle);
  }
  window.addEventListener("pointermove", (event) => {
    if (event.clientY > window.innerHeight - 72) hoverUntil = performance.now() + 2800;
  });
  window.addEventListener("keydown", (event) => {
    if (event.key === "c" || event.key === "C") toggle();
  });

  return { ingest, pose, camera, hud, clear };
}
