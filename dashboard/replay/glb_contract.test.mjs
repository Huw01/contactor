import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as THREE from "./three.module.js";
import { DRIVE_ROAD_HALF_M, LANE_INSET_M, paintFor, resolveBody, roadRibbon } from "./spec.js";
import {
  applyPaint,
  contractOffsetM,
  hasGlbWheels,
  parseGlb,
  placeContract,
  sceneBasisFromContract,
  spinGlbWheels,
  tireRadiusFromDesignation,
  tireRadiusM,
  wheelAngleRad,
} from "./glb.js";

const spec = resolveBody(JSON.parse(readFileSync(fileURLToPath(new URL("./body.json", import.meta.url)), "utf8")));

function assert(cond, msg) {
  if (!cond) throw new Error(msg);
}

function near(a, b, eps, msg) {
  if (!(Math.abs(a - b) <= eps)) throw new Error(`${msg}: ${a} vs ${b}`);
}

function glb(json, bin) {
  const jsonBytes = new TextEncoder().encode(JSON.stringify(json));
  const jsonPad = (4 - (jsonBytes.length % 4)) % 4;
  const binLen = bin ? bin.byteLength : 0;
  const binPad = bin ? (4 - (binLen % 4)) % 4 : 0;
  const total = 12 + 8 + jsonBytes.length + jsonPad + (bin ? 8 + binLen + binPad : 0);
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  view.setUint32(0, 0x46546c67, true);
  view.setUint32(4, 2, true);
  view.setUint32(8, total, true);
  view.setUint32(12, jsonBytes.length + jsonPad, true);
  view.setUint32(16, 0x4e4f534a, true);
  out.set(jsonBytes, 20);
  out.fill(0x20, 20 + jsonBytes.length, 20 + jsonBytes.length + jsonPad);
  if (bin) {
    const start = 12 + 8 + jsonBytes.length + jsonPad;
    view.setUint32(start, binLen + binPad, true);
    view.setUint32(start + 4, 0x004e4942, true);
    out.set(new Uint8Array(bin), start + 8);
  }
  return out.buffer;
}

function triangleGlb(materials, nodes) {
  const positions = new Float32Array([
    0, 0, 0,
    1, 0, 0,
    0, 1, 0,
  ]);
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: nodes.map((_, i) => i) }],
    nodes,
    meshes: [
      { primitives: [{ attributes: { POSITION: 0 }, material: 0 }] },
      { primitives: [{ attributes: { POSITION: 0 }, material: 1 }] },
    ],
    materials,
    accessors: [{
      bufferView: 0,
      componentType: 5126,
      count: 3,
      type: "VEC3",
    }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: positions.byteLength }],
    buffers: [{ byteLength: positions.byteLength }],
  };
  return glb(json, positions.buffer);
}

const radius = tireRadiusFromDesignation("235/55R18");
const sidewall = 0.235 * 0.55;
const rim = 18 * 0.0254;
near(radius, (rim + 2 * sidewall) / 2, 1e-12, "235/55R18 radius");
near(radius, 0.35785, 1e-12, "published millimetre radius");
assert(tireRadiusFromDesignation("nope") == null, "bad designation");
near(tireRadiusM(spec), radius, 1e-12, "standard spec uses the designation");
near(wheelAngleRad(10, radius), 10 / radius, 1e-12, "theta = s / R");
assert(wheelAngleRad(1, 0) === 0, "zero radius");

const off = contractOffsetM(spec);
near(off.x, (893 - 1011) / 2000, 1e-15, "59 mm body-centre offset");
near(off.x, -0.059, 1e-12, "offset is -59 mm");
assert(off.y === 0 && off.z === 0, "contract origin is on the ground and centred");
near(1.504 + off.x, 2.89 / 2, 1e-12, "front hub meets the axle midpoint");
near(-1.386 + off.x, -2.89 / 2, 1e-12, "rear hub meets the axle midpoint");

const basis = sceneBasisFromContract(THREE);
near(basis.forward.x, 1, 0, "contract +X is scene forward");
near(basis.up.y, 1, 0, "contract +Y is scene up");
near(basis.right.z, 1, 0, "contract +Z is scene right");

const placed = new THREE.Group();
const report = placeContract(THREE, placed, spec);
near(placed.position.x, off.x, 1e-12, "placed on the contract origin");
near(placed.position.y, 0, 0, "sits on the ground");
near(placed.scale.x, 1, 0, "no scale");
near(placed.quaternion.w, 1, 1e-12, "axes already match");
assert(report.origin === "contract" && report.scale === 1, "report");

