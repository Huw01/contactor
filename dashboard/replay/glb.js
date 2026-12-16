import { juniperDelta } from "./spec.js";

const COMP = {
  5120: Int8Array,
  5121: Uint8Array,
  5122: Int16Array,
  5123: Uint16Array,
  5125: Uint32Array,
  5126: Float32Array,
};

const NCOMP = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };

const METRE_PER_INCH = 0.0254;

const HUB_X_FRONT_M = 1.504;
const HUB_X_REAR_M = -1.386;

const PAINT_NAME = /paint|carpaint|clearcoat|body[_ ]?colou?r/i;

function copyBytes(view) {
  const out = new ArrayBuffer(view.byteLength);
  new Uint8Array(out).set(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
  return out;
}

function readAccessor(json, bin, index) {
  const acc = json.accessors[index];
  if (!acc || acc.bufferView == null) return null;
  const view = json.bufferViews[acc.bufferView];
  const Ctor = COMP[acc.componentType];
  const nComp = NCOMP[acc.type];
  if (!Ctor || !nComp) return null;
  const start = (view.byteOffset || 0) + (acc.byteOffset || 0);
  const tight = nComp * Ctor.BYTES_PER_ELEMENT;
  const stride = view.byteStride || tight;
  const count = acc.count;
  if (stride === tight) {
    const bytes = new Uint8Array(bin, start, count * tight);
    const buf = copyBytes(bytes);
    return { array: new Ctor(buf), nComp, count };
  }
  const buf = new ArrayBuffer(count * tight);
  const dst = new Uint8Array(buf);
  for (let i = 0; i < count; i += 1) {
    dst.set(new Uint8Array(bin, start + i * stride, tight), i * tight);
  }
  return { array: new Ctor(buf), nComp, count };
}

function floatAttr(THREE, json, bin, index) {
  const got = readAccessor(json, bin, index);
  if (!got) return null;
  const src = got.array;
  const out = src instanceof Float32Array ? src : Float32Array.from(src);
  return new THREE.BufferAttribute(out, got.nComp);
}

function indexAttr(THREE, json, bin, index) {
  const got = readAccessor(json, bin, index);
  if (!got) return null;
  let src = got.array;
  if (src instanceof Uint32Array) return new THREE.BufferAttribute(src, 1);
  if (!(src instanceof Uint16Array) && !(src instanceof Uint8Array)) src = Uint32Array.from(src);
  return new THREE.BufferAttribute(src, 1);
}

function materialFor(THREE, json, index) {
  const src = index >= 0 && json.materials ? json.materials[index] : null;
  const pbr = (src && src.pbrMetallicRoughness) || {};
  const factor = pbr.baseColorFactor || [1, 1, 1, 1];
  const emissive = (src && src.emissiveFactor) || [0, 0, 0];
  const alpha = src && src.alphaMode;
  const mat = new THREE.MeshStandardMaterial({
    name: (src && src.name) || "",
    metalness: pbr.metallicFactor == null ? 1 : pbr.metallicFactor,
    roughness: pbr.roughnessFactor == null ? 1 : pbr.roughnessFactor,
    transparent: alpha === "BLEND" || factor[3] < 0.999,
    opacity: factor[3] == null ? 1 : factor[3],
    alphaTest: alpha === "MASK" ? (src.alphaCutoff == null ? 0.5 : src.alphaCutoff) : 0,
    depthWrite: alpha !== "BLEND",
    side: src && src.doubleSided ? THREE.DoubleSide : THREE.FrontSide,
  });
  mat.color.setRGB(factor[0], factor[1], factor[2], THREE.LinearSRGBColorSpace);
  mat.emissive.setRGB(emissive[0] || 0, emissive[1] || 0, emissive[2] || 0, THREE.LinearSRGBColorSpace);
  mat.userData.authored = true;
  mat.userData.baseColorFactor = factor.slice(0, 4);
  mat.userData.baseColorTexture = pbr.baseColorTexture || null;
  mat.userData.metallicRoughnessTexture = pbr.metallicRoughnessTexture || null;
  mat.userData.normalTexture = (src && src.normalTexture) || null;
  return mat;
}

function imageBytes(json, bin, sourceIndex) {
  const image = json.images && json.images[sourceIndex];
  if (!image || image.bufferView == null || !bin) return null;
  const view = json.bufferViews[image.bufferView];
  if (!view) return null;
  const start = view.byteOffset || 0;
  return {
    bytes: new Uint8Array(bin, start, view.byteLength),
    mime: image.mimeType || "image/png",
  };
}

function imageTexture(THREE, json, bin, textureIndex, colorSpace) {
  const def = json.textures && json.textures[textureIndex];
  if (!def || def.source == null) return Promise.resolve(null);
  const got = imageBytes(json, bin, def.source);
  if (!got || typeof Image === "undefined" || typeof URL === "undefined" || typeof URL.createObjectURL !== "function") {
    return Promise.resolve(null);
  }
  return new Promise((resolve) => {
    const blob = new Blob([got.bytes], { type: got.mime });
    const url = URL.createObjectURL(blob);
    const image = new Image();
    image.onload = () => {
      const tex = new THREE.Texture(image);
      tex.colorSpace = colorSpace;
      tex.flipY = false;
      tex.needsUpdate = true;
      URL.revokeObjectURL(url);
      resolve(tex);
    };
    image.onerror = () => {
      URL.revokeObjectURL(url);
      resolve(null);
    };
    image.src = url;
  });
}

async function bindTextures(THREE, json, bin, mats) {
  const cache = new Map();
  const tex = (info, colorSpace) => {
    if (!info || info.index == null) return Promise.resolve(null);
    const key = `${info.index}:${colorSpace}`;
    if (!cache.has(key)) cache.set(key, imageTexture(THREE, json, bin, info.index, colorSpace));
    return cache.get(key);
  };
  const jobs = [];
  Object.keys(mats).forEach((key) => {
    const mat = mats[key];
    if (!mat || !mat.userData) return;
    jobs.push((async () => {
      const base = await tex(mat.userData.baseColorTexture, THREE.SRGBColorSpace);
      if (base) mat.map = base;
      const mr = await tex(mat.userData.metallicRoughnessTexture, THREE.LinearSRGBColorSpace);
      if (mr) {
        mat.metalnessMap = mr;
        mat.roughnessMap = mr;
      }
      const normal = await tex(mat.userData.normalTexture, THREE.LinearSRGBColorSpace);
      if (normal) mat.normalMap = normal;
      mat.needsUpdate = true;
    })());
  });
  await Promise.all(jobs);
}

function applyNode(obj, node) {
  if (node.matrix && node.matrix.length === 16) {
    obj.matrix.fromArray(node.matrix);
    obj.matrix.decompose(obj.position, obj.quaternion, obj.scale);
    obj.matrixAutoUpdate = true;
    return;
  }
  const t = node.translation || [0, 0, 0];
  const r = node.rotation || [0, 0, 0, 1];
  const s = node.scale || [1, 1, 1];
  obj.position.set(t[0], t[1], t[2]);
  obj.quaternion.set(r[0], r[1], r[2], r[3]);
  obj.scale.set(s[0], s[1], s[2]);
}

function buildNode(THREE, json, bin, mats, index) {
  const node = json.nodes[index] || {};
  const obj = new THREE.Group();
  obj.name = node.name || "";
  applyNode(obj, node);
  if (node.mesh != null && json.meshes[node.mesh]) {
    json.meshes[node.mesh].primitives.forEach((prim) => {
      if (prim.mode != null && prim.mode !== 4) return;
      if (!prim.attributes || prim.attributes.POSITION == null) return;
      const geo = new THREE.BufferGeometry();
      geo.setAttribute("position", floatAttr(THREE, json, bin, prim.attributes.POSITION));
      if (prim.attributes.NORMAL != null) {
        geo.setAttribute("normal", floatAttr(THREE, json, bin, prim.attributes.NORMAL));
      } else {
        geo.computeVertexNormals();
      }
      if (prim.indices != null) geo.setIndex(indexAttr(THREE, json, bin, prim.indices));
      const mesh = new THREE.Mesh(geo, mats[prim.material] || mats.fallback);
      mesh.name = obj.name;
      obj.add(mesh);
    });
  }
  (node.children || []).forEach((child) => {
    obj.add(buildNode(THREE, json, bin, mats, child));
  });
  return obj;
}

function isWheelName(name) {
  if (!name || /steer/i.test(name)) return false;
  return /(wheel|tyre|tire)/i.test(name);
}

function lateralLocal(THREE, quat) {
  const axis = new THREE.Vector3(0, 0, 1).applyQuaternion(quat.clone().invert());
  if (axis.lengthSq() < 1e-12) return new THREE.Vector3(0, 0, 1);
  return axis.normalize();
}

function tagWheels(THREE, root) {
  root.traverse((obj) => {
    if (!isWheelName(obj.name)) return;
    let parent = obj.parent;
    let nested = false;
    while (parent) {
      if (parent.userData && parent.userData.wheel) {
        nested = true;
        break;
      }
      parent = parent.parent;
    }
    if (nested) return;
    obj.userData.wheel = true;
    obj.userData.baseQuat = obj.quaternion.clone();
    obj.userData.hub = obj.position.clone();
    obj.userData.axle = lateralLocal(THREE, obj.userData.baseQuat);
  });
}

export function applyPaint(THREE, root, spec) {
  if (spec == null || spec === "") return 0;
  if (typeof spec === "string") {
    let n = 0;
    root.traverse((obj) => {
      if (!obj.material) return;
      const mats = Array.isArray(obj.material) ? obj.material : [obj.material];
      mats.forEach((mat) => {
        const label = `${mat.name || ""} ${obj.name || ""}`;
        if (!PAINT_NAME.test(label)) return;
        mat.color.set(spec);
        mat.map = null;
        mat.needsUpdate = true;
        n += 1;
      });
    });
    return n;
  }
  let n = 0;
  root.traverse((obj) => {
    if (!obj.material) return;
    const list = Array.isArray(obj.material) ? obj.material : [obj.material];
    const next = list.map((mat) => {
      const label = `${mat.name || ""} ${obj.name || ""}`;
      if (!PAINT_NAME.test(label)) return mat;
      n += 1;
      return new THREE.MeshPhysicalMaterial({
        name: "paint",
        color: spec.color,
        metalness: spec.metalness == null ? 0.65 : spec.metalness,
        roughness: spec.roughness == null ? 0.3 : spec.roughness,
        clearcoat: spec.clearcoat == null ? 1 : spec.clearcoat,
        clearcoatRoughness: spec.clearcoatRoughness == null ? 0.05 : spec.clearcoatRoughness,
        envMapIntensity: 1,
      });
    });
    obj.material = Array.isArray(obj.material) ? next : next[0];
  });
  return n;
}

export async function parseGlb(THREE, buffer, options) {
  if (!buffer || buffer.byteLength < 20) return null;
  const view = new DataView(buffer);
  if (view.getUint32(0, true) !== 0x46546c67) return null;
  const length = view.getUint32(8, true);
  if (length > buffer.byteLength) return null;
  let offset = 12;
  let json = null;
  let bin = null;
  while (offset + 8 <= length) {
    const chunkLen = view.getUint32(offset, true);
    const chunkType = view.getUint32(offset + 4, true);
    const start = offset + 8;
    if (start + chunkLen > buffer.byteLength) return null;
    if (chunkType === 0x4e4f534a) {
      json = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, start, chunkLen)));
    } else if (chunkType === 0x004e4942) {
      bin = buffer.slice(start, start + chunkLen);
    }
    offset = start + chunkLen;
  }
  if (!json || !json.nodes) return null;
  const mats = { fallback: materialFor(THREE, json, -1) };
  (json.materials || []).forEach((_, i) => {
    mats[i] = materialFor(THREE, json, i);
  });
  if (bin) await bindTextures(THREE, json, bin, mats);
  const root = new THREE.Group();
  root.name = "model-y";
  const scene = (json.scenes && json.scenes[json.scene || 0]) || { nodes: [0] };
  (scene.nodes || []).forEach((index) => {
    root.add(buildNode(THREE, json, bin, mats, index));
  });
  tagWheels(THREE, root);
  const paint = options && options.paint;
  if (paint) applyPaint(THREE, root, paint);
  return root;
}

