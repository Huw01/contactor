import * as THREE from "/replay/three.module.js";
import init, { replay } from "/replay/contactor_physics.js";
import { attachCounterfactuals, loadLegalPreset } from "/replay/counterfactual.js";

const canvas = document.getElementById("view");
const card = document.getElementById("card");
const bench = document.getElementById("bench");
const file = document.getElementById("file");
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(window.innerWidth, window.innerHeight);
renderer.outputColorSpace = THREE.SRGBColorSpace;
renderer.setClearColor(0x0c1016, 1);

const scene = new THREE.Scene();
scene.fog = new THREE.FogExp2(0x0c1016, 0.006);
scene.add(new THREE.AmbientLight(0xc5d2e2, 0.9));
const sun = new THREE.DirectionalLight(0xfff4e5, 2.4);
sun.position.set(30, 40, 10);
scene.add(sun);
const fill = new THREE.DirectionalLight(0x89a0c0, 0.35);
fill.position.set(-20, 12, -10);
scene.add(fill);

const ground = new THREE.Mesh(
  new THREE.CircleGeometry(800, 48),
  new THREE.MeshStandardMaterial({ color: 0x14181e, roughness: 1, metalness: 0 })
);
ground.rotation.x = -Math.PI / 2;
scene.add(ground);

const camera = new THREE.PerspectiveCamera(38, window.innerWidth / window.innerHeight, 0.1, 800);
camera.position.set(0, 4, 12);

let spec = null;
let pack = null;
let fields = null;
let stride = 0;
let count = 0;
let realCar = null;
let ghostCar = null;
let cf = null;
let road = null;
let trail = null;
let t0 = performance.now();
let paused = false;
let spin = 0;
let last = performance.now();

function mm(v) { return v * 0.001; }

function loft(x0, x1, rows, n, scale) {
  const rings = rows.map((row) => {
    const x = x0 + row[0] * (x1 - x0);
    const yb = row[1];
    const yt = row[2];
    const hw = row[3] * scale;
    const ym = (yb + yt) / 2;
    const yh = (yt - yb) / 2;
    const pts = [];
    const exp = 2.6;
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2;
      const c = Math.cos(a);
      const s = Math.sin(a);
      const y = ym + Math.sign(c) * Math.pow(Math.abs(c), 2 / exp) * yh;
      const z = Math.sign(s) * Math.pow(Math.abs(s), 2 / exp) * hw;
      pts.push(new THREE.Vector3(x, y, z));
    }
    return pts;
  });
  const pos = [];
  const idx = [];
  rings.forEach((ring) => ring.forEach((p) => pos.push(p.x, p.y, p.z)));
  for (let r = 0; r < rings.length - 1; r++) {
    for (let i = 0; i < n; i++) {
      const a = r * n + i;
      const b = r * n + ((i + 1) % n);
      const c = (r + 1) * n + i;
      const d = (r + 1) * n + ((i + 1) % n);
      idx.push(a, c, b, b, c, d);
    }
  }
  const fan = (ringIndex, flip) => {
    const base = ringIndex * n;
    for (let i = 1; i < n - 1; i++) {
      if (flip) idx.push(base, base + i + 1, base + i);
      else idx.push(base, base + i, base + i + 1);
    }
  };
  fan(0, true);
  fan(rings.length - 1, false);
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(idx);
  geo.computeVertexNormals();
  return geo;
}

function bodyRows(H, W, gc) {
  const hw = W / 2;
  return [
    [0.0, gc + 0.16, 0.55, hw * 0.62],
    [0.06, gc + 0.08, 0.95, hw * 0.9],
    [0.16, gc + 0.02, 1.25, hw * 0.98],
    [0.34, gc, 1.55, hw],
    [0.5, gc, H, hw],
    [0.64, gc, H * 0.98, hw],
    [0.76, gc + 0.02, 1.15, hw * 0.97],
    [0.88, gc + 0.04, 0.82, hw * 0.9],
    [0.96, gc + 0.08, 0.62, hw * 0.74],
    [1.0, gc + 0.14, 0.48, hw * 0.55],
  ];
}

