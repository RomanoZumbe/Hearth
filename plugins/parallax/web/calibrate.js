// The calibration wizard (P10): a DOM overlay over the view, four steps. 1) the screen's
// diagonal (the aspect ratio comes from the browser), 2) where the camera sits and its field
// of view, 3) "sit normally, look at the middle" -> the current head position becomes the
// centre, 4) a check with the strength slider. Opens the first time the camera is switched on,
// and again from the view or the settings. Stored per browser (calib.js), saved on Done.

import { normalizeCalib, saveCalib, screenAspect, screenFromDiagonal } from "./calib.js";

export const PRESETS = [13, 14, 16, 24, 27, 55, 65];

const STYLE = `
.plx-cal{position:absolute;inset:0;z-index:20;display:flex;align-items:center;justify-content:center;background:color-mix(in srgb,var(--bg,#000) 70%,transparent);color:var(--text,#eee);font:inherit;}
body>.plx-cal{position:fixed;z-index:1000;}
.plx-cal.plx-cal-check{align-items:flex-end;background:transparent;pointer-events:none;}
.plx-cal-panel{pointer-events:auto;box-sizing:border-box;width:min(30rem,calc(100% - 2rem));max-height:calc(100% - 2rem);overflow:auto;margin:1rem;padding:1.25rem 1.4rem;border-radius:var(--radius,12px);background:var(--bg-raised,#222);color:var(--text,#eee);box-shadow:var(--shadow,0 10px 40px rgba(0,0,0,.5));border:1px solid var(--line,transparent);}
.plx-cal h2{margin:0 0 .2rem;font-size:1.15rem;}
.plx-cal-step{color:var(--text-2,#aaa);font-size:.85rem;margin-bottom:.8rem;}
.plx-cal p{margin:.4rem 0 .8rem;color:var(--text-2,#aaa);line-height:1.4;}
.plx-cal-row{display:flex;flex-wrap:wrap;gap:.4rem;align-items:center;margin:.5rem 0;}
.plx-cal label{display:flex;gap:.45rem;align-items:center;}
.plx-cal input[type=number]{width:5.5rem;padding:.3rem .4rem;border-radius:6px;border:1px solid var(--line,#555);background:var(--bg,#111);color:var(--text,#eee);font:inherit;}
.plx-cal input[type=range]{flex:1;accent-color:var(--accent,#e70);}
.plx-cal-chip{padding:.3rem .65rem;border-radius:999px;border:1px solid var(--line,#555);background:transparent;color:var(--text,#eee);font:inherit;cursor:pointer;}
.plx-cal-chip[aria-pressed=true]{background:var(--accent,#e70);border-color:var(--accent,#e70);color:var(--bg,#000);}
.plx-cal-note{font-size:.85rem;color:var(--text-2,#aaa);}
.plx-cal-live{font-variant-numeric:tabular-nums;padding:.5rem .7rem;border-radius:8px;background:var(--bg,#111);margin:.6rem 0;}
.plx-cal-live.ok{outline:2px solid var(--accent,#e70);}
.plx-cal-actions{display:flex;gap:.5rem;justify-content:flex-end;margin-top:1rem;flex-wrap:wrap;}
.plx-cal-actions .plx-cal-skip{margin-right:auto;}
.plx-cal-btn{padding:.45rem .95rem;border-radius:8px;border:1px solid var(--line,#555);background:transparent;color:var(--text,#eee);font:inherit;cursor:pointer;}
.plx-cal-btn.primary{background:var(--accent,#e70);border-color:var(--accent,#e70);color:var(--bg,#000);}
.plx-cal-btn:disabled{opacity:.5;cursor:default;}
.plx-cal :focus-visible{outline:2px solid var(--accent,#e70);outline-offset:2px;}
`;

function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "class") el.className = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid);
  return el;
}

const round1 = (x) => Math.round(x * 10) / 10;

/** Opens the wizard over `container` (the view's root element). `tracker` may be null (no
 *  camera): step 3 can then only be skipped. onDone(calib) gets the saved calibration;
 *  onCancel() leaves the old one in place (also with Escape). Returns { close() }. */
