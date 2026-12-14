import { juniperDelta } from "/replay/spec.js";

const COMP = {
  5120: Int8Array,
  5121: Uint8Array,
  5122: Int16Array,
  5123: Uint16Array,
  5125: Uint32Array,
  5126: Float32Array,
};

const NCOMP = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };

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
  const src = (json.materials && json.materials[index]) || {};
  const pbr = src.pbrMetallicRoughness || {};
  const factor = pbr.baseColorFactor || [0.75, 0.78, 0.82, 1];
  const mat = new THREE.MeshStandardMaterial({
    color: new THREE.Color(factor[0], factor[1], factor[2]),
    metalness: pbr.metallicFactor == null ? 0.6 : pbr.metallicFactor,
    roughness: pbr.roughnessFactor == null ? 0.4 : pbr.roughnessFactor,
    transparent: factor[3] < 0.999,
    opacity: factor[3],
  });
  return mat;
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
      obj.add(new THREE.Mesh(geo, mats[prim.material] || mats.fallback));
    });
  }
  (node.children || []).forEach((child) => {
    obj.add(buildNode(THREE, json, bin, mats, child));
  });
  if (/(wheel|tyre|tire)/i.test(obj.name)) obj.userData.wheel = true;
  return obj;
}

export function parseGlb(THREE, buffer) {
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
  if (!json || !bin || !json.nodes) return null;
  const mats = { fallback: materialFor(THREE, json, -1) };
  (json.materials || []).forEach((_, i) => {
    mats[i] = materialFor(THREE, json, i);
  });
  const root = new THREE.Group();
  root.name = "model-y";
  const scene = (json.scenes && json.scenes[json.scene || 0]) || { nodes: [0] };
  (scene.nodes || []).forEach((index) => {
    root.add(buildNode(THREE, json, bin, mats, index));
  });
  root.traverse((obj) => {
    if (!obj.userData.wheel) return;
    obj.userData.baseQuat = obj.quaternion.clone();
    const box = new THREE.Box3().setFromObject(obj);
    const size = box.getSize(new THREE.Vector3());
    obj.userData.axle = size.x <= size.y && size.x <= size.z ? new THREE.Vector3(1, 0, 0)
      : size.y <= size.z ? new THREE.Vector3(0, 1, 0) : new THREE.Vector3(0, 0, 1);
  });
  return root;
}

export function placeCentered(THREE, root, spec) {
  root.updateMatrixWorld(true);
  const raw = new THREE.Box3().setFromObject(root);
  const rawSize = raw.getSize(new THREE.Vector3());
  const rawCenter = raw.getCenter(new THREE.Vector3());
  if (rawSize.z > rawSize.x) root.rotateY(-Math.PI / 2);
  root.updateMatrixWorld(true);
  const fitted = new THREE.Box3().setFromObject(root);
  const center = fitted.getCenter(new THREE.Vector3());
  const size = fitted.getSize(new THREE.Vector3());
  root.position.x -= center.x;
  root.position.z -= center.z;
  root.position.y -= fitted.min.y;
  const measured = {
    length_m: Math.max(size.x, size.z),
    width_m: Math.min(size.x, size.z),
    height_m: size.y,
  };
  const delta = juniperDelta(measured, spec);
  const report = {
    origin: "center",
    up: "y",
    center_before_m: { x: rawCenter.x, y: rawCenter.y, z: rawCenter.z },
    bbox_m: measured,
    juniper_mm: {
      length: spec.length_mm,
      width_excl_mirrors: spec.width_excl_mirrors_mm,
      width_mirrors: spec.width_mirrors_out_mm,
      height: spec.height_mm,
      variant: spec.variant,
    },
    delta_mm: { length: delta.length_mm, width: delta.width_mm, height: delta.height_mm },
  };
  console.info("[replay] model-y.glb bbox", report);
  if (delta.off) console.warn("[replay] model-y.glb is off juniper.json by more than 5 mm", report.delta_mm);
  return report;
}

export function spinGlbWheels(THREE, root, angle) {
  if (!root) return;
  root.traverse((obj) => {
    if (!obj.userData.wheel || !obj.userData.baseQuat || !obj.userData.axle) return;
    if (!obj.userData.spinQuat) obj.userData.spinQuat = new THREE.Quaternion();
    obj.userData.spinQuat.setFromAxisAngle(obj.userData.axle, angle);
    obj.quaternion.copy(obj.userData.baseQuat).multiply(obj.userData.spinQuat);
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
