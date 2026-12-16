import * as THREE from "/replay/three.module.js";
import init, { replay, solve_counterfactual_json } from "/replay/contactor_physics.js";
import { attachCounterfactuals, loadLegalPreset } from "/replay/counterfactual.js";
import { resolveJuniper } from "/replay/spec.js";
import { hasGlbWheels, parseGlb, placeContract, spinGlbWheels, tireRadiusM, wheelAngleRad } from "/replay/glb.js";

const G_MPS2 = 9.80665;
const AX_GLITCH = -21.4;
const HUD_KEY = "contactor.replay.hud";
const GRAPH_DEFS = [
  { id: "speed", label: "Speed", unit: "km/h", kind: "calculated", color: "#f4f7fb" },
  { id: "power", label: "Power", unit: "kW", kind: "calculated", color: "#50e6dc" },
  { id: "regen", label: "Regen", unit: "kW", kind: "calculated", color: "#50e6dc" },
  { id: "accel", label: "Accel", unit: "g", kind: "calculated", color: "#ff5c38" },
  { id: "wind", label: "Wind", unit: "km/h", kind: "inferred", color: "#7f8a96" },
  { id: "grade", label: "Grade", unit: "%", kind: "calculated", color: "#ffbe46" },
  { id: "soc", label: "SoC", unit: "%", kind: "telemetry", color: "#50e6dc" },
  { id: "inside", label: "Inside", unit: "°C", kind: "telemetry", color: "#ffbe46" },
  { id: "outside", label: "Outside", unit: "°C", kind: "telemetry", color: "#7f8a96" },
  { id: "pack", label: "Pack", unit: "°C", kind: "telemetry", color: "#ff5c38" },
];

const canvas = document.getElementById("view");
const card = document.getElementById("card");
const file = document.getElementById("file");
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, preserveDrawingBuffer: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(window.innerWidth, window.innerHeight);
renderer.outputColorSpace = THREE.SRGBColorSpace;
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.3;
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
renderer.setClearColor(0x1a1d23, 1);

const scene = new THREE.Scene();
scene.fog = new THREE.FogExp2(0x4e5866, 0.0022);
scene.background = new THREE.Color(0x2a3038);
scene.add(new THREE.HemisphereLight(0xf4f7fb, 0x2a2d35, 0.6));
const key = new THREE.DirectionalLight(0xf4f4f2, 2.35);
key.position.set(6.2, 10.5, 4.2);
key.castShadow = true;
key.shadow.mapSize.set(2048, 2048);
key.shadow.bias = -0.0002;
key.shadow.normalBias = 0.035;
key.shadow.radius = 3.5;
const shadowCam = key.shadow.camera;
shadowCam.near = 0.4;
shadowCam.far = 36;
shadowCam.left = -7;
shadowCam.right = 7;
shadowCam.top = 7;
shadowCam.bottom = -7;
shadowCam.updateProjectionMatrix();
scene.add(key);
scene.add(key.target);
const fill = new THREE.DirectionalLight(0xe4e4e4, 0.72);
fill.position.set(-7.5, 5.5, -3.5);
scene.add(fill);
const rim = new THREE.DirectionalLight(0xd0d0d0, 0.32);
rim.position.set(-3, 4, -12);
scene.add(rim);

const ground = new THREE.Mesh(
  new THREE.CircleGeometry(900, 64),
  new THREE.MeshStandardMaterial({ color: 0x5b6573, roughness: 0.92, metalness: 0.04 })
);
ground.rotation.x = -Math.PI / 2;
ground.position.y = -0.04;
ground.receiveShadow = true;
scene.add(ground);
installEnvironment();

const camera = new THREE.PerspectiveCamera(38, window.innerWidth / window.innerHeight, 0.08, 900);
camera.position.set(0, 3.2, 11);
const lookTarget = new THREE.Vector3(0, 0.7, 0);
const camTmp = new THREE.Vector3();
const forward = new THREE.Vector3();
const right = new THREE.Vector3();
const camOff = new THREE.Vector3();

const orbit = { yaw: 0.62, pitch: 0.32, dist: 8.4, dragging: false, user: false, lx: 0, ly: 0 };
const head = { x: 0, y: 1, ready: false };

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
let apiSamples = [];
let signals = [];
let driveMeta = null;
let summary = null;
let playing = true;
let rate = 1;
let simTime = 0;
let duration = 1;
let series = {};
let markers = [];
let detailOpen = false;
let last = performance.now();
let cardTimer = 0;
const smoke = {
  frames: 0,
  ready: false,
  env: scene.environment != null,
  tone: renderer.toneMapping === THREE.ACESFilmicToneMapping ? "ACESFilmic" : "",
  output: renderer.outputColorSpace === THREE.SRGBColorSpace ? "srgb" : "",
  glb: false,
};
window.__replaySmoke = smoke;
let curbKg = null;
let gamma = null;
let massEffKg = null;

function roomEnvironment() {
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

function installEnvironment() {
  const pmrem = new THREE.PMREMGenerator(renderer);
  const room = roomEnvironment();
  scene.environment = pmrem.fromScene(room, 0.04).texture;
  scene.environmentIntensity = 0.9;
  room.dispose();
  pmrem.dispose();
}

function contactShadow() {
  const c = document.createElement("canvas");
  c.width = 256;
  c.height = 256;
  const g = c.getContext("2d");
  const grd = g.createRadialGradient(128, 128, 16, 128, 128, 122);
  grd.addColorStop(0, "rgba(0,0,0,0.78)");
  grd.addColorStop(0.42, "rgba(0,0,0,0.4)");
  grd.addColorStop(1, "rgba(0,0,0,0)");
  g.fillStyle = grd;
  g.fillRect(0, 0, 256, 256);
  const tex = new THREE.CanvasTexture(c);
  const mesh = new THREE.Mesh(
    new THREE.PlaneGeometry(5.4, 2.6),
    new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, opacity: 0.9 })
  );
  mesh.rotation.x = -Math.PI / 2;
  mesh.position.y = 0.03;
  mesh.renderOrder = 1;
  mesh.userData.contact = true;
  return mesh;
}

function shadowCasters(obj) {
  obj.traverse((n) => {
    if (!n.isMesh || n.userData.contact) return;
    n.castShadow = true;
    n.receiveShadow = true;
  });
}

function aimKey(pos) {
  key.target.position.set(pos.x, pos.y + 0.7, pos.z);
  key.position.set(pos.x + 6.2, pos.y + 10.5, pos.z + 4.2);
}