export function openCalibration(container, { calib, tracker = null, onDone, onCancel, storage } = {}) {
  const original = normalizeCalib(calib || {});
  let draft = structuredClone(original);
  let step = 1, timer = null, closed = false;
  const aspect = screenAspect();

  const restorePos = container !== container.ownerDocument?.body && getComputedStyle(container).position === "static" ? (container.style.position = "relative", true) : false;
  const root = h("div", { class: "plx-cal", role: "dialog", "aria-modal": "true", "aria-label": "Parallax calibration" });
  root.append(h("style", {}, STYLE));
  const panel = h("div", { class: "plx-cal-panel" });
  root.append(panel);
  container.append(root);
  // keys go to the wizard while it's open (Escape cancels; the view's keys stay quiet)
  root.tabIndex = -1;
  queueMicrotask(() => root.focus({ preventScroll: true }));

  const apply = () => tracker?.setCalib?.(draft);
  const setDiagonal = (inches) => {
    const d = Number(inches);
    if (!(d >= 5 && d <= 300)) return false;
    draft.diagonalIn = d;
    Object.assign(draft, screenFromDiagonal(d, aspect));
    return true;
  };

  function close() {
    if (closed) return;
    closed = true;
    clearInterval(timer);
    root.remove();
    if (restorePos) container.style.position = "";
  }
  function cancel() { tracker?.setCalib?.(original); close(); onCancel?.(); }
  function finish() {
    draft.done = true;
    draft = normalizeCalib(draft);
    saveCalib(draft, storage);
    tracker?.setCalib?.(draft);
    close();
    onDone?.(structuredClone(draft));
  }

  root.addEventListener("keydown", (e) => {
    e.stopPropagation();           // the view's own keys (Space, arrows, S, K …) stay quiet while this is open
    if (e.key === "Escape") { e.preventDefault(); cancel(); }
  });
  for (const type of ["keyup", "keypress", "pointerdown", "click", "wheel"]) root.addEventListener(type, (e) => e.stopPropagation());

  const header = (title) => [h("div", { class: "plx-cal-step" }, `Step ${step} of 4`), h("h2", {}, title)];
  const actions = (...btns) => h("div", { class: "plx-cal-actions" }, ...btns);
  const btn = (label, onclick, cls = "") => h("button", { type: "button", class: `plx-cal-btn ${cls}`.trim(), onclick }, label);
  const go = (n) => { step = n; render(); };

  function screenStep() {
    const size = h("div", { class: "plx-cal-note" });
    const input = h("input", { type: "number", min: "5", max: "300", step: "0.1", value: String(draft.diagonalIn), "aria-label": "Diagonal in inches" });
    const chips = PRESETS.map((p) => h("button", { type: "button", class: "plx-cal-chip", "aria-pressed": String(p === draft.diagonalIn), onclick: () => { setDiagonal(p); input.value = String(p); show(); } }, `${p}″`));
    const show = () => {
      for (const c of chips) c.setAttribute("aria-pressed", String(parseFloat(c.textContent) === draft.diagonalIn));
      size.textContent = `${round1(draft.widthCm)} × ${round1(draft.heightCm)} cm (aspect ratio ${round1(aspect * 9)}:9 from this browser)`;
    };
    input.addEventListener("input", () => { if (setDiagonal(input.value)) show(); });
    show();
    return [
      ...header("Screen size"),
      h("p", {}, "How big is this screen? The diagonal in inches, as in the screen's specs."),
      h("div", { class: "plx-cal-row" }, chips),
      h("div", { class: "plx-cal-row" }, h("label", {}, "Diagonal", input, "inches")),
      size,
      actions(btn("Cancel", cancel, "plx-cal-skip"), btn("Next", () => { apply(); go(2); }, "primary")),
    ];
  }

  function cameraStep() {
    const num = (value, onchange, attrs = {}) => {
      const i = h("input", { type: "number", step: "0.5", value: String(value), ...attrs });
      i.addEventListener("input", () => { const n = Number(i.value); if (Number.isFinite(n)) onchange(n); });
      return i;
    };
    const other = h("div", { class: "plx-cal-row" },
      h("label", {}, "Right of centre", num(draft.cameraOffsetCm.x, (n) => { draft.cameraOffsetCm.x = n; }, { "aria-label": "Camera offset right in cm" }), "cm"),
      h("label", {}, "Above centre", num(draft.cameraOffsetCm.y, (n) => { draft.cameraOffsetCm.y = n; }, { "aria-label": "Camera offset up in cm" }), "cm"));
    const choices = [["top", "Top centre"], ["bottom", "Bottom centre"], ["other", "Somewhere else"]];
    const chips = choices.map(([v, label]) => h("button", { type: "button", class: "plx-cal-chip", "aria-pressed": String(draft.camera === v), onclick: () => {
      if (draft.camera !== v) draft.cameraOffsetCm = { x: 0, y: 0, z: 0 };
      draft.camera = v; render();
    } }, label));
    return [
      ...header("Camera"),
      h("p", {}, "Where is the webcam? Centred on the top or bottom edge of the screen, or somewhere else (its lens in cm from the screen's centre)."),
      h("div", { class: "plx-cal-row" }, chips),
      draft.camera === "other" ? other : null,
      h("div", { class: "plx-cal-row" }, h("label", {}, "Field of view", num(draft.hfovDeg, (n) => { if (n >= 10 && n <= 170) draft.hfovDeg = n; }, { min: "10", max: "170", step: "1", "aria-label": "Horizontal field of view in degrees" }), "°")),
      h("div", { class: "plx-cal-note" }, "Most laptop webcams see about 60° across. If distances come out wrong, adjust it."),
      actions(btn("Back", () => { apply(); go(1); }, "plx-cal-skip"), btn("Next", () => { apply(); go(3); }, "primary")),
    ];
  }

  function centreStep() {
    const live = h("div", { class: "plx-cal-live", "aria-live": "polite" });
    const use = btn("Use this position", () => {
      const next = tracker?.recenter?.();
      if (!next) return;
      draft.trimCm = { ...next.trimCm };
      draft.centre = { ...next.centre };
      apply();
      go(4);
    }, "primary");
    const tick = () => {
      const m = tracker?.measured?.();
      const p = m ? null : tracker?.pose?.();
      const eye = m || (p?.tracked ? p.eye : null);
      use.disabled = !eye;
      live.classList.toggle("ok", !!eye);
      live.textContent = !tracker ? "The camera is off, so the centre can't be measured. Skip this step, or switch the camera on and calibrate again."
        : eye ? `Face found, about ${Math.round(eye.z)} cm from the screen.` : "Looking for your face…";
    };
    tick();
    timer = setInterval(tick, 200);
    return [
      ...header("Centre"),
      h("p", {}, "Sit as you normally do and look at the middle of the screen. Then use this position: it becomes the centre of the effect."),
      live,
      actions(btn("Back", () => go(2), "plx-cal-skip"), btn("Skip", () => go(4)), use),
    ];
  }

  function checkStep() {
    root.classList.add("plx-cal-check");
    const value = h("span", { class: "plx-cal-note" }, draft.strength.toFixed(2));
    const slider = h("input", { type: "range", min: "0", max: "1.5", step: "0.05", value: String(draft.strength), "aria-label": "Strength" });
    slider.addEventListener("input", () => { draft.strength = Number(slider.value); value.textContent = draft.strength.toFixed(2); apply(); });
    const drift = h("input", { type: "checkbox", checked: draft.drift !== false });
    drift.addEventListener("change", () => { draft.drift = drift.checked; apply(); });
    return [
      ...header("Check"),
      h("p", {}, "Move your head: the scene should stay put behind the screen, like a view through a window. 1.0 is physically correct; less is calmer."),
      h("div", { class: "plx-cal-row" }, h("label", { style: "flex:1" }, "Strength", slider), value),
      h("div", { class: "plx-cal-row" }, h("label", {}, drift, "Drift slowly when no face is seen")),
      actions(btn("Back", () => go(3), "plx-cal-skip"), btn("Done", finish, "primary")),
    ];
  }

  function render() {
    if (closed) return;
    clearInterval(timer); timer = null;
    root.classList.remove("plx-cal-check");
    const parts = step === 1 ? screenStep() : step === 2 ? cameraStep() : step === 3 ? centreStep() : checkStep();
    panel.replaceChildren(...parts.filter(Boolean));
    (panel.querySelector(".plx-cal-btn.primary:not(:disabled)") || panel.querySelector("button, input"))?.focus?.();
  }

  render();
  return { close: cancel, get step() { return step; } };
}