function rotorMat() {
  return new THREE.MeshStandardMaterial({
    color: 0x2a2624,
    emissive: 0x1a120e,
    emissiveIntensity: 0.05,
    metalness: 0.72,
    roughness: 0.48,
  });
}

function addRotors(group) {
  const mats = { front: rotorMat(), rear: rotorMat() };
  const rims = { front: rotorMat(), rear: rotorMat() };
  group.userData.wheels.forEach((w) => {
    const front = w.position.x > 0;
    const od = mm(front ? spec.rotor_front_od_mm : spec.rotor_rear_od_mm);
    const th = mm(front ? spec.rotor_front_thick_mm : spec.rotor_rear_thick_mm);
    const disc = new THREE.Mesh(new THREE.CylinderGeometry(od / 2, od / 2, th, 32), front ? mats.front : mats.rear);
    disc.geometry.rotateX(Math.PI / 2);
    disc.position.z = (Math.sign(w.position.z) || 1) * (0.15 + th / 2);
    w.add(disc);
    const cap = w.children[1];
    if (cap) cap.material = front ? rims.front : rims.rear;
  });
  group.userData.rotorFront = mats.front;
  group.userData.rotorRear = mats.rear;
  group.userData.rimFront = rims.front;
  group.userData.rimRear = rims.rear;
}