export function sceneBasisFromContract(THREE) {
  return {
    forward: new THREE.Vector3(1, 0, 0),
    up: new THREE.Vector3(0, 1, 0),
    right: new THREE.Vector3(0, 0, 1),
  };
}

export function applyContractAxes(THREE, root) {
  const basis = sceneBasisFromContract(THREE);
  const m = new THREE.Matrix4().makeBasis(basis.forward, basis.up, basis.right);
  const pos = new THREE.Vector3();
  const quat = new THREE.Quaternion();
  const scl = new THREE.Vector3();
  m.decompose(pos, quat, scl);
  root.quaternion.copy(quat);
  root.scale.set(1, 1, 1);
}

export function contractOffsetM(spec) {
  const front = Number(spec && spec.overhang_front_mm);
  const rear = Number(spec && spec.overhang_rear_mm);
  const fromHubs = -((HUB_X_FRONT_M + HUB_X_REAR_M) / 2);
  const x = Number.isFinite(front) && Number.isFinite(rear) ? (front - rear) / 2000 : fromHubs;
  return { x, y: 0, z: 0 };
}

// ETRTO overall diameter of a metric radial, 235/55R18 and the same designation:
// sidewall_m = (section_mm / 1000) * (aspect / 100)
// rim_m = rim_in * 0.0254
// OD = rim_m + 2 * sidewall_m
// R = OD / 2
// Spin magnitude θ = s / R, the integral of vehicle speed v / R.
// The wheel quaternion applies −θ about the parent +Z axle so the tyre rolls toward +X.
export function tireRadiusFromDesignation(size) {
  const m = /^(\d+(?:\.\d+)?)\/(\d+(?:\.\d+)?)R(\d+(?:\.\d+)?)$/i.exec(String(size || "").replace(/\s+/g, ""));
  if (!m) return null;
  const widthM = Number(m[1]) / 1000;
  const aspect = Number(m[2]) / 100;
  const rimM = Number(m[3]) * METRE_PER_INCH;
  const sidewall = widthM * aspect;
  return (rimM + 2 * sidewall) / 2;
}

