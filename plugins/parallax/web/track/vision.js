// MediaPipe Tasks Vision, vendored (Apache-2.0): one WASM runtime for the face and the hand
// tracker. Nothing is fetched until the camera is switched on; both loaders are singletons,
// so the face tracker and the hand tracker share one download and one runtime.

const VENDOR = new URL("../vendor/", import.meta.url);
const BUNDLE = new URL("tasks-vision-1.5.0/vision_bundle.mjs", VENDOR).href;
const WASM = new URL("tasks-vision-1.5.0/wasm/", VENDOR);

export const MODELS = {
  face: new URL("models/face_landmarker.task", VENDOR),
  hand: new URL("models/hand_landmarker.task", VENDOR),
};

let tasks = null, fileset = null;

/** The WASM fileset: given explicitly (SIMD build only; FilesetResolver would ask for the
 *  nosimd file on browsers without SIMD, which is not vendored). */
export function loadVision() {
  fileset ||= Promise.resolve({
    wasmLoaderPath: new URL("vision_wasm_internal.js", WASM).href,
    wasmBinaryPath: new URL("vision_wasm_internal.wasm", WASM).href,
  });
  return fileset;
}

/** The task classes (a dynamic import of the bundle, once). */
export function loadTasks() {
  tasks ||= import(BUNDLE).then((m) => ({ FaceLandmarker: m.FaceLandmarker, HandLandmarker: m.HandLandmarker, FilesetResolver: m.FilesetResolver }));
  tasks.catch(() => { tasks = null; });  // a failed download can be tried again
  return tasks;
}

/** A task (`FaceLandmarker`, `HandLandmarker`) with the GPU delegate, else the CPU one.
 *  `options` without baseOptions.delegate; `model` is a URL from MODELS. */
export async function createTask(Task, model, options = {}) {
  const fs = await loadVision();
  let lastErr;
  for (const delegate of ["GPU", "CPU"]) {
    try {
      const task = await Task.createFromOptions(fs, { ...options, baseOptions: { ...(options.baseOptions || {}), modelAssetPath: String(model), delegate } });
      task.parallaxDelegate = delegate;  // "GPU" | "CPU", for the debug readout
      return task;
    } catch (e) { lastErr = e; }
  }
  throw lastErr;
}

/** Strictly increasing millisecond time stamps for detectForVideo (one clock per task). */
export function videoClock(now = () => performance.now()) {
  let last = -Infinity;
  return () => { const t = Math.max(now(), last + 1); last = t; return t; };
}