function makeCar(ghost, wireColor) {
  const wire = Number.isFinite(wireColor);
  const H = mm(spec.height_mm);
  const W = mm(spec.width_excl_mirrors_mm);
  const wb = mm(spec.wheelbase_mm);
  const of = mm(spec.overhang_front_mm);
  const orr = mm(spec.overhang_rear_mm);
  const gc = mm(spec.ground_clearance_mm);
  const track = mm(spec.track_mm);
  const tireR = mm(spec.tire_od_mm) / 2;
  const packH = mm(spec.pack_height_mm);
  const x0 = -(wb / 2 + orr);
  const x1 = wb / 2 + of;
  const group = new THREE.Group();
  const paint = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : ghost ? 0x9ec4de : 0xc5ced6,
    emissive: wire ? wireColor : 0x000000,
    emissiveIntensity: wire ? 0.8 : 0,
    metalness: wire ? 0.08 : ghost ? 0.2 : 0.62,
    roughness: wire ? 0.42 : ghost ? 0.55 : 0.32,
    transparent: ghost || wire,
    opacity: wire ? 0.72 : ghost ? 0.28 : 1,
    depthWrite: !ghost && !wire,
    wireframe: wire,
  });
  const glassMat = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0x1b242c,
    emissive: wire ? wireColor : 0x000000,
    emissiveIntensity: wire ? 0.25 : 0,
    metalness: 0.05,
    roughness: 0.08,
    transparent: true,
    opacity: wire ? 0.22 : ghost ? 0.18 : 0.55,
    depthWrite: false,
    wireframe: wire,
  });
  group.add(new THREE.Mesh(loft(x0, x1, bodyRows(H, W, gc), 28, 1), paint));
  const glassRows = [
    [0.3, 1.15, H * 0.99, (W / 2) * 0.86],
    [0.42, 1.25, H * 1.002, (W / 2) * 0.82],
    [0.58, 1.2, H * 0.99, (W / 2) * 0.8],
    [0.7, 1.05, 1.35, (W / 2) * 0.7],
  ];
  group.add(new THREE.Mesh(loft(x0, x1, glassRows, 18, 1.01), glassMat));
  const lampMat = new THREE.MeshStandardMaterial({ color: wire ? wireColor : 0xfff6e8, emissive: wire ? wireColor : 0xfff1d2, emissiveIntensity: wire ? 0.9 : ghost ? 0.4 : 2.2, transparent: ghost || wire, opacity: wire ? 0.55 : ghost ? 0.4 : 1, wireframe: wire, depthWrite: !wire });
  const tailMat = new THREE.MeshStandardMaterial({ color: wire ? wireColor : 0xff2c2c, emissive: wire ? wireColor : 0xff1c1c, emissiveIntensity: wire ? 0.7 : ghost ? 0.4 : 2.4, transparent: ghost || wire, opacity: wire ? 0.55 : ghost ? 0.4 : 1, wireframe: wire, depthWrite: !wire });
  const bar = new THREE.Mesh(new THREE.BoxGeometry(0.04, 0.028, 1.55), lampMat);
  bar.position.set(x1 - 0.06, 0.78, 0);
  group.add(bar);
  [-0.52, 0.52].forEach((z) => {
    const lamp = new THREE.Mesh(new THREE.BoxGeometry(0.05, 0.07, 0.28), lampMat);
    lamp.position.set(x1 - 0.04, 0.42, z);
    group.add(lamp);
  });
  const tail = new THREE.Mesh(new THREE.BoxGeometry(0.03, 0.035, 1.48), tailMat);
  tail.position.set(x0 + 0.08, 0.9, 0);
  group.add(tail);
  const ext = mm(spec.width_mirrors_out_mm - spec.width_excl_mirrors_mm) / 2;
  const mirrorMat = new THREE.MeshStandardMaterial({ color: wire ? wireColor : 0x2a3036, roughness: 0.4, metalness: 0.4, transparent: ghost || wire, opacity: wire ? 0.45 : ghost ? 0.34 : 1, wireframe: wire, depthWrite: !wire });
  [-1, 1].forEach((s) => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(0.22, 0.12, ext), mirrorMat);
    m.position.set(0.35, 1.08, s * (W / 2 + ext / 2));
    group.add(m);
  });
  const rubber = new THREE.MeshStandardMaterial({ color: wire ? wireColor : 0x141414, roughness: 0.92, transparent: ghost || wire, opacity: wire ? 0.4 : ghost ? 0.34 : 1, wireframe: wire, depthWrite: !wire });
  const rim = new THREE.MeshStandardMaterial({ color: wire ? wireColor : 0x3c4046, metalness: 0.85, roughness: 0.28, transparent: ghost || wire, opacity: wire ? 0.45 : ghost ? 0.34 : 1, wireframe: wire, depthWrite: !wire });
  const wheels = [];
  [[wb / 2, track / 2], [wb / 2, -track / 2], [-wb / 2, track / 2], [-wb / 2, -track / 2]].forEach(([x, z]) => {
    const tire = new THREE.Mesh(new THREE.CylinderGeometry(tireR, tireR, 0.255, 28), rubber);
    tire.geometry.rotateX(Math.PI / 2);
    const cap = new THREE.Mesh(new THREE.CylinderGeometry(tireR * 0.62, tireR * 0.62, 0.26, 20), rim);
    cap.geometry.rotateX(Math.PI / 2);
    const w = new THREE.Group();
    w.add(tire);
    w.add(cap);
    w.position.set(x, tireR, z);
    group.add(w);
    wheels.push(w);
  });
  const belly = new THREE.Mesh(
    new THREE.BoxGeometry(wb * 0.86, packH, W * 0.78),
    new THREE.MeshStandardMaterial({
      color: wire ? wireColor : 0x22262c,
      emissive: wire ? wireColor : 0x1a3a55,
      emissiveIntensity: wire ? 0.35 : ghost ? 0 : 0.8,
      wireframe: wire,
      transparent: ghost || wire,
      opacity: wire ? 0.35 : ghost ? 0.2 : 1,
      depthWrite: !ghost && !wire,
    })
  );
  belly.position.set(0, gc + 0.008 + packH / 2, 0);
  group.add(belly);
  group.userData.wheels = wheels;
  group.userData.belly = belly;
  group.userData.tireR = tireR;
  if (!ghost && !wire) {
    addRotors(group);
    addSignals(group, x0, x1, W);
  }
  if (ghost && !wire) group.scale.setScalar(1.04);
  return group;
}

