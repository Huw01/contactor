import { startStage } from "/lab/scene.js";
import * as THREE from "/replay/three.module.js";

export function createStage(studioCanvas, driveCanvas) {
  let studio = null;
  let drive = null;
  let mode = "studio";

  function showStudio() {
    driveCanvas.classList.add("is-hidden");
    studioCanvas.classList.remove("is-hidden");
    if (drive) drive.setPlaying(false);
    if (!studio) studio = startStage(studioCanvas);
    else studio.resize();
    mode = "studio";
    return studio.ready;
  }

  function showDrive(samples, meta) {
    studioCanvas.classList.add("is-hidden");
    driveCanvas.classList.remove("is-hidden");
    if (drive) drive.stop();
    drive = mountDrive(driveCanvas, samples, meta || {});
    mode = "drive";
    return drive.ready;
  }

  return {
    showStudio,
    showDrive,
    seek(t) { if (drive) drive.seek(t); },
    setPlaying(on) { if (drive) drive.setPlaying(on); },
    setRate(rate) { if (drive) drive.setRate(rate); },
    time() { return drive && mode === "drive" ? drive.time() : 0; },
    duration() { return drive ? drive.duration : 0; },
    frames() { return mode === "drive" && drive ? drive.frames : (studio ? 1 : 0); },
    mode() { return mode; },
    resize() {
      if (mode === "studio" && studio) studio.resize();
      if (drive && mode === "drive") drive.resize();
    },
  };
}

function mountDrive(canvas, samples, meta) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: false, preserveDrawingBuffer: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.25;
  renderer.setClearColor(0x1a222c, 1);
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x1a222c);
  scene.add(new THREE.HemisphereLight(0xd5dee8, 0x1c2430, 1.15));
  const key = new THREE.DirectionalLight(0xfff4e8, 2.4);
  key.position.set(40, 80, 20);
  scene.add(key);
  const pts = samples.map((s) => new THREE.Vector3(s.x_m || 0, 0, -(s.y_m || 0)));
  const box = new THREE.Box3();
  if (pts.length) box.setFromPoints(pts);
  else box.set(new THREE.Vector3(-10, 0, -10), new THREE.Vector3(10, 0, 10));
  const center = box.getCenter(new THREE.Vector3());
  const size = box.getSize(new THREE.Vector3());
  const span = Math.max(size.x, size.z, 20);
  scene.fog = new THREE.FogExp2(0x1a222c, 0.55 / span);
  const ground = new THREE.Mesh(
    new THREE.CircleGeometry(span * 0.95, 64),
    new THREE.MeshStandardMaterial({ color: 0x3a4452, roughness: 0.95, metalness: 0.02 })
  );
  ground.rotation.x = -Math.PI / 2;
  ground.position.set(center.x, -0.2, center.z);
  scene.add(ground);
  if (pts.length > 1) {
    const half = Math.max(span * 0.014, 2.4);
    const ribbon = new THREE.Mesh(
      ribbonGeometry(pts, half),
      new THREE.MeshBasicMaterial({ color: 0x1e6f64, transparent: true, opacity: 0.85, side: THREE.DoubleSide })
    );
    scene.add(ribbon);
    const line = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints(pts),
      new THREE.LineBasicMaterial({ color: 0x5ff0d8 })
    );
    line.position.y = 0.8;
    scene.add(line);
  }
  const marker = new THREE.Group();
  const disc = new THREE.Mesh(
    new THREE.CircleGeometry(span * 0.04, 28),
    new THREE.MeshBasicMaterial({ color: 0xfff7ea })
  );
  disc.rotation.x = -Math.PI / 2;
  disc.position.y = 1.4;
  const body = new THREE.Mesh(
    new THREE.ConeGeometry(span * 0.018, span * 0.08, 8),
    new THREE.MeshStandardMaterial({ color: 0xffc15a, emissive: 0x8a4b12, roughness: 0.4 })
  );
  body.rotation.x = Math.PI / 2;
  body.position.y = span * 0.02;
  marker.add(disc, body);
  scene.add(marker);
  const camera = new THREE.PerspectiveCamera(38, 1, Math.max(0.5, span / 800), span * 12);
  let alive = true;
  let playing = true;
  let rate = 4;
  let frames = 0;
  const duration = samples.length ? samples[samples.length - 1].t_s : 0;
  let sim = duration * 0.52;
  let readyResolve;
  const ready = new Promise((resolve) => { readyResolve = resolve; });

  function place(t) {
    const pose = poseAt(samples, t);
    if (!pose) {
      marker.position.set(center.x, span * 0.02, center.z);
      return;
    }
    marker.position.set(pose.x, span * 0.02, -pose.y);
    marker.rotation.y = -pose.h;
  }

  function frameCamera(now) {
    const ang = now * 0.00008;
    const portrait = camera.userData.portrait;
    const dist = span * (portrait ? 0.7 : 0.62);
    const shiftX = portrait ? 0 : -span * 0.16;
    const shiftZ = portrait ? -span * 0.2 : 0;
    camera.position.set(center.x + shiftX + Math.sin(ang) * span * 0.08, span * (portrait ? 0.95 : 0.5), center.z + dist);
    camera.lookAt(center.x + shiftX, 0, center.z + shiftZ);
  }

  function resize() {
    const w = canvas.clientWidth || window.innerWidth;
    const h = canvas.clientHeight || window.innerHeight;
    renderer.setSize(w, h, false);
    camera.aspect = w / Math.max(1, h);
    camera.userData.portrait = w / h < 0.9;
    camera.updateProjectionMatrix();
  }

  function seek(t) {
    sim = Math.min(duration, Math.max(0, t));
    place(sim);
  }

  let last = performance.now();
  function loop(now) {
    if (!alive) return;
    requestAnimationFrame(loop);
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    if (playing && duration > 0) {
      sim += dt * rate;
      if (sim > duration) sim = 0;
    }
    place(sim);
    resize();
    frameCamera(now);
    renderer.render(scene, camera);
    frames += 1;
    if (frames === 2) readyResolve();
  }
  resize();
  place(sim);
  requestAnimationFrame(loop);
  return {
    ready,
    duration,
    get frames() { return frames; },
    time() { return sim; },
    seek,
    setPlaying(on) { playing = on; },
    setRate(next) { rate = next; },
    resize,
    stop() {
      alive = false;
      renderer.dispose();
      renderer.forceContextLoss();
    },
  };
}