function groupedKg(kg) {
  return String(Math.round(kg)).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

function applyMassLabel() {
  const el = document.getElementById("mass-label");
  if (!el || curbKg == null) return;
  el.textContent = `${groupedKg(curbKg)} kg curb, no occupants`;
}

function readKernelMass() {
  const probe = JSON.stringify({
    target_speed_ms: 10,
    samples: [
      { t_s: 0, v_ms: 10, pack_power_w: 0, grade_pct: 0 },
      { t_s: 1, v_ms: 10, pack_power_w: 0, grade_pct: 0 },
    ],
  });
  let out = null;
  try { out = JSON.parse(solve_counterfactual_json(probe)); } catch (e) { out = null; }
  const veh = out && out.ok && out.vehicle;
  if (!veh || !Number.isFinite(veh.mass_kg) || !Number.isFinite(veh.gamma) || !Number.isFinite(veh.mass_eff_kg)) return;
  curbKg = veh.mass_kg;
  gamma = veh.gamma;
  massEffKg = veh.mass_eff_kg;
  smoke.curbKg = curbKg;
  smoke.gamma = gamma;
  applyMassLabel();
}

function mm(v) { return v * 0.001; }
function clamp(v, a, b) { return Math.max(a, Math.min(b, v)); }
function isGlitch(a) { return Number.isFinite(a) && Math.abs(a - AX_GLITCH) <= 0.05; }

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
    for (let i = 0; i < n; i += 1) {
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
  for (let r = 0; r < rings.length - 1; r += 1) {
    for (let i = 0; i < n; i += 1) {
      const a = r * n + i;
      const b = r * n + ((i + 1) % n);
      const c = (r + 1) * n + i;
      const d = (r + 1) * n + ((i + 1) % n);
      idx.push(a, c, b, b, c, d);
    }
  }
  const fan = (ringIndex, flip) => {
    const base = ringIndex * n;
    for (let i = 1; i < n - 1; i += 1) {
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

function glowTexture(rgb) {
  const c = document.createElement("canvas");
  c.width = 128;
  c.height = 128;
  const g = c.getContext("2d");
  const grd = g.createRadialGradient(64, 64, 4, 64, 64, 64);
  grd.addColorStop(0, `rgba(${rgb},0.95)`);
  grd.addColorStop(0.4, `rgba(${rgb},0.28)`);
  grd.addColorStop(1, `rgba(${rgb},0)`);
  g.fillStyle = grd;
  g.fillRect(0, 0, 128, 128);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

const glowWhite = glowTexture("234,244,255");
const glowRed = glowTexture("255,70,54");

function sprite(tex, color, scaleX, scaleY) {
  const mat = new THREE.SpriteMaterial({
    map: tex,
    color,
    transparent: true,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  });
  const s = new THREE.Sprite(mat);
  s.scale.set(scaleX, scaleY, 1);
  return s;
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
    const front = !!w.userData.front;
    const od = mm(front ? spec.rotor_front_od_mm : spec.rotor_rear_od_mm);
    const th = mm(front ? spec.rotor_front_thick_mm : spec.rotor_rear_thick_mm);
    const disc = new THREE.Mesh(new THREE.CylinderGeometry(od / 2, od / 2, th, 32), front ? mats.front : mats.rear);
    disc.geometry.rotateX(Math.PI / 2);
    disc.position.z = (w.userData.outer || 1) * (0.11 + th);
    w.add(disc);
  });
  group.userData.rotorFront = mats.front;
  group.userData.rotorRear = mats.rear;
  group.userData.rimFront = rims.front;
  group.userData.rimRear = rims.rear;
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
    group.userData.shell.push(lamp);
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

function makeArrow() {
  const g = new THREE.Group();
  const mat = new THREE.MeshBasicMaterial({
    color: 0xff5c38,
    transparent: true,
    opacity: 0.92,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  });
  const shaft = new THREE.Mesh(new THREE.CylinderGeometry(0.018, 0.018, 0.82, 8), mat);
  shaft.rotation.z = -Math.PI / 2;
  shaft.position.x = 0.41;
  const head = new THREE.Mesh(new THREE.ConeGeometry(0.055, 0.18, 10), mat);
  head.rotation.z = -Math.PI / 2;
  head.position.x = 0.91;
  g.add(shaft, head);
  g.userData.mat = mat;
  return g;
}

function makeCar(ghost, wireColor) {
  const wire = Number.isFinite(wireColor);
  const H = mm(spec.height_mm);
  const W = mm(spec.width_excl_mirrors_mm);
  const wb = mm(spec.wheelbase_mm);
  const of = mm(spec.overhang_front_mm);
  const orr = mm(spec.overhang_rear_mm);
  const gc = mm(spec.ground_clearance_mm);
  const trackF = mm(spec.track_front_mm);
  const trackR = mm(spec.track_rear_mm);
  const tireR = mm(spec.tire_od_mm) / 2;
  const spinR = tireRadiusM(spec) || tireR;
  const tireW = mm(spec.tire_width_mm);
  const packH = mm(spec.pack_height_mm);
  const x0 = -(wb / 2 + orr);
  const x1 = wb / 2 + of;
  const group = new THREE.Group();
  group.userData.shell = [];
  const chosen = new URLSearchParams(location.search).get("paint") === "quicksilver"
    ? { color: 0x9a9ea2, metalness: 0.8, roughness: 0.22, clearcoat: 1, clearcoatRoughness: 0.05 }
    : { color: 0x46494d, metalness: 0.65, roughness: 0.3, clearcoat: 1, clearcoatRoughness: 0.05 };
  const paint = new THREE.MeshPhysicalMaterial({
    color: wire ? wireColor : ghost ? 0x9ec4de : chosen.color,
    emissive: wire ? wireColor : 0x000000,
    emissiveIntensity: wire ? 0.8 : 0,
    metalness: wire ? 0.08 : ghost ? 0.2 : chosen.metalness,
    roughness: wire ? 0.42 : ghost ? 0.55 : chosen.roughness,
    clearcoat: ghost || wire ? 0 : chosen.clearcoat,
    clearcoatRoughness: chosen.clearcoatRoughness,
    transparent: ghost || wire,
    opacity: wire ? 0.72 : ghost ? 0.28 : 1,
    depthWrite: !ghost && !wire,
    wireframe: wire,
  });
  const glassMat = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0x1c2128,
    emissive: wire ? wireColor : 0x000000,
    emissiveIntensity: wire ? 0.25 : 0,
    metalness: 0.08,
    roughness: 0.06,
    transparent: true,
    opacity: wire ? 0.22 : ghost ? 0.18 : 0.45,
    depthWrite: false,
    wireframe: wire,
  });
  const body = new THREE.Mesh(loft(x0, x1, bodyRows(H, W, gc), 28, 1), paint);
  const glassRows = [
    [0.3, 1.15, H * 0.99, (W / 2) * 0.86],
    [0.42, 1.25, H * 1.002, (W / 2) * 0.82],
    [0.58, 1.2, H * 0.99, (W / 2) * 0.8],
    [0.7, 1.05, 1.35, (W / 2) * 0.7],
  ];
  const glass = new THREE.Mesh(loft(x0, x1, glassRows, 18, 1.01), glassMat);
  group.add(body, glass);
  group.userData.shell.push(body, glass);
  const lampMat = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0xeaf4ff,
    emissive: wire ? wireColor : 0xeaf4ff,
    emissiveIntensity: wire ? 0.9 : ghost ? 0.35 : 1.6,
    transparent: ghost || wire,
    opacity: wire ? 0.55 : ghost ? 0.4 : 1,
    wireframe: wire,
    depthWrite: !wire,
  });
  const tailMat = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0xff2c2c,
    emissive: wire ? wireColor : 0xff1c1c,
    emissiveIntensity: wire ? 0.7 : ghost ? 0.35 : 0.45,
    transparent: ghost || wire,
    opacity: wire ? 0.55 : ghost ? 0.4 : 1,
    wireframe: wire,
    depthWrite: !wire,
  });
  if (spec.front_light_bar) {
    const bar = new THREE.Mesh(new THREE.BoxGeometry(0.035, 0.028, 1.55), lampMat);
    bar.position.set(x1 - 0.05, 0.78, 0);
    group.add(bar);
    group.userData.shell.push(bar);
    const glow = sprite(glowWhite, 0xeaf4ff, 1.9, 0.28);
    glow.position.set(x1 + 0.05, 0.78, 0);
    group.add(glow);
    group.userData.shell.push(glow);
  } else {
    [-0.62, 0.62].forEach((z) => {
      const lamp = new THREE.Mesh(new THREE.BoxGeometry(0.06, 0.07, 0.22), lampMat);
      lamp.position.set(x1 - 0.04, 0.72, z);
      group.add(lamp);
      group.userData.shell.push(lamp);
      const glow = sprite(glowWhite, 0xeaf4ff, 0.38, 0.16);
      glow.position.set(x1 + 0.02, 0.72, z);
      group.add(glow);
      group.userData.shell.push(glow);
    });
  }
  const tail = new THREE.Mesh(new THREE.BoxGeometry(0.03, 0.032, 1.28), tailMat);
  tail.position.set(x0 + 0.08, 0.9, 0);
  group.add(tail);
  const tailGlow = sprite(glowRed, 0xff3a32, 1.45, 0.16);
  tailGlow.position.set(x0 - 0.02, 0.9, 0);
  tailGlow.material.opacity = 0.25;
  group.add(tailGlow);
  group.userData.shell.push(tail, tailGlow);
  group.userData.tailMat = tailMat;
  group.userData.tailGlow = tailGlow;
  const ext = mm(spec.width_mirrors_out_mm - spec.width_excl_mirrors_mm) / 2;
  const mirrorMat = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0x2a3036,
    roughness: 0.4,
    metalness: 0.4,
    transparent: ghost || wire,
    opacity: wire ? 0.45 : ghost ? 0.34 : 1,
    wireframe: wire,
    depthWrite: !wire,
  });
  [-1, 1].forEach((s) => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(0.22, 0.1, ext), mirrorMat);
    m.position.set(0.35, 1.05, s * (W / 2 + ext / 2));
    group.add(m);
    group.userData.shell.push(m);
  });
  const rubber = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0x141414,
    roughness: 0.92,
    transparent: ghost || wire,
    opacity: wire ? 0.4 : ghost ? 0.34 : 1,
    wireframe: wire,
    depthWrite: !wire,
  });
  const rim = new THREE.MeshStandardMaterial({
    color: wire ? wireColor : 0xc5ccd2,
    metalness: 0.86,
    roughness: 0.28,
    transparent: ghost || wire,
    opacity: wire ? 0.45 : ghost ? 0.34 : 1,
    wireframe: wire,
    depthWrite: !wire,
  });
  const blurMat = new THREE.MeshBasicMaterial({
    color: 0xd5dbe3,
    transparent: true,
    opacity: 0,
    depthWrite: false,
    side: THREE.DoubleSide,
  });
  const wheels = [];
  const mounts = [];
  [[wb / 2, trackF / 2, true], [wb / 2, -trackF / 2, true], [-wb / 2, trackR / 2, false], [-wb / 2, -trackR / 2, false]].forEach(([x, z, front]) => {
    const mount = new THREE.Group();
    const spin = new THREE.Group();
    spin.userData.front = front;
    spin.userData.outer = Math.sign(z) || 1;
    const tire = new THREE.Mesh(new THREE.CylinderGeometry(tireR, tireR, tireW, 28), rubber);
    tire.geometry.rotateX(Math.PI / 2);
    spin.add(tire);
    for (let k = 0; k < 5; k += 1) {
      const a = (k / 5) * Math.PI * 2;
      const spoke = new THREE.Mesh(new THREE.BoxGeometry(tireR * 0.72, tireR * 0.07, 0.02), rim);
      spoke.position.set(Math.cos(a) * tireR * 0.34, Math.sin(a) * tireR * 0.34, spin.userData.outer * 0.02);
      spoke.rotation.z = a;
      spin.add(spoke);
    }
    const hub = new THREE.Mesh(new THREE.CylinderGeometry(tireR * 0.16, tireR * 0.16, 0.04, 16), rim);
    hub.geometry.rotateX(Math.PI / 2);
    hub.position.z = spin.userData.outer * 0.03;
    spin.add(hub);
    const blur = new THREE.Mesh(new THREE.CircleGeometry(tireR * 0.78, 32), blurMat);
    blur.position.z = spin.userData.outer * (tireW * 0.55);
    mount.add(spin);
    mount.add(blur);
    mount.position.set(x, tireR, z);
    group.add(mount);
    wheels.push(spin);
    mounts.push(mount);
  });
  const packMat = new THREE.MeshBasicMaterial({
    color: 0x3fe0ff,
    transparent: true,
    opacity: 0.55,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  });
  const belly = new THREE.Mesh(new THREE.BoxGeometry(wb * 0.86, packH, W * 0.72), packMat);
  belly.position.set(0, 0.02 + packH / 2, 0);
  group.add(belly);
  group.userData.wheels = wheels;
  group.userData.wheelMounts = mounts;
  group.userData.belly = belly;
  group.userData.packMat = packMat;
  group.userData.blurMat = blurMat;
  group.userData.tireR = spinR;
  group.userData.contacts = wheels.map((w) => mounts[wheels.indexOf(w)].position.clone().setY(0.05));
  if (!ghost && !wire) {
    addRotors(group);
    addSignals(group, x0, x1, W);
    const arrows = { wheels: [], aero: makeArrow(), roll: makeArrow() };
    wheels.forEach(() => {
      const arrow = makeArrow();
      group.add(arrow);
      arrows.wheels.push(arrow);
    });
    group.add(arrows.aero, arrows.roll);
    group.userData.arrows = arrows;
  }
  group.scale.setScalar(1);
  return group;
}

