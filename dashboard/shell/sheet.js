const PHONE = 840;

export function mountSheet(el) {
  let width = 400;
  let fraction = 0.62;
  let drag = null;
  let userSized = false;

  function phone() {
    return window.innerWidth < PHONE;
  }

  function apply() {
    const p = phone();
    el.classList.toggle("is-phone", p);
    document.documentElement.classList.toggle("is-phone", p);
    if (p) {
      const h = Math.round(Math.min(0.92, Math.max(0.26, fraction)) * window.innerHeight);
      el.style.height = h + "px";
      el.style.width = "100%";
      document.documentElement.style.setProperty("--sheet-h", h + "px");
      document.documentElement.style.setProperty("--sheet-w", "0px");
    } else {
      width = Math.min(Math.round(window.innerWidth * 0.46), Math.max(320, width));
      el.style.width = width + "px";
      el.style.height = "100%";
      document.documentElement.style.setProperty("--sheet-w", width + "px");
      document.documentElement.style.setProperty("--sheet-h", "0px");
    }
  }

  function setFraction(next) {
    if (userSized) return;
    fraction = next;
    apply();
  }

  function onDown(e, kind) {
    if (kind === "grip" && !phone()) return;
    if (kind === "edge" && phone()) return;
    drag = { kind, y: e.clientY, x: e.clientX, f: fraction, w: width, id: e.pointerId };
    e.currentTarget.setPointerCapture(e.pointerId);
  }

  function onMove(e) {
    if (!drag || drag.id !== e.pointerId) return;
    if (drag.kind === "grip") {
      fraction = drag.f + (drag.y - e.clientY) / window.innerHeight;
      apply();
    } else {
      width = drag.w + (drag.x - e.clientX);
      apply();
    }
  }

  function onUp(e) {
    if (!drag || drag.id !== e.pointerId) return;
    if (drag.kind === "grip") {
      userSized = true;
      const stops = [0.36, 0.58, 0.86];
      fraction = stops.reduce((best, s) => (Math.abs(s - fraction) < Math.abs(best - fraction) ? s : best));
      apply();
    }
    drag = null;
  }

  const grip = el.querySelector(".grip");
  const edge = el.querySelector(".edge");
  grip.addEventListener("pointerdown", (e) => onDown(e, "grip"));
  edge.addEventListener("pointerdown", (e) => onDown(e, "edge"));
  [grip, edge].forEach((node) => {
    node.addEventListener("pointermove", onMove);
    node.addEventListener("pointerup", onUp);
    node.addEventListener("pointercancel", onUp);
  });
  window.addEventListener("resize", apply);
  apply();
  return { apply, setFraction, phone };
}
