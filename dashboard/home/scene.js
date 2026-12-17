import * as THREE from "/replay/three.module.js";
import { parseGlb, placeContract } from "/replay/glb.js";
import { paintFor, resolveBody, roadRibbon, studioTexture } from "/replay/spec.js";

function shellCar(THREE, spec, paint) {
  const mm = (n) => (Number(n) || 0) / 1000;
  const L = mm(spec.length_mm) || 4.79;
  const W = mm(spec.width_excl_mirrors_mm) || 1.98;
  const H = mm(spec.height_mm) || 1.62;
  const wb = mm(spec.wheelbase_mm) || 2.89;
  const gc = mm(spec.ground_clearance_mm) || 0.16;
  const g = new THREE.Group();
  const body = new THREE.MeshPhysicalMaterial({
    color: paint.color, metalness: paint.metalness, roughness: paint.roughness,
    clearcoat: paint.clearcoat, clearcoatRoughness: paint.clearcoatRoughness, envMapIntensity: 1,
  });
  const glass = new THREE.MeshPhysicalMaterial({ color: 0x1a1e24, metalness: 0.1, roughness: 0.05, transparent: true, opacity: 0.55, clearcoat: 1 });
  const rubber = new THREE.MeshStandardMaterial({ color: 0x141414, roughness: 0.92 });
  const rim = new THREE.MeshStandardMaterial({ color: 0x2b2e33, metalness: 0.55, roughness: 0.4 });
  const cabin = new THREE.Mesh(new THREE.BoxGeometry(L * 0.92, H * 0.42, W * 0.96), body);
  cabin.position.y = gc + H * 0.28;
  const nose = new THREE.Mesh(new THREE.BoxGeometry(L * 0.55, H * 0.22, W * 0.9), body);
  nose.position.set(L * 0.16, gc + H * 0.16, 0);
  const roof = new THREE.Mesh(new THREE.BoxGeometry(L * 0.48, H * 0.28, W * 0.86), glass);
  roof.position.set(-L * 0.02, gc + H * 0.62, 0);
  g.add(cabin, nose, roof);
  const tireR = mm(spec.tire_od_mm) / 2 || 0.36;
  const tireW = mm(spec.tire_width_mm) || 0.24;
  [[wb / 2, W * 0.42], [wb / 2, -W * 0.42], [-wb / 2, W * 0.42], [-wb / 2, -W * 0.42]].forEach(([x, z]) => {
    const tire = new THREE.Mesh(new THREE.CylinderGeometry(tireR, tireR, tireW, 24), rubber);
    tire.rotation.x = Math.PI / 2;
    tire.position.set(x, tireR, z);
    const hub = new THREE.Mesh(new THREE.CylinderGeometry(tireR * 0.45, tireR * 0.45, tireW * 0.4, 16), rim);
    hub.rotation.x = Math.PI / 2;
    hub.position.set(x, tireR, z + Math.sign(z) * 0.02);
    g.add(tire, hub);
  });
  return g;
}

export function startStage(canvas) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: false, preserveDrawingBuffer: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio || 1, 2));
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.45;
  renderer.setClearColor(0x2a3340, 1);
  renderer.shadowMap.enabled = true;
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x2a3340);
  scene.fog = new THREE.FogExp2(0x2a3340, 0.004);
  scene.add(new THREE.HemisphereLight(0xf4f7fb, 0x4a5564, 1.35));
  const key = new THREE.DirectionalLight(0xfff6ea, 3.8);
  key.position.set(6, 11, 5);
  key.castShadow = true;
  scene.add(key);
  const fill = new THREE.DirectionalLight(0xe4e4e4, 0.9);
  fill.position.set(-7, 5, -3);
  scene.add(fill);
  scene.environment = studioTexture(THREE, renderer);
  const ground = new THREE.Mesh(new THREE.CircleGeometry(80, 64), new THREE.MeshStandardMaterial({ color: 0x5b6573, roughness: 0.95, metalness: 0.02 }));
  ground.rotation.x = -Math.PI / 2;
  ground.receiveShadow = true;
  scene.add(ground);
  const road = roadRibbon(THREE, {
    east: [0, 0],
    north: [-20, 20],
    up: [0, 0],
    half: 4,
    lift: 0.01,
    material: new THREE.MeshStandardMaterial({ color: 0x474f5c, roughness: 0.9, side: THREE.DoubleSide }),
  });
  scene.add(road);
  const camera = new THREE.PerspectiveCamera(36, 1, 0.08, 200);
  const car = new THREE.Group();
  scene.add(car);
  const paint = paintFor(location.search);
  let alive = true;
  const resize = () => {
    const w = canvas.clientWidth || window.innerWidth;
    const h = canvas.clientHeight || window.innerHeight;
    renderer.setSize(w, h, false);
    const portrait = w / h < 0.9;
    camera.aspect = w / Math.max(1, h);
    camera.fov = portrait ? 48 : 34;
    camera.updateProjectionMatrix();
    camera.userData.portrait = portrait;
  };
  resize();
  window.addEventListener("resize", resize);
  const boot = (async () => {
    const spec = resolveBody(await fetch("/replay/body.json").then((r) => r.json()));
    car.add(shellCar(THREE, spec, paint));
    try {
      const res = await fetch("/assets/model-y.glb", { cache: "no-store" });
      if (res.ok) {
        const model = await parseGlb(THREE, await res.arrayBuffer(), { paint });
        if (model) {
          placeContract(THREE, model, spec);
          while (car.children.length) car.remove(car.children[0]);
          car.add(model);
        }
      }
    } catch (e) {
      return;
    }
  })();
  let t0 = performance.now();
  const frame = (now) => {
    if (!alive) return;
    requestAnimationFrame(frame);
    const t = (now - t0) / 1000;
    car.rotation.y = t * 0.15;
    const yaw = 0.62 + Math.sin(t * 0.07) * 0.18;
    const portrait = camera.userData.portrait;
    const dist = portrait ? 11.5 : 9.6;
    camera.position.set(Math.sin(yaw) * dist, portrait ? 2.5 : 1.85, Math.cos(yaw) * dist);
    camera.lookAt(portrait ? -0.35 : -2.5, portrait ? -1.5 : 0.62, 0);
    renderer.render(scene, camera);
  };
  requestAnimationFrame(frame);
  return { stop() { alive = false; }, ready: boot, resize };
}