function signalMat() {
  return new THREE.MeshStandardMaterial({
    color: 0x3a2a12,
    emissive: 0xff9a1f,
    emissiveIntensity: 0,
    roughness: 0.4,
    metalness: 0.05,
  });
}

function addSignals(group, x0, x1, width) {
  const left = [];
  const right = [];
  const placeLamp = (x, y, z, sx, sy, sz, side) => {
    const mat = signalMat();
    const lamp = new THREE.Mesh(new THREE.BoxGeometry(sx, sy, sz), mat);
    lamp.position.set(x, y, z);
    group.add(lamp);
    side.push(mat);
  };
  const zf = width / 2 - 0.12;
  placeLamp(x1 - 0.05, 0.72, zf, 0.05, 0.045, 0.18, left);
  placeLamp(x1 - 0.05, 0.72, -zf, 0.05, 0.045, 0.18, right);
  placeLamp(x0 + 0.07, 0.86, 0.58, 0.04, 0.04, 0.16, left);
  placeLamp(x0 + 0.07, 0.86, -0.58, 0.04, 0.04, 0.16, right);
  const repeater = width / 2 + 0.01;
  placeLamp(0.42, 1.02, repeater, 0.12, 0.025, 0.02, left);
  placeLamp(0.42, 1.02, -repeater, 0.12, 0.025, 0.02, right);
  group.userData.sigL = left;
  group.userData.sigR = right;
}

function setBlink(mats, lit) {
  if (!mats) return;
  mats.forEach((m) => { m.emissiveIntensity = lit ? 2.8 : 0; });
}

function clearPath() {
  if (road) scene.remove(road);
  if (trail) scene.remove(trail);
  road = null;
  trail = null;
}