async function adoptModel(group) {
  try {
    const res = await fetch("/assets/model-y.glb", { cache: "no-store" });
    if (!res.ok) return;
    const buf = await res.arrayBuffer();
    const requested = new URLSearchParams(window.location.search).get("paint");
    const model = await parseGlb(THREE, buf, {
      paint: requested === "quicksilver"
        ? { color: 0x9a9ea2, metalness: 0.8, roughness: 0.22, clearcoat: 1, clearcoatRoughness: 0.05 }
        : { color: 0x46494d, metalness: 0.65, roughness: 0.3, clearcoat: 1, clearcoatRoughness: 0.05 },
    });
    if (!model) return;
    placeContract(THREE, model, spec);
    group.userData.shell.forEach((mesh) => { mesh.visible = false; });
    if (hasGlbWheels(model)) group.userData.wheelMounts.forEach((mesh) => { mesh.visible = false; });
    group.add(model);
    group.userData.glb = model;
    shadowCasters(model);
    smoke.glb = true;
  } catch (e) {
    smoke.glb = false;
  }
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
  const half = 3.6;
  let tx = 0;
  let tz = 1;
  for (let i = 0; i < count; i += 1) {
    const e0 = at(i, "east_m");
    const n0 = at(i, "north_m");
    const e1 = at(Math.min(count - 1, i + 1), "east_m");
    const n1 = at(Math.min(count - 1, i + 1), "north_m");
    const de = e1 - e0;
    const dn = n1 - n0;
    const m = Math.hypot(de, dn);
    if (m > 0.2) { tx = de / m; tz = dn / m; }
    const fx = tx;
    const fz = -tz;
    const len = Math.hypot(fx, fz) || 1;
    const rx = -fz / len;
    const rz = fx / len;
    const y = at(i, "up_m") + 0.02;
    const x = e0;
    const z = -n0;
    pos.push(x + rx * half, y, z + rz * half, x - rx * half, y, z - rz * half);
  }
  const idx = [];
  for (let i = 0; i < count - 1; i += 1) {
    const a = i * 2;
    idx.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(idx);
  geo.computeVertexNormals();
  road = new THREE.Mesh(geo, new THREE.MeshStandardMaterial({ color: 0x1c222b, roughness: 0.94, metalness: 0, side: THREE.DoubleSide }));
  road.receiveShadow = true;
  scene.add(road);
  const line = (arr, color) => {
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.Float32BufferAttribute(arr, 3));
    return new THREE.Line(g, new THREE.LineBasicMaterial({ color }));
  };
  const center = [];
  const left = [];
  const rightEdge = [];
  const edge = half - 0.18;
  let ex = 0;
  let ez = 1;
  for (let i = 0; i < count; i += 1) {
    const e0 = at(i, "east_m");
    const n0 = at(i, "north_m");
    const e1 = at(Math.min(count - 1, i + 1), "east_m");
    const n1 = at(Math.min(count - 1, i + 1), "north_m");
    const de = e1 - e0;
    const dn = n1 - n0;
    const m = Math.hypot(de, dn);
    if (m > 0.2) { ex = de / m; ez = dn / m; }
    const rx = ez;
    const rz = ex;
    const y = at(i, "up_m") + 0.04;
    center.push(e0, y, -n0);
    left.push(e0 + rx * edge, y, -n0 + rz * edge);
    rightEdge.push(e0 - rx * edge, y, -n0 - rz * edge);
  }
  trail = new THREE.Group();
  trail.add(line(center, 0xf2c14e), line(left, 0xe8eef5), line(rightEdge, 0xe8eef5));
  scene.add(trail);
}