const authored = triangleGlb(
  [
    { name: "paint", pbrMetallicRoughness: { baseColorFactor: [0.05, 0.1, 0.4, 1], metallicFactor: 0.7, roughnessFactor: 0.25 } },
    { name: "rubber", pbrMetallicRoughness: { baseColorFactor: [0.02, 0.02, 0.02, 1], metallicFactor: 0, roughnessFactor: 0.9 } },
  ],
  [
    { name: "body", mesh: 0 },
    { name: "wheel_fl", translation: [1.504, 0.358, 0.8275], mesh: 1 },
    { name: "wheel_rl", translation: [-1.386, 0.358, -0.8275], mesh: 1 },
    { name: "steering_wheel", mesh: 1 },
  ],
);
const model = await parseGlb(THREE, authored);
assert(model, "parse");
const paint = model.getObjectByName("body").children[0].material;
const rubber = model.getObjectByName("wheel_fl").children[0].material;
near(paint.color.r, 0.05, 1e-6, "paint red stays authored");
near(paint.color.g, 0.1, 1e-6, "paint green stays authored");
near(paint.color.b, 0.4, 1e-6, "paint blue stays authored");
near(paint.metalness, 0.7, 1e-9, "metalness");
near(rubber.color.r, 0.02, 1e-6, "rubber stays dark");
assert(applyPaint(THREE, model, "") === 0, "empty paint is a no-op");
assert(paint.color.r === 0.05 || Math.abs(paint.color.r - 0.05) < 1e-6, "still authored");
assert(applyPaint(THREE, model, "#ffffff") === 1, "optional paint hits only the paint material");
near(paint.color.r, 1, 1e-6, "optional paint applies");
near(rubber.color.r, 0.02, 1e-6, "rubber is not recoloured");

assert(hasGlbWheels(model), "wheels");
const wheels = [];
model.traverse((obj) => { if (obj.userData.wheel) wheels.push(obj); });
assert(wheels.length === 2, `two road wheels, not the steering wheel (${wheels.length})`);
placeContract(THREE, model, spec);
const hub = wheels[0].position.clone();
const axle = wheels[0].userData.axle.clone();
near(axle.z, 1, 1e-9, "axle is the lateral axis");
near(axle.x, 0, 1e-9, "axle has no longitudinal component");
const before = new THREE.Vector3(1, 0, 0).applyQuaternion(wheels[0].quaternion);
spinGlbWheels(THREE, model, radius * Math.PI / 2);
const after = new THREE.Vector3(1, 0, 0).applyQuaternion(wheels[0].quaternion);
near(after.x, 0, 1e-9, "quarter turn drops the forward point");
near(after.y, -1, 1e-9, "forward point rolls downward");
near(after.z, 0, 1e-9, "spin stays on the axle");
near(wheels[0].position.x, hub.x, 1e-9, "hub x");
near(wheels[0].position.y, hub.y, 1e-9, "hub y");
near(wheels[0].position.z, hub.z, 1e-9, "hub z");
assert(before.distanceTo(after) > 0.5, "the wheel actually turned");

const turned = triangleGlb(
  [{ name: "rubber", pbrMetallicRoughness: { baseColorFactor: [0.02, 0.02, 0.02, 1] } }],
  [{ name: "wheel_fr", translation: [1.504, 0.358, 0.8275], rotation: [0, Math.sin(Math.PI / 4), 0, Math.cos(Math.PI / 4)], mesh: 0 }],
);
const yawed = await parseGlb(THREE, turned);
placeContract(THREE, yawed, spec);
const w = [];
yawed.traverse((obj) => { if (obj.userData.wheel) w.push(obj); });
assert(w.length === 1, "yawed wheel");
const parentAxle = w[0].userData.axle.clone().applyQuaternion(w[0].userData.baseQuat).normalize();
near(parentAxle.z, 1, 1e-6, "spin axis is parent lateral even when the node is yawed");
near(parentAxle.x, 0, 1e-6, "yawed axle x");
near(parentAxle.y, 0, 1e-6, "yawed axle y");
const hub2 = w[0].position.clone();
spinGlbWheels(THREE, yawed, radius * Math.PI);
near(w[0].position.distanceTo(hub2), 0, 1e-9, "yawed wheel stays on its hub");

function boxPositions(min, max) {
  const [x0, y0, z0] = min;
  const [x1, y1, z1] = max;
  return new Float32Array([
    x0, y0, z0, x1, y0, z0, x1, y1, z0, x0, y1, z0,
    x0, y0, z1, x1, y0, z1, x1, y1, z1, x0, y1, z1,
  ]);
}