function buildPath() {
  clearPath();
  if (count < 2) return;
  const pos = [];
  const colors = [];
  const half = 1.7;
  const palette = [
    [0.45, 0.48, 0.52],
    [0.78, 0.82, 0.86],
    [0.42, 0.46, 0.5],
    [0.28, 0.58, 0.95],
    [0.95, 0.52, 0.16],
    [0.72, 0.46, 0.95],
  ];
  for (let i = 0; i < count; i++) {
    const x = at(i, "east_m");
    const y = at(i, "up_m");
    const z = -at(i, "north_m");
    const yaw = at(i, "yaw");
    const rx = Math.cos(yaw);
    const rz = Math.sin(yaw);
    pos.push(x + rx * half, y + 0.02, z + rz * half, x - rx * half, y + 0.02, z - rz * half);
    const c = palette[Math.max(0, Math.min(5, Math.round(at(i, "class_code"))))];
    colors.push(c[0], c[1], c[2], c[0], c[1], c[2]);
  }
  const idx = [];
  for (let i = 0; i < count - 1; i++) {
    const a = i * 2;
    idx.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(idx);
  geo.computeVertexNormals();
  road = new THREE.Mesh(geo, new THREE.MeshStandardMaterial({ color: 0x2c333c, roughness: 0.95, metalness: 0 }));
  scene.add(road);
  const linePos = [];
  const lineCol = [];
  for (let i = 0; i < count; i++) {
    linePos.push(at(i, "east_m"), at(i, "up_m") + 0.08, -at(i, "north_m"));
    const c = palette[Math.max(0, Math.min(5, Math.round(at(i, "class_code"))))];
    lineCol.push(c[0], c[1], c[2]);
  }
  const lg = new THREE.BufferGeometry();
  lg.setAttribute("position", new THREE.Float32BufferAttribute(linePos, 3));
  lg.setAttribute("color", new THREE.Float32BufferAttribute(lineCol, 3));
  trail = new THREE.Line(lg, new THREE.LineBasicMaterial({ vertexColors: true }));
  scene.add(trail);
}

function at(i, name) {
  return pack[i * stride + fields[name]];
}

function frameAt(elapsed) {
  const tStart = at(0, "t_s");
  const tEnd = at(count - 1, "t_s");
  const dur = Math.max(0.001, tEnd - tStart);
  const target = tStart + (elapsed % dur);
  let i = 0;
  while (i < count - 2 && at(i + 1, "t_s") < target) i++;
  const span = Math.max(1e-4, at(i + 1, "t_s") - at(i, "t_s"));
  const u = Math.min(1, Math.max(0, (target - at(i, "t_s")) / span));
  return { i, u };
}

function mix(i, u, name) {
  return at(i, name) * (1 - u) + at(i + 1, name) * u;
}

function mixYaw(i, u) {
  let d = at(i + 1, "yaw") - at(i, "yaw");
  while (d > Math.PI) d -= Math.PI * 2;
  while (d < -Math.PI) d += Math.PI * 2;
  return at(i, "yaw") + d * u;
}

function place(group, east, north, up, yaw, grade) {
  group.position.set(east, up, -north);
  group.rotation.order = "YXZ";
  group.rotation.y = Math.PI / 2 - yaw;
  const s = Math.max(-1, Math.min(1, grade));
  group.rotation.x = Math.asin(s);
}

function paintBelly(group, tf) {
  const u = Math.min(1, Math.max(0, (tf - 15) / 30));
  group.userData.belly.material.emissive.setRGB(0.15 + 0.75 * u, 0.28 * (1 - u) + 0.18, 0.55 * (1 - u));
}

function drawCharts() {
  if (!pack) return;
  const series = (names) => names.map((name) => {
    const vals = [];
    for (let i = 0; i < count; i++) vals.push(at(i, name));
    return vals;
  });
  stroke(document.getElementById("speed"), series(["v_real_ms", "v_calc_ms"]), ["#d5dee8", "#7eb6d6"]);
  stroke(document.getElementById("force"), series(["f_aero_n", "f_roll_n", "f_grade_n", "f_brake_n", "f_trac_n"]), ["#8fb4d8", "#c4b08a", "#8fbfa8", "#e0a06a", "#d0d4da"]);
  const regen = [];
  const friction = [];
  let r = 0;
  let f = 0;
  for (let i = 0; i < count; i++) {
    r += at(i, "regen_j");
    f += at(i, "friction_j");
    regen.push(r);
    friction.push(f);
  }
  stroke(document.getElementById("energy"), [regen, friction], ["#6aa6e0", "#e09a55"]);
}

function stroke(el, rows, colors) {
  const ctx = el.getContext("2d");
  const w = el.width;
  const h = el.height;
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = "#121820";
  ctx.fillRect(0, 0, w, h);
  let lo = Infinity;
  let hi = -Infinity;
  rows.forEach((row) => row.forEach((v) => {
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }));
  if (!Number.isFinite(lo) || hi === lo) return;
  rows.forEach((row, k) => {
    ctx.beginPath();
    ctx.strokeStyle = colors[k];
    ctx.lineWidth = 2;
    row.forEach((v, i) => {
      const x = (i / Math.max(1, row.length - 1)) * (w - 16) + 8;
      const y = h - 8 - ((v - lo) / (hi - lo)) * (h - 16);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();
  });
}

function showCard(text) {
  card.classList.remove("out");
  card.style.display = "flex";
  const hint = card.querySelector(".hint");
  if (hint && text) hint.textContent = text;
}

let blink = null;
let edgeUntil = 0;

function readBlink(text) {
  try {
    const doc = JSON.parse(text);
    const samples = doc && doc.samples;
    if (!Array.isArray(samples) || samples.length < 2) return null;
    const left = [];
    const right = [];
    for (let i = 1; i < samples.length; i++) {
      left.push(!!samples[i].blinker_on_left);
      right.push(!!samples[i].blinker_on_right);
    }
    return { left, right };
  } catch (e) {
    return null;
  }
}

function describe(drive) {
  const head = document.getElementById("col-real");
  if (head && head.firstChild) head.firstChild.textContent = drive && drive.synthetic ? "Synthetic" : "Real";
  const blurb = document.getElementById("blurb");
  const kind = drive && drive.synthetic ? "Synthetic demo" : "Real telemetry";
  const parts = [kind];
  if (drive && drive.started_at) parts.push(drive.started_at);
  if (drive && drive.summary) parts.push(drive.summary);
  if (blurb) blurb.textContent = parts.join(" · ");
  const insights = document.getElementById("insights");
  if (insights) insights.textContent = drive && Array.isArray(drive.notes) ? drive.notes.join(" ") : "";
}

let cardTimer = 0;
function fadeCard() {
  card.style.display = "flex";
  card.classList.remove("out");
  clearTimeout(cardTimer);
  cardTimer = setTimeout(() => card.classList.add("out"), 1400);
}

card.addEventListener("transitionend", () => {
  if (card.classList.contains("out")) card.style.display = "none";
});

function apply(text, drive) {
  blink = readBlink(text);
  if (drive) describe(drive);
  const kernelText = kernelPayload(text);
  const out = replay(kernelText);
  const summary = JSON.parse(out.summary());
  if (!summary.ok) {
    if (cf) cf.clear();
    showCard(summary.error || "unreadable");
    return;
  }
  pack = out.frames();
  stride = summary.stride;
  fields = {};
  summary.fields.forEach((name, i) => { fields[name] = i; });
  count = pack.length / stride;
  if (count < 2) {
    if (cf) cf.clear();
    showCard("track too short");
    return;
  }
  if (cf) cf.ingest(summary, (i, name) => at(i, name));
  buildPath();
  t0 = performance.now();
  fadeCard();
  if (bench.classList.contains("open")) drawCharts();
}

function kernelPayload(text) {
  try {
    const doc = JSON.parse(text);
    if (doc && doc.ends_stripped === true && Array.isArray(doc.samples)) {
      return JSON.stringify({ ends_stripped: true, samples: doc.samples });
    }
  } catch (e) {
    return text;
  }
  return text;
}

function toggleBench() {
  const open = bench.classList.toggle("open");
  paused = open;
  if (open) drawCharts();
}

file.addEventListener("change", () => {
  const f = file.files && file.files[0];
  if (!f) return;
  f.text().then(apply);
});
window.addEventListener("dragover", (e) => e.preventDefault());
window.addEventListener("drop", (e) => {
  e.preventDefault();
  const f = e.dataTransfer.files && e.dataTransfer.files[0];
  if (f) f.text().then(apply);
});
window.addEventListener("keydown", (e) => {
  if (e.key === "b" || e.key === "B") toggleBench();
  if (e.key === "o" || e.key === "O") file.click();
});
window.addEventListener("pointermove", (event) => {
  if (event.clientY > window.innerHeight - 72) edgeUntil = performance.now() + 2800;
});
window.addEventListener("resize", () => {
  camera.aspect = window.innerWidth / window.innerHeight;
  camera.updateProjectionMatrix();
  renderer.setSize(window.innerWidth, window.innerHeight);
});

function tick(now) {
  requestAnimationFrame(tick);
  const dt = Math.min(0.05, (now - last) / 1000);
  last = now;
  if (pack && count > 1 && realCar && !paused) {
    const { i, u } = frameAt((now - t0) / 1000);
    const yaw = mixYaw(i, u);
    const grade = mix(i, u, "sin_grade");
    place(realCar, mix(i, u, "east_m"), mix(i, u, "north_m"), mix(i, u, "up_m"), yaw, grade);
    place(ghostCar, mix(i, u, "ghost_east_m"), mix(i, u, "ghost_north_m"), mix(i, u, "ghost_up_m"), yaw, grade);
    const v = mix(i, u, "v_real_ms");
    spin += v * dt / realCar.userData.tireR;
    realCar.userData.wheels.forEach((w) => { w.rotation.z = spin; });
    paintBelly(realCar, mix(i, u, "tf_c"));
    const flash = ((now / 1000) * 1.5) % 1 < 0.5;
    const lit = blink && blink.left && blink.left.length === count;
    setBlink(realCar.userData.sigL, lit && blink.left[i] && flash);
    setBlink(realCar.userData.sigR, lit && blink.right[i] && flash);
    if (cf) cf.pose(i, u);
    const look = new THREE.Vector3(
      realCar.position.x + Math.sin(yaw) * 4,
      realCar.position.y + 0.9,
      realCar.position.z - Math.cos(yaw) * 4
    );
    const desired = cf
      ? cf.camera(realCar.position, yaw)
      : new THREE.Vector3(
        realCar.position.x - Math.sin(yaw) * 8.2 + Math.cos(yaw) * 3.4,
        realCar.position.y + 2.2,
        realCar.position.z + Math.cos(yaw) * 8.2 + Math.sin(yaw) * 3.4
      );
    camera.position.lerp(desired, 0.08);
    camera.lookAt(look);
  }
  if (cf) cf.hud({ paused, bench: bench.classList.contains("open") });
  const back = document.getElementById("back");
  if (back) back.classList.toggle("show", paused || performance.now() < edgeUntil);
  renderer.render(scene, camera);
}

const boot = async () => {
  await init();
  spec = await fetch("/replay/juniper.json").then((r) => r.json());
  if (spec.overhang_front_mm + spec.wheelbase_mm + spec.overhang_rear_mm !== spec.length_mm || spec.pack_height_mm !== 140) {
    showCard("spec");
    return;
  }
  realCar = makeCar(false);
  ghostCar = makeCar(true);
  scene.add(realCar);
  scene.add(ghostCar);
  cf = attachCounterfactuals({
    THREE,
    scene,
    realCar,
    makeWire: (color) => makeCar(true, color),
    place,
    button: document.getElementById("cf"),
  });
  const wanted = new URLSearchParams(window.location.search).get("trip");
  let opened = false;
  if (wanted) opened = await loadTrip(wanted);
  if (!opened && !wanted) opened = await loadLatest();
  if (!opened && wanted) showCard("drive not found");
  if (!opened && !wanted) {
    const demo = await loadLegalPreset().catch(() => fetch("/replay/fixture.json").then((r) => r.text()));
    describe({ synthetic: true, summary: "no recorded drive, synthetic preset" });
    apply(demo);
  }
  requestAnimationFrame(tick);
};

async function loadTrip(id) {
  const r = await fetch("/api/drives/" + encodeURIComponent(id), { cache: "no-store" });
  if (!r.ok) return false;
  const doc = await r.json();
  const drive = doc.drive || {};
  const samples = Array.isArray(doc.samples) ? doc.samples : [];
  describe(drive);
  if (samples.length < 2) {
    showCard();
    const insights = document.getElementById("insights");
    if (insights) insights.textContent = Array.isArray(drive.notes) ? drive.notes.join(" ") : "";
    return true;
  }
  apply(JSON.stringify({ ends_stripped: true, samples: samples }), drive);
  return true;
}

async function loadLatest() {
  const r = await fetch("/api/drives", { cache: "no-store" });
  if (!r.ok) return false;
  const doc = await r.json();
  const id = doc.drives && doc.drives[0] && doc.drives[0].id;
  if (!id) return false;
  const opened = await loadTrip(id);
  if (opened) history.replaceState(null, "", "/replay?trip=" + encodeURIComponent(id));
  return opened;
}

boot().catch(() => showCard("unavailable"));