function at(i, name) {
  return pack[i * stride + fields[name]];
}

function frameAtSim(sim) {
  const tStart = at(0, "t_s");
  const target = tStart + Math.max(0, Math.min(duration, sim));
  let i = 0;
  while (i < count - 2 && at(i + 1, "t_s") < target) i += 1;
  const span = Math.max(1e-4, at(i + 1, "t_s") - at(i, "t_s"));
  const u = clamp((target - at(i, "t_s")) / span, 0, 1);
  return { i, u, t: target };
}

function mix(i, u, name) {
  return at(i, name) * (1 - u) + at(i + 1, name) * u;
}

function accelAt(i) {
  if (i < 1) return 0;
  const dt = at(i, "t_s") - at(i - 1, "t_s");
  if (!(dt > 0.05)) return 0;
  const a = (at(i, "v_real_ms") - at(i - 1, "v_real_ms")) / dt;
  if (isGlitch(a)) return null;
  return a;
}

function place(group, east, north, up, yaw, grade) {
  group.position.set(east, up, -north);
  group.rotation.order = "YXZ";
  group.rotation.y = Math.PI / 2 - yaw;
  const s = clamp(grade, -1, 1);
  group.rotation.x = Math.asin(s);
}

function aimHeading(tx, ty) {
  const m = Math.hypot(tx, ty);
  if (m < 1e-4) return Math.atan2(head.x, head.y);
  const nx = tx / m;
  const ny = ty / m;
  if (!head.ready) {
    head.x = nx;
    head.y = ny;
    head.ready = true;
  } else {
    head.x = head.x * 0.82 + nx * 0.18;
    head.y = head.y * 0.82 + ny * 0.18;
  }
  return Math.atan2(head.x, head.y);
}

function signalById(id) {
  return signals.find((s) => s.id === id) || null;
}

function signalAt(sig, t) {
  if (!sig || !sig.samples || !sig.samples.length) return null;
  const pts = sig.samples;
  if (sig.held) return { v: pts[0].v, interpolated: false, kind: sig.kind, source: sig.source || "" };
  if (t <= pts[0].t_s) return { v: pts[0].v, interpolated: false, kind: sig.kind, source: sig.source || "" };
  const last = pts[pts.length - 1];
  if (t >= last.t_s) return { v: last.v, interpolated: false, kind: sig.kind, source: sig.source || "" };
  let i = 0;
  while (i < pts.length - 2 && pts[i + 1].t_s < t) i += 1;
  const a = pts[i];
  const b = pts[i + 1];
  const span = b.t_s - a.t_s;
  const u = span > 0 ? (t - a.t_s) / span : 0;
  const near = u < 0.02 || u > 0.98;
  return {
    v: a.v * (1 - u) + b.v * u,
    interpolated: !near,
    kind: sig.kind,
    source: sig.source || "",
  };
}

function tempColor(celsius) {
  const stops = [
    { t: -5, c: [0x1e, 0x4b, 0xd8] },
    { t: 15, c: [0x3f, 0xe0, 0xff] },
    { t: 35, c: [0xff, 0xc2, 0x3a] },
    { t: 55, c: [0xff, 0x2d, 0x2d] },
  ];
  let i = 1;
  while (i < stops.length && stops[i].t < celsius) i += 1;
  const b = stops[Math.min(i, stops.length - 1)];
  const a = stops[Math.max(0, Math.min(i, stops.length - 1) - 1)];
  const u = b.t === a.t ? 1 : clamp((celsius - a.t) / (b.t - a.t), 0, 1);
  const mixc = (k) => (a.c[k] + (b.c[k] - a.c[k]) * u) / 255;
  return new THREE.Color(mixc(0), mixc(1), mixc(2));
}

function nearestSample(t) {
  if (!apiSamples.length) return null;
  let best = apiSamples[0];
  let bestD = Infinity;
  apiSamples.forEach((s) => {
    const d = Math.abs(s.t_s - t);
    if (d < bestD) { bestD = d; best = s; }
  });
  return best;
}

function setArrow(arrow, origin, length, color, backward) {
  if (!arrow) return;
  const show = length > 0.04;
  arrow.visible = show;
  if (!show) return;
  arrow.position.copy(origin);
  arrow.rotation.set(0, 0, backward ? Math.PI : 0);
  arrow.scale.set(length, 1, 1);
  arrow.userData.mat.color.set(color);
}

function updateForces(i, u) {
  const arrows = realCar && realCar.userData.arrows;
  if (!arrows) return;
  const a = accelAt(i);
  const power = mix(i, u, "p_wheel_w");
  const per = a == null || massEffKg == null ? 0 : (massEffKg * a) / 4;
  const len = Math.min(6, Math.abs(per) / 1000);
  let color = 0x7f8a96;
  if (a != null && a > 0.15 && power >= -50) color = 0xff5c38;
  else if (power < -50) {
    const g = clamp(Math.abs(power) / 40000, 0, 1);
    color = new THREE.Color(0x7f8a96).lerp(new THREE.Color(0x50e6dc), g).getHex();
  }
  realCar.userData.contacts.forEach((pos, n) => {
    setArrow(arrows.wheels[n], pos, a == null ? 0 : len, color, per < 0);
  });
  const aero = Math.abs(mix(i, u, "f_aero_n"));
  const rollN = Math.abs(mix(i, u, "f_roll_n"));
  const nose = new THREE.Vector3(0.2, 0.82, 0);
  const belly = new THREE.Vector3(0.2, 0.28, 0);
  setArrow(arrows.aero, nose, Math.min(6, aero / 1000), 0x8aa4b0, true);
  setArrow(arrows.roll, belly, Math.min(6, rollN / 1000), 0xffbe46, true);
}

function paintPack(t, power, now) {
  const mat = realCar.userData.packMat;
  if (!mat) return;
  const temp = packTemp(t);
  if (temp) mat.color.copy(tempColor(temp.v));
  else mat.color.set(0x3fe0ff);
  const mag = clamp(Math.abs(power) / 70000, 0, 1);
  const pulse = 0.45 + 0.55 * mag * (0.72 + 0.28 * Math.sin(now / 1000 * (1.4 + mag * 4)));
  mat.opacity = 0.22 + 0.5 * pulse;
}

function packTemp(t) {
  const lo = signalAt(signalById("pack_min_c"), t);
  const hi = signalAt(signalById("pack_max_c"), t);
  if (lo && hi) return { v: 0.5 * (lo.v + hi.v), interpolated: lo.interpolated || hi.interpolated, kind: "telemetry" };
  return lo || hi;
}

function defaultHud() {
  return {
    elapsed: true,
    clock: true,
    speed: true,
    graphs: { speed: true, power: true, regen: false, accel: false, wind: true, grade: false, soc: false, inside: false, outside: false, pack: false },
  };
}

function presetHud(name) {
  const hud = defaultHud();
  if (name === "clean") {
    hud.elapsed = false;
    hud.clock = false;
    hud.speed = false;
    Object.keys(hud.graphs).forEach((k) => { hud.graphs[k] = false; });
  } else if (name === "driver") {
    hud.graphs.regen = true;
  } else if (name === "engineer") {
    Object.keys(hud.graphs).forEach((k) => { hud.graphs[k] = true; });
  }
  hud.preset = name;
  return hud;
}

function loadHud() {
  const base = defaultHud();
  try {
    const saved = JSON.parse(localStorage.getItem(HUD_KEY) || "null");
    if (!saved || !saved.graphs) return base;
    base.elapsed = !!saved.elapsed;
    base.clock = !!saved.clock;
    base.speed = saved.speed !== false;
    Object.keys(base.graphs).forEach((k) => { if (k in saved.graphs) base.graphs[k] = !!saved.graphs[k]; });
    base.preset = saved.preset || "";
    return base;
  } catch (e) {
    return base;
  }
}