function standInGlb() {
  const body = boxPositions([-2.397, 0.152, -0.96], [2.397, 1.579, 0.96]);
  const glass = boxPositions([-1.2, 1.18, -0.8], [0.4, 1.621, 0.8]);
  const wheel = boxPositions([-0.36, -0.36, -0.118], [0.36, 0.36, 0.118]);
  const parts = [body, glass, wheel];
  const bin = new Float32Array(parts.reduce((n, p) => n + p.length, 0));
  const views = [];
  let byte = 0;
  parts.forEach((p) => {
    bin.set(p, byte / 4);
    views.push({ buffer: 0, byteOffset: byte, byteLength: p.byteLength });
    byte += p.byteLength;
  });
  const accessor = (view, count, min, max) => ({
    bufferView: view, componentType: 5126, count, type: "VEC3", min, max,
  });
  const names = ["body", "glass", "wheel_FL", "wheel_FR", "wheel_RL", "wheel_RR"];
  const meshOf = [0, 1, 2, 2, 2, 2];
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: names.map((_, i) => i) }],
    nodes: names.map((name, i) => ({ name, mesh: i < 2 ? i : 2 })),
    meshes: meshOf.slice(0, 3).map((_, i) => ({ primitives: [{ attributes: { POSITION: i }, material: i }] })),
    materials: [
      { name: "paint", pbrMetallicRoughness: { baseColorFactor: [0.27, 0.28, 0.3, 1] } },
      { name: "glass", pbrMetallicRoughness: { baseColorFactor: [0.1, 0.12, 0.14, 1] } },
      { name: "tyre", pbrMetallicRoughness: { baseColorFactor: [0.08, 0.08, 0.08, 1] } },
    ],
    accessors: [
      accessor(0, 8, [-2.397, 0.152, -0.96], [2.397, 1.579, 0.96]),
      accessor(1, 8, [-1.2, 1.18, -0.8], [0.4, 1.621, 0.8]),
      accessor(2, 8, [-0.36, -0.36, -0.118], [0.36, 0.36, 0.118]),
    ],
    bufferViews: views,
    buffers: [{ byteLength: bin.byteLength }],
  };
  return glb(json, bin.buffer);
}

const stand = await parseGlb(THREE, standInGlb());
assert(stand, "stand-in glb");
const seated = [];
stand.traverse((obj) => { if (obj.userData.wheel) seated.push(obj); });
assert(seated.length === 4, `four origin wheels (${seated.length})`);
placeContract(THREE, stand, spec);
const r = tireRadiusM(spec);
const wb = spec.wheelbase_mm / 1000;
const tf = spec.track_front_mm / 1000;
const trk = spec.track_rear_mm / 1000;
const want = {
  wheel_FL: [wb / 2, r, tf / 2],
  wheel_FR: [wb / 2, r, -tf / 2],
  wheel_RL: [-wb / 2, r, trk / 2],
  wheel_RR: [-wb / 2, r, -trk / 2],
};
seated.forEach((w) => {
  const slot = want[w.name];
  assert(slot, `named ${w.name}`);
  near(w.position.x, slot[0], 1e-6, `${w.name} x`);
  near(w.position.y, slot[1], 1e-6, `${w.name} y`);
  near(w.position.z, slot[2], 1e-6, `${w.name} z`);
});
stand.updateMatrixWorld(true);
let low = Infinity;
seated.forEach((w) => {
  const box = new THREE.Box3().setFromObject(w);
  low = Math.min(low, box.min.y);
});
near(low, 0, 0.02, "wheel contact on the road");
const body = stand.getObjectByName("body");
const bodyBox = new THREE.Box3().setFromObject(body);
assert(bodyBox.min.y > 0.1, `body is not buried (${bodyBox.min.y})`);

assert(paintFor("").color === 0x46494d, "default paint is stealth grey");
assert(paintFor("?paint=quicksilver").color === 0x9a9ea2, "quicksilver query");
assert(paintFor("?paint=red").color === 0x46494d, "any other paint stays stealth grey");
near(DRIVE_ROAD_HALF_M - LANE_INSET_M, 3.42, 1e-12, "lane lines sit 180 mm inside the road edge");
const ribbon = roadRibbon(THREE, {
  east: [0, 0],
  north: [0, 10],
  up: [0, 0],
  half: DRIVE_ROAD_HALF_M,
  material: new THREE.MeshBasicMaterial(),
});
const roadPos = ribbon.geometry.attributes.position.array;
near(roadPos[0], DRIVE_ROAD_HALF_M, 1e-5, "road left edge");
near(roadPos[3], -DRIVE_ROAD_HALF_M, 1e-5, "road right edge");
ribbon.geometry.dispose();
ribbon.material.dispose();

const appSrc = readFileSync(fileURLToPath(new URL("./app.js", import.meta.url)), "utf8");
const buildPath = appSrc.slice(appSrc.indexOf("function buildPath"), appSrc.indexOf("function at("));
assert(buildPath.includes("half: DRIVE_ROAD_HALF_M"), "the road ribbon uses the shared half-width");
assert(buildPath.includes("DRIVE_ROAD_HALF_M - LANE_INSET_M"), "lane lines use that same half-width");
assert(!appSrc.includes("const edge = half"), "lane lines do not read an unbound half");
assert(!appSrc.includes("ghost ?"), "the hidden ghost car style is gone");
assert(appSrc.includes("searchParams.set(\"trip\""), "opening the latest drive keeps the paint query");

console.log("glb contract: PASS");