export function tireRadiusM(spec) {
  const named = tireRadiusFromDesignation(spec && spec.tire);
  if (named) return named;
  const od = Number(spec && spec.tire_od_mm);
  if (Number.isFinite(od) && od > 0) return od / 2000;
  return null;
}

export function wheelAngleRad(distanceM, radiusM) {
  if (!Number.isFinite(distanceM) || !(radiusM > 0)) return 0;
  return distanceM / radiusM;
}

function cornerKey(name) {
  const n = String(name || "").toLowerCase().replace(/[^a-z0-9]/g, "");
  if (n.includes("frontleft") || n.endsWith("fl") || n.includes("wheelfl")) return "fl";
  if (n.includes("frontright") || n.endsWith("fr") || n.includes("wheelfr")) return "fr";
  if (n.includes("rearleft") || n.endsWith("rl") || n.includes("wheelrl")) return "rl";
  if (n.includes("rearright") || n.endsWith("rr") || n.includes("wheelrr")) return "rr";
  return null;
}

function seatOriginWheels(THREE, root, spec) {
  const wheels = [];
  root.traverse((obj) => {
    if (obj.userData && obj.userData.wheel) wheels.push(obj);
  });
  const loose = wheels.filter((w) => w.position.length() < 0.02);
  if (!loose.length || !spec) return;
  const mm = (n) => (Number(n) || 0) / 1000;
  const wb = mm(spec.wheelbase_mm) || 2.89;
  const trackF = mm(spec.track_front_mm) || mm(spec.track_mm) || 1.63;
  const trackR = mm(spec.track_rear_mm) || trackF;
  const tireR = tireRadiusM(spec) || 0.36;
  const slots = {
    fl: [wb / 2, tireR, trackF / 2],
    fr: [wb / 2, tireR, -trackF / 2],
    rl: [-wb / 2, tireR, trackR / 2],
    rr: [-wb / 2, tireR, -trackR / 2],
  };
  const used = new Set();
  loose.forEach((w) => {
    const key = cornerKey(w.name);
    if (!key || used.has(key)) return;
    used.add(key);
    const [x, y, z] = slots[key];
    w.position.set(x, y, z);
    w.userData.hub = w.position.clone();
  });
  root.updateMatrixWorld(true);
  let lowest = Infinity;
  loose.forEach((w) => {
    if (!used.has(cornerKey(w.name))) return;
    const box = new THREE.Box3().setFromObject(w);
    if (!box.isEmpty()) lowest = Math.min(lowest, box.min.y);
  });
  if (Number.isFinite(lowest) && lowest < -0.001) root.position.y -= lowest;
}