let hud = loadHud();

function saveHud() {
  localStorage.setItem(HUD_KEY, JSON.stringify(hud));
}

function graphAvailable(id) {
  if (!count) return false;
  if (id === "speed" || id === "power" || id === "regen" || id === "accel") return true;
  if (id === "grade") return fields && fields.sin_grade != null;
  if (id === "wind") return !!signalById("headwind_kmh");
  if (id === "soc") return !!signalById("soc_pct");
  if (id === "inside") return !!signalById("inside_c");
  if (id === "outside") return !!signalById("outside_c");
  if (id === "pack") return !!(signalById("pack_min_c") || signalById("pack_max_c"));
  return false;
}

function kindFor(id) {
  if (id === "grade" && driveMeta && driveMeta.grade === "inferred") return "inferred";
  if (id === "wind") return "inferred";
  const def = GRAPH_DEFS.find((g) => g.id === id);
  return def ? def.kind : "calculated";
}

function buildSeries() {
  series = { speed: [], power: [], regen: [], accel: [], grade: [] };
  for (let i = 0; i < count; i += 1) {
    const v = at(i, "v_real_ms");
    const p = at(i, "p_wheel_w");
    const a = accelAt(i);
    series.speed.push(v * 3.6);
    series.power.push(p / 1000);
    series.regen.push(Math.min(0, p) / 1000);
    series.accel.push(a == null ? null : a / G_MPS2);
    series.grade.push(at(i, "sin_grade") * 100);
  }
  const pull = (id, sigId, map) => {
    const sig = signalById(sigId);
    if (!sig) return;
    series[id] = [];
    for (let i = 0; i < count; i += 1) {
      const got = signalAt(sig, at(i, "t_s"));
      series[id].push(got ? map(got.v) : null);
    }
  };
  pull("wind", "headwind_kmh", (v) => v);
  pull("soc", "soc_pct", (v) => v);
  pull("inside", "inside_c", (v) => v);
  pull("outside", "outside_c", (v) => v);
  if (signalById("pack_min_c") || signalById("pack_max_c")) {
    series.pack = [];
    for (let i = 0; i < count; i += 1) {
      const got = packTemp(at(i, "t_s"));
      series.pack.push(got ? got.v : null);
    }
  }
}

function seriesValue(id, i, u) {
  const row = series[id];
  if (!row) return null;
  const a = row[i];
  const b = row[Math.min(row.length - 1, i + 1)];
  if (a == null || b == null) return a == null ? b : a;
  return a * (1 - u) + b * u;
}

function renderGraphs() {
  const host = document.getElementById("graphs");
  host.innerHTML = "";
  GRAPH_DEFS.forEach((def) => {
    const have = graphAvailable(def.id);
    const show = hud.graphs[def.id] && (have || def.id === "wind");
    if (!show) return;
    const cardEl = document.createElement("button");
    cardEl.type = "button";
    cardEl.className = have ? "graph" : "graph off";
    cardEl.dataset.graph = def.id;
    cardEl.disabled = !have;
    const title = document.createElement("b");
    title.textContent = def.label;
    const val = document.createElement("span");
    val.dataset.value = def.id;
    title.appendChild(val);
    const cv = document.createElement("canvas");
    cv.width = 360;
    cv.height = 72;
    const note = document.createElement("i");
    note.textContent = have ? (kindFor(def.id) === "inferred" ? "inferred" : def.kind === "telemetry" ? "telemetry" : "calculated") : "no wind data";
    cardEl.appendChild(title);
    cardEl.appendChild(cv);
    cardEl.appendChild(note);
    cardEl.addEventListener("click", (event) => {
      const rect = cardEl.getBoundingClientRect();
      const frac = clamp((event.clientX - rect.left) / rect.width, 0, 1);
      seek(frac * duration);
      playing = false;
      openDetail(simTime);
    });
    host.appendChild(cardEl);
  });
}

function drawGraphs(i, u) {
  document.querySelectorAll(".graph").forEach((el) => {
    const id = el.dataset.graph;
    const cv = el.querySelector("canvas");
    const row = series[id] || [];
    const ctx = cv.getContext("2d");
    const w = cv.width;
    const h = cv.height;
    ctx.clearRect(0, 0, w, h);
    const nums = row.filter((v) => v != null && Number.isFinite(v));
    if (nums.length) {
      let lo = Math.min.apply(null, nums);
      let hi = Math.max.apply(null, nums);
      if (hi === lo) { hi += 1; lo -= 1; }
      const def = GRAPH_DEFS.find((g) => g.id === id);
      ctx.beginPath();
      ctx.strokeStyle = def.color;
      ctx.lineWidth = 2;
      let started = false;
      row.forEach((v, n) => {
        if (v == null || !Number.isFinite(v)) { started = false; return; }
        const x = (n / Math.max(1, row.length - 1)) * (w - 8) + 4;
        const y = h - 8 - ((v - lo) / (hi - lo)) * (h - 16);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      });
      ctx.stroke();
      const play = duration > 0 ? simTime / duration : 0;
      const px = play * (w - 8) + 4;
      ctx.strokeStyle = "rgba(244,247,251,0.9)";
      ctx.beginPath();
      ctx.moveTo(px, 4);
      ctx.lineTo(px, h - 4);
      ctx.stroke();
    }
    const val = el.querySelector("[data-value]");
    const current = seriesValue(id, i, u);
    val.textContent = current == null || !Number.isFinite(current) ? "—" : `${current.toFixed(id === "accel" ? 2 : 0)} ${defUnit(id)}`;
  });
}

function defUnit(id) {
  const def = GRAPH_DEFS.find((g) => g.id === id);
  return def ? def.unit : "";
}

function applyHudVisibility() {
  document.getElementById("elapsed").classList.toggle("hidden", !hud.elapsed);
  document.getElementById("clock").classList.toggle("hidden", !hud.clock);
  document.getElementById("speed-readout").classList.toggle("hidden", !hud.speed);
  const pedal = signalById("pedal_pct");
  document.getElementById("pedal").classList.toggle("hidden", !pedal || !hud.speed);
  renderGraphs();
  renderSettings();
}

function renderSettings() {
  const pop = document.getElementById("popover");
  pop.innerHTML = "";
  const title = document.createElement("p");
  title.textContent = "Presets";
  pop.appendChild(title);
  const presets = document.createElement("div");
  presets.className = "presets";
  ["clean", "driver", "engineer"].forEach((name) => {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = name;
    b.className = hud.preset === name ? "on" : "";
    b.addEventListener("click", () => {
      hud = presetHud(name);
      saveHud();
      applyHudVisibility();
    });
    presets.appendChild(b);
  });
  pop.appendChild(presets);
  const toggles = [
    ["elapsed", "T+ elapsed"],
    ["clock", "Time of day"],
    ["speed", "Speed readout"],
  ];
  toggles.forEach(([key, label]) => {
    pop.appendChild(toggleRow(label, hud[key], (on) => {
      hud[key] = on;
      hud.preset = "";
      saveHud();
      applyHudVisibility();
    }));
  });
  GRAPH_DEFS.forEach((def) => {
    const have = graphAvailable(def.id);
    const missing = def.id === "wind" ? "no wind data" : "no samples";
    const row = toggleRow(have ? def.label : `${def.label} · ${missing}`, have && hud.graphs[def.id], (on) => {
      hud.graphs[def.id] = on;
      hud.preset = "";
      saveHud();
      applyHudVisibility();
    });
    if (!have) {
      row.classList.add("off");
      row.querySelector("input").disabled = true;
    }
    pop.appendChild(row);
  });
}

function toggleRow(label, on, change) {
  const row = document.createElement("label");
  row.className = "row";
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = !!on;
  input.addEventListener("change", () => change(input.checked));
  const text = document.createElement("span");
  text.textContent = label;
  row.appendChild(input);
  row.appendChild(text);
  return row;
}