function poseAt(samples, t) {
  if (!samples.length) return null;
  let i = 0;
  while (i < samples.length - 1 && samples[i + 1].t_s < t) i += 1;
  const a = samples[i];
  const b = samples[Math.min(samples.length - 1, i + 1)];
  const span = b.t_s - a.t_s;
  const u = span > 0 ? Math.min(1, Math.max(0, (t - a.t_s) / span)) : 0;
  return {
    x: a.x_m + (b.x_m - a.x_m) * u,
    y: a.y_m + (b.y_m - a.y_m) * u,
    h: Number.isFinite(a.heading_rad) ? a.heading_rad : 0,
  };
}

function ribbonGeometry(pts, half) {
  const positions = new Float32Array(pts.length * 6);
  for (let i = 0; i < pts.length; i += 1) {
    const a = pts[Math.max(0, i - 1)];
    const b = pts[Math.min(pts.length - 1, i + 1)];
    let dx = b.x - a.x;
    let dz = b.z - a.z;
    const len = Math.hypot(dx, dz) || 1;
    dx /= len;
    dz /= len;
    const o = i * 6;
    positions[o] = pts[i].x + -dz * half;
    positions[o + 1] = 0.35;
    positions[o + 2] = pts[i].z + dx * half;
    positions[o + 3] = pts[i].x - -dz * half;
    positions[o + 4] = 0.35;
    positions[o + 5] = pts[i].z - dx * half;
  }
  const idx = [];
  for (let i = 0; i < pts.length - 1; i += 1) {
    const k = i * 2;
    idx.push(k, k + 1, k + 2, k + 1, k + 3, k + 2);
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  geo.setIndex(idx);
  return geo;
}