export function placeContract(THREE, root, spec) {
  applyContractAxes(THREE, root);
  const off = contractOffsetM(spec);
  root.position.set(off.x, off.y, off.z);
  root.scale.set(1, 1, 1);
  root.userData.tireRadiusM = tireRadiusM(spec);
  seatOriginWheels(THREE, root, spec);
  root.updateMatrixWorld(true);
  const fitted = new THREE.Box3().setFromObject(root);
  let measured = { length_m: 0, width_m: 0, height_m: 0 };
  if (!fitted.isEmpty()) {
    const size = fitted.getSize(new THREE.Vector3());
    measured = {
      length_m: Math.max(size.x, size.z),
      width_m: Math.min(size.x, size.z),
      height_m: size.y,
    };
  }
  const delta = juniperDelta(measured, spec || {});
  const report = {
    origin: "contract",
    up: "y",
    forward: "x",
    right: "z",
    scale: 1,
    offset_m: off,
    bbox_m: measured,
    juniper_mm: spec ? {
      length: spec.length_mm,
      width_excl_mirrors: spec.width_excl_mirrors_mm,
      width_mirrors: spec.width_mirrors_out_mm,
      height: spec.height_mm,
      variant: spec.variant,
    } : null,
    delta_mm: { length: delta.length_mm, width: delta.width_mm, height: delta.height_mm },
  };
  console.info("[replay] model-y.glb bbox", report);
  if (delta.off) console.warn("[replay] model-y.glb is off juniper.json by more than 5 mm", report.delta_mm);
  return report;
}

export function spinGlbWheels(THREE, root, distanceM) {
  if (!root) return;
  const angle = -wheelAngleRad(distanceM, root.userData.tireRadiusM);
  root.traverse((obj) => {
    if (!obj.userData.wheel || !obj.userData.baseQuat || !obj.userData.axle) return;
    if (!obj.userData.spinQuat) obj.userData.spinQuat = new THREE.Quaternion();
    obj.userData.spinQuat.setFromAxisAngle(obj.userData.axle, angle);
    obj.quaternion.copy(obj.userData.baseQuat).multiply(obj.userData.spinQuat);
    if (obj.userData.hub) obj.position.copy(obj.userData.hub);
  });
}

export function hasGlbWheels(root) {
  let found = false;
  if (!root) return false;
  root.traverse((obj) => {
    if (obj.userData.wheel) found = true;
  });
  return found;
}