function offsetSec(iso) {
  const m = /([+-])(\d{2}):(\d{2})$/.exec(iso || "");
  if (!m) return /Z$/i.test(iso || "") ? 0 : null;
  return (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 3600 + Number(m[3]) * 60);
}

function clockText(t) {
  if (!driveMeta || !Number.isFinite(driveMeta.started_ts)) return null;
  const off = offsetSec(driveMeta.started_at);
  if (off == null) return null;
  const d = new Date((driveMeta.started_ts + t + off) * 1000);
  const h = d.getUTCHours();
  const mi = d.getUTCMinutes();
  const s = d.getUTCSeconds();
  const h12 = h % 12 === 0 ? 12 : h % 12;
  return `${h12}:${String(mi).padStart(2, "0")}:${String(s).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
}

function buildMarkers() {
  markers = [];
  const t0 = at(0, "t_s");
  const events = (driveMeta && driveMeta.events) || [];
  events.forEach((ev) => {
    if (ev.published === false) return;
    if (isGlitch(ev.decel_mps2)) return;
    markers.push({ t: ev.t_s - t0, kind: "brake", label: "Hard brake" });
  });
  let lastAccel = -10;
  for (let i = 1; i < count; i += 1) {
    const sample = apiSamples[i + 1];
    if (sample && sample.interpolated) continue;
    const a = accelAt(i);
    if (a != null && a > 2.5 && at(i, "t_s") - t0 - lastAccel > 3) {
      markers.push({ t: at(i, "t_s") - t0, kind: "accel", label: "Hard accel" });
      lastAccel = at(i, "t_s") - t0;
    }
  }
  let best = null;
  for (let i = 0; i < count; i += 1) {
    const p = at(i, "p_wheel_w");
    if (best == null || p < best.p) best = { p, t: at(i, "t_s") - t0 };
  }
  if (best && best.p < -500) markers.push({ t: best.t, kind: "regen", label: "Max regen" });
  const host = document.getElementById("markers");
  host.innerHTML = "";
  const colors = { brake: "#ffbe46", accel: "#ff5c38", regen: "#50e6dc" };
  markers.forEach((m) => {
    const b = document.createElement("button");
    b.type = "button";
    b.title = m.label;
    b.style.left = `${clamp(m.t / duration, 0, 1) * 100}%`;
    b.style.background = colors[m.kind];
    b.addEventListener("click", (event) => {
      event.stopPropagation();
      seek(m.t);
      playing = false;
      openDetail(m.t);
    });
    host.appendChild(b);
  });
}

function seek(sim) {
  simTime = clamp(sim, 0, duration);
  const scrub = document.getElementById("scrub");
  scrub.value = String(Math.round((simTime / duration) * 10000));
}

function tag(text, cls) {
  const s = document.createElement("span");
  s.className = cls || "";
  s.textContent = text;
  return s;
}

function provenanceBits(interpolated, kind, source) {
  const bits = [];
  if (kind) bits.push(kind);
  if (source === "weather") bits.push("weather");
  if (interpolated) bits.push("interpolated");
  else bits.push("sample");
  return bits.join(" · ");
}

function openDetail(sim) {
  detailOpen = true;
  const { i, u, t } = frameAtSim(sim);
  const panel = document.getElementById("detail");
  panel.classList.add("open");
  panel.innerHTML = "";
  const close = document.createElement("button");
  close.type = "button";
  close.textContent = "Close";
  close.addEventListener("click", () => {
    detailOpen = false;
    panel.classList.remove("open");
  });
  const h = document.createElement("h2");
  h.textContent = `T+ ${Math.round(sim)} s`;
  const sub = document.createElement("div");
  sub.className = "sub";
  const clock = clockText(t);
  const sample = nearestSample(t);
  const sampleFlag = sample && sample.interpolated;
  const between = u > 0.02 && u < 0.98;
  sub.textContent = [clock, between || sampleFlag ? "playhead interpolated" : "playhead on a sample"].filter(Boolean).join(" · ");
  const list = document.createElement("ul");
  const add = (name, value, meta) => {
    const li = document.createElement("li");
    const b = document.createElement("b");
    b.textContent = `${name} ${value}`;
    li.appendChild(b);
    li.appendChild(document.createElement("br"));
    li.appendChild(tag(meta));
    list.appendChild(li);
  };
  const speed = mix(i, u, "v_real_ms") * 3.6;
  add("Speed", `${speed.toFixed(1)} km/h`, provenanceBits(between || sampleFlag, "calculated"));
  const power = mix(i, u, "p_wheel_w");
  add("Power", `${(power / 1000).toFixed(1)} kW`, provenanceBits(between || sampleFlag, "calculated"));
  const a = accelAt(u > 0.5 ? Math.min(count - 1, i + 1) : i);
  if (a == null) add("Acceleration", "withheld", "known −21.4 m/s² glitch");
  else add("Acceleration", `${(a / G_MPS2).toFixed(2)} g`, provenanceBits(between || sampleFlag, "calculated"));
  const gradeKind = driveMeta && driveMeta.grade === "inferred" ? "inferred" : "calculated";
  add("Grade", `${(mix(i, u, "sin_grade") * 100).toFixed(1)} %`, provenanceBits(between || sampleFlag, gradeKind));
  const extras = [
    ["SoC", "soc_pct", (v) => `${v.toFixed(1)} %`],
    ["Wind", "headwind_kmh", (v) => `${v.toFixed(1)} km/h`],
    ["Inside", "inside_c", (v) => `${v.toFixed(1)} °C`],
    ["Outside", "outside_c", (v) => `${v.toFixed(1)} °C`],
  ];
  extras.forEach(([label, id, fmt]) => {
    const got = signalAt(signalById(id), t);
    if (!got) return;
    const kind = id === "headwind_kmh" ? "inferred" : got.kind || "telemetry";
    add(label, fmt(got.v), provenanceBits(got.interpolated, kind, got.source));
  });
  const temp = packTemp(t);
  if (temp) add("Pack", `${temp.v.toFixed(1)} °C`, provenanceBits(temp.interpolated, "telemetry"));
  const pedal = signalAt(signalById("pedal_pct"), t);
  if (pedal) add("Accelerator", `${pedal.v.toFixed(0)}`, provenanceBits(pedal.interpolated, "telemetry"));
  const mass = document.createElement("li");
  const kg = curbKg == null ? "curb" : `${groupedKg(curbKg)} kg curb`;
  const factor = gamma == null ? "the kernel rotational factor" : `the kernel rotational factor ${gamma.toFixed(2)}`;
  mass.appendChild(tag(`${kg}, no occupants. Wheel force uses that curb mass and ${factor}. Aero and rolling resistance are the kernel forces.`));
  list.appendChild(mass);
  const raw = apiSamples.filter((s) => !s.interpolated);
  const around = raw.filter((s) => Math.abs(s.t_s - t) < 40).slice(0, 6);
  around.forEach((s) => {
    const li = document.createElement("li");
    const b = document.createElement("b");
    b.textContent = `Raw ${s.t_s.toFixed(0)} s`;
    li.appendChild(b);
    li.appendChild(document.createElement("br"));
    li.appendChild(tag(`dash ${(s.v_dash_ms).toFixed(2)} m/s · power ${(s.p_wheel_w / 1000).toFixed(1)} kW · sample`));
    list.appendChild(li);
  });
  panel.appendChild(close);
  panel.appendChild(h);
  panel.appendChild(sub);
  panel.appendChild(list);
  document.getElementById("play").textContent = "Play";
}

function showCard(text) {
  card.classList.remove("out");
  card.style.display = "flex";
  if (text) document.getElementById("card-sub").textContent = text;
}

function fadeCard() {
  card.style.display = "flex";
  card.classList.remove("out");
  clearTimeout(cardTimer);
  if (new URLSearchParams(location.search).get("card") === "hold") return;
  cardTimer = setTimeout(() => card.classList.add("out"), 2600);
}

card.addEventListener("transitionend", () => {
  if (card.classList.contains("out")) card.style.display = "none";
});

function describe(drive) {
  driveMeta = drive || null;
  const kicker = document.getElementById("card-kicker");
  kicker.textContent = drive && drive.synthetic ? "synthetic" : "Real telemetry";
  document.getElementById("card-sub").textContent = "calculated vs inferred labeled";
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

function resetHeading() {
  head.x = 0;
  head.y = 1;
  head.ready = false;
}

function apply(text, drive) {
  if (drive) describe(drive);
  const out = replay(kernelPayload(text));
  summary = JSON.parse(out.summary());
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
  duration = Math.max(0.001, at(count - 1, "t_s") - at(0, "t_s"));
  simTime = 0;
  playing = true;
  resetHeading();
  buildPath();
  buildSeries();
  buildMarkers();
  applyHudVisibility();
  fadeCard();
  smoke.ready = true;
}

function readDoc(text, drive) {
  let doc = null;
  try { doc = JSON.parse(text); } catch (e) { doc = null; }
  apiSamples = doc && Array.isArray(doc.samples) ? doc.samples : [];
  signals = doc && Array.isArray(doc.signals) ? doc.signals : [];
  apply(text, drive || (doc && doc.drive));
}

document.getElementById("play").addEventListener("click", () => {
  playing = !playing;
  document.getElementById("play").textContent = playing ? "Pause" : "Play";
});
document.getElementById("rates").addEventListener("click", (event) => {
  const rateBtn = event.target.closest("button");
  if (!rateBtn) return;
  rate = Number(rateBtn.dataset.rate);
  document.querySelectorAll("#rates button").forEach((b) => b.classList.toggle("on", b === rateBtn));
});
document.getElementById("scrub").addEventListener("input", (event) => {
  playing = false;
  document.getElementById("play").textContent = "Play";
  seek((Number(event.target.value) / 10000) * duration);
});
document.getElementById("scrub").addEventListener("change", () => openDetail(simTime));
document.getElementById("hud-settings").addEventListener("click", () => {
  const pop = document.getElementById("popover");
  const open = pop.classList.toggle("open");
  document.getElementById("hud-settings").setAttribute("aria-expanded", open ? "true" : "false");
});
file.addEventListener("change", () => {
  const f = file.files && file.files[0];
  if (!f) return;
  f.text().then((text) => readDoc(text));
});
window.addEventListener("dragover", (e) => e.preventDefault());
window.addEventListener("drop", (e) => {
  e.preventDefault();
  const f = e.dataTransfer.files && e.dataTransfer.files[0];
  if (f) f.text().then((text) => readDoc(text));
});
window.addEventListener("keydown", (e) => {
  if (e.key === " " && e.target === document.body) {
    e.preventDefault();
    playing = !playing;
    document.getElementById("play").textContent = playing ? "Pause" : "Play";
  }
  if (e.key === "o" || e.key === "O") file.click();
});
canvas.addEventListener("pointerdown", (event) => {
  if (event.target !== canvas) return;
  orbit.dragging = true;
  orbit.user = true;
  orbit.lx = event.clientX;
  orbit.ly = event.clientY;
  canvas.setPointerCapture(event.pointerId);
});
canvas.addEventListener("pointermove", (event) => {
  if (!orbit.dragging) return;
  orbit.yaw -= (event.clientX - orbit.lx) * 0.005;
  orbit.pitch = clamp(orbit.pitch + (event.clientY - orbit.ly) * 0.003, 0.08, 1.15);
  orbit.lx = event.clientX;
  orbit.ly = event.clientY;
});
canvas.addEventListener("pointerup", () => { orbit.dragging = false; });
canvas.addEventListener("wheel", (event) => {
  event.preventDefault();
  orbit.dist = clamp(orbit.dist + event.deltaY * 0.008, 4.2, 26);
}, { passive: false });
window.addEventListener("resize", () => {
  camera.aspect = window.innerWidth / window.innerHeight;
  camera.updateProjectionMatrix();
  renderer.setSize(window.innerWidth, window.innerHeight);
});

function yawNow(i, u) {
  const t = mix(i, u, "t_s");
  const gps = signalAt(signalById("heading_deg"), t);
  if (gps && Number.isFinite(gps.v)) {
    const r = gps.v * Math.PI / 180;
    return { yaw: aimHeading(Math.sin(r), Math.cos(r)), kind: "telemetry" };
  }
  const e0 = at(Math.max(0, i - 1), "east_m");
  const n0 = at(Math.max(0, i - 1), "north_m");
  const e1 = at(Math.min(count - 1, i + 1), "east_m");
  const n1 = at(Math.min(count - 1, i + 1), "north_m");
  return { yaw: aimHeading(e1 - e0, n1 - n0), kind: "inferred" };
}

function tick(now) {
  requestAnimationFrame(tick);
  const wall = Math.min(0.05, (now - last) / 1000);
  last = now;
  if (pack && count > 1 && realCar) {
    if (playing) {
      simTime += wall * rate;
      if (simTime > duration) simTime = 0;
      document.getElementById("scrub").value = String(Math.round((simTime / duration) * 10000));
    }
    const { i, u, t } = frameAtSim(simTime);
    const aimed = yawNow(i, u);
    const grade = mix(i, u, "sin_grade");
    const east = mix(i, u, "east_m");
    const north = mix(i, u, "north_m");
    const up = mix(i, u, "up_m");
    place(realCar, east, north, up, aimed.yaw, grade);
    if (ghostCar) {
      place(ghostCar, mix(i, u, "ghost_east_m"), mix(i, u, "ghost_north_m"), mix(i, u, "ghost_up_m"), aimed.yaw, grade);
    }
    const v = mix(i, u, "v_real_ms");
    const distance = mix(i, u, "s_m");
    const angle = -wheelAngleRad(distance, realCar.userData.tireR);
    realCar.userData.wheels.forEach((w) => { w.rotation.z = angle; });
    if (realCar.userData.glb) spinGlbWheels(THREE, realCar.userData.glb, distance);
    const kmh = v * 3.6;
    const blur = clamp((kmh - 24) / 46, 0, 1);
    if (realCar.userData.blurMat) realCar.userData.blurMat.opacity = blur * 0.55;
    const power = mix(i, u, "p_wheel_w");
    paintPack(t, power, now);
    const sample = nearestSample(t);
    const braking = !!(sample && sample.brake);
    if (realCar.userData.tailMat) realCar.userData.tailMat.emissiveIntensity = braking ? 2.8 : 0.4;
    if (realCar.userData.tailGlow) realCar.userData.tailGlow.material.opacity = braking ? 0.95 : 0.22;
    updateForces(i, u);
    const flash = ((now / 1000) * 1.5) % 1 < 0.5;
    const lit = sample && apiSamples.length;
    setBlink(realCar.userData.sigL, lit && sample.blinker_on_left && flash);
    setBlink(realCar.userData.sigR, lit && sample.blinker_on_right && flash);
    if (cf) cf.pose(i, u);
    const kmhText = document.querySelector("#speed-readout");
    if (kmhText && !kmhText.classList.contains("hidden")) {
      kmhText.firstChild.textContent = String(Math.round(kmh));
    }
    const elapsed = document.querySelector("#elapsed b");
    if (elapsed) elapsed.textContent = String(Math.max(0, Math.round(simTime)));
    const clock = document.querySelector("#clock b");
    if (clock) {
      const face = clockText(t);
      clock.textContent = face || "—";
      document.getElementById("clock").classList.toggle("hidden", !hud.clock || !face);
    }
    const pedal = signalAt(signalById("pedal_pct"), t);
    const pedalEl = document.getElementById("pedal");
    if (pedal && hud.speed) {
      pedalEl.classList.remove("hidden");
      const pct = pedal.v > 1.5 ? pedal.v : pedal.v * 100;
      pedalEl.querySelector("span").style.width = `${clamp(pct, 0, 100)}%`;
    }
    drawGraphs(i, u);
    const cfOn = document.getElementById("cf").classList.contains("on");
    let desired;
    if (cfOn && !orbit.user && cf) desired = cf.camera(realCar.position, aimed.yaw);
    else {
      forward.set(1, 0, 0).applyQuaternion(realCar.quaternion);
      right.crossVectors(forward, new THREE.Vector3(0, 1, 0));
      if (right.lengthSq() < 1e-8) right.set(0, 0, 1);
      right.normalize();
      const cp = Math.cos(orbit.pitch);
      camOff.set(0, 0, 0);
      camOff.addScaledVector(forward, -Math.cos(orbit.yaw) * cp * orbit.dist);
      camOff.addScaledVector(right, Math.sin(orbit.yaw) * cp * orbit.dist);
      camOff.y += Math.sin(orbit.pitch) * orbit.dist;
      desired = camTmp.copy(realCar.position).add(camOff);
    }
    const narrow = camera.aspect < 0.9;
    if (narrow && camera.fov !== 50) {
      camera.fov = 50;
      camera.updateProjectionMatrix();
    } else if (!narrow && camera.fov !== 38) {
      camera.fov = 38;
      camera.updateProjectionMatrix();
    }
    scene.fog.color.setHex(narrow ? 0x8b95a3 : 0x4e5866);
    scene.fog.density = narrow ? 0.003 : 0.0022;
    if (scene.background && scene.background.isColor) scene.background.setHex(narrow ? 0x8b95a3 : 0x2a3038);
    renderer.setClearColor(narrow ? 0x8b95a3 : 0x2a3038, 1);
    document.body.classList.toggle("portrait", narrow);
    if (!orbit.user) {
      orbit.dist = narrow ? 11 : 8.4;
      orbit.pitch = narrow ? 0.28 : 0.32;
    }
    const look = realCar.position.clone();
    look.y += narrow ? 0.55 : 0.72;
    if (narrow) look.addScaledVector(right, -1.1);
    const gap = camera.position.distanceTo(desired);
    const k = !orbit.user || gap > 18 ? 1 : 1 - Math.exp(-Math.max(wall, 0.001) * 3.4);
    camera.position.lerp(desired, k);
    lookTarget.lerp(look, k);
    camera.lookAt(lookTarget);
    smoke.frames += 1;
    ground.position.set(realCar.position.x, realCar.position.y - 0.05, realCar.position.z);
  }
  if (realCar) aimKey(realCar.position);
  if (cf) cf.hud({ paused: !playing, bench: false });
  renderer.render(scene, camera);
}

async function loadTrip(id) {
  const r = await fetch(`/api/drives/${encodeURIComponent(id)}`, { cache: "no-store" });
  if (!r.ok) return false;
  const doc = await r.json();
  const drive = doc.drive || {};
  describe(drive);
  const samples = Array.isArray(doc.samples) ? doc.samples : [];
  apiSamples = samples;
  signals = Array.isArray(doc.signals) ? doc.signals : [];
  if (samples.length < 2) {
    showCard("calculated vs inferred labeled");
    return true;
  }
  apply(JSON.stringify({ ends_stripped: true, samples }), drive);
  mountMinimap(drive.alias || drive.id, samples);
  return true;
}

function mountMinimap(alias, samples) {
  const host = document.getElementById("minimap");
  if (!host) return;
  host.replaceChildren();
  const canvas = document.createElement("canvas");
  host.appendChild(canvas);
  const draw = (pts) => {
    const w = canvas.clientWidth || 160;
    const h = canvas.clientHeight || 100;
    const dpr = Math.min(devicePixelRatio || 1, 2);
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const g = canvas.getContext("2d");
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.fillStyle = "#14181f";
    g.fillRect(0, 0, w, h);
    if (!pts || pts.length < 2) {
      host.textContent = "Track withheld";
      return;
    }
    const xs = pts.map((p) => p.x);
    const ys = pts.map((p) => p.y);
    const minX = Math.min.apply(null, xs);
    const maxX = Math.max.apply(null, xs);
    const minY = Math.min.apply(null, ys);
    const maxY = Math.max.apply(null, ys);
    const sx = (maxX - minX) || 1;
    const sy = (maxY - minY) || 1;
    const pad = 10;
    g.strokeStyle = "rgba(255,255,255,.12)";
    g.strokeRect(6, 6, w - 12, h - 12);
    g.beginPath();
    pts.forEach((p, i) => {
      const x = pad + ((p.x - minX) / sx) * (w - pad * 2);
      const y = h - pad - ((p.y - minY) / sy) * (h - pad * 2);
      if (i) g.lineTo(x, y);
      else g.moveTo(x, y);
    });
    g.strokeStyle = "#5ff0d8";
    g.lineWidth = 2;
    g.stroke();
  };
  const local = (samples || []).filter((s) => Number.isFinite(s.x_m) && Number.isFinite(s.y_m)).map((s) => ({ x: s.x_m, y: s.y_m }));
  if (local.length > 1) {
    draw(local);
    return;
  }
  if (!alias) return;
  fetch(`/api/drives/${encodeURIComponent(alias)}/track`, { cache: "no-store" }).then((r) => r.ok ? r.json() : null).then((doc) => {
    const pts = doc && doc.points;
    if (!pts || pts.length < 2) {
      host.textContent = doc && doc.reason === "privacy" ? "Location hidden" : "Track withheld";
      return;
    }
    draw(pts.map((p) => ({ x: p.lon, y: p.lat })));
  }).catch(() => { host.textContent = "Map unavailable"; });
}

async function loadLatest() {
  const r = await fetch("/api/drives", { cache: "no-store" });
  if (!r.ok) return false;
  const doc = await r.json();
  const row = (doc.drives || []).find((d) => d.kind !== "charge") || (doc.drives && doc.drives[0]);
  const id = row && (row.alias || row.id);
  if (!id) return false;
  const opened = await loadTrip(id);
  if (opened) history.replaceState(null, "", `/replay?trip=${encodeURIComponent(row.alias || id)}`);
  return opened;
}

const boot = async () => {
  await init();
  readKernelMass();
  const doc = await fetch("/replay/juniper.json").then((r) => r.json());
  spec = resolveJuniper(doc);
  smoke.variant = spec && spec.variant;
  smoke.frontLightBar = !!(spec && spec.front_light_bar);
  smoke.lengthMm = spec && spec.length_mm;
  const span = spec && spec.overhang_front_mm + spec.wheelbase_mm + spec.overhang_rear_mm;
  if (!spec || span !== spec.length_mm || spec.pack_height_mm !== 140) {
    showCard("spec");
    return;
  }
  realCar = makeCar(false);
  realCar.add(contactShadow());
  shadowCasters(realCar);
  ghostCar = makeCar(true);
  ghostCar.scale.setScalar(1);
  ghostCar.visible = false;
  scene.add(realCar);
  scene.add(ghostCar);
  await adoptModel(realCar);
  cf = attachCounterfactuals({
    THREE,
    scene,
    realCar,
    makeWire: (color) => makeCar(true, color),
    place,
    button: document.getElementById("cf"),
  });
  applyHudVisibility();
  const wanted = new URLSearchParams(window.location.search).get("trip");
  let opened = false;
  if (wanted) opened = await loadTrip(wanted);
  if (!opened && !wanted) opened = await loadLatest();
  if (!opened && wanted) showCard("drive not found");
  if (!opened && !wanted) {
    const demo = await loadLegalPreset().catch(() => fetch("/replay/fixture.json").then((r) => r.text()));
    describe({ synthetic: true });
    readDoc(demo, { synthetic: true, grade: "inferred", blinkers: "inferred", events: [] });
  }
  requestAnimationFrame(tick);
};

boot().catch(() => showCard("unavailable"));
