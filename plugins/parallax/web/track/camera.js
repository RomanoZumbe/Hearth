// The webcam (P12): getUserMedia only on start(), every track stopped on stop(). While the
// tab is hidden the camera is off and comes back when it is visible again (if it was on).
// Frames stay in the browser: the video element only feeds the trackers, nothing is recorded
// or sent.

/** Whether the camera can work here, and why not: getUserMedia needs a secure context
 *  (https:// or localhost; Hearth's plain http://…:9330 is not one). */
export function cameraAvailable(win = globalThis) {
  if (win.isSecureContext === false) return { ok: false, reason: "insecure", message: "The camera needs a secure connection: open Hearth over https:// (for example through Caddy), not http://…:9330." };
  if (!win.navigator?.mediaDevices?.getUserMedia) return { ok: false, reason: "unsupported", message: "This browser offers no camera access." };
  return { ok: true, reason: null, message: "" };
}

export function createCamera({ width = 1280, height = 720 } = {}) {
  const listeners = new Set();
  let stream = null, video = null, wanted = false, starting = null, running = false;

  const set = (r) => {
    if (r === running) return;
    running = r;
    for (const fn of [...listeners]) { try { fn(running); } catch (e) { console.error("parallax camera listener", e); } }
  };

  const release = () => {
    if (stream) for (const tr of stream.getTracks()) tr.stop();
    stream = null;
    if (video) { video.pause?.(); video.srcObject = null; video.remove?.(); }
    video = null;
  };

  async function open() {
    const av = cameraAvailable();
    if (!av.ok) throw Object.assign(new Error(av.message), { name: "CameraUnavailable", reason: av.reason });
    const s = await navigator.mediaDevices.getUserMedia({
      audio: false,
      video: { width: { ideal: width }, height: { ideal: height }, facingMode: "user", frameRate: { ideal: 30 } },
    });
    if (!wanted) { for (const tr of s.getTracks()) tr.stop(); return null; } // stopped while asking
    stream = s;
    const v = document.createElement("video");
    v.muted = true; v.playsInline = true; v.autoplay = true;
    v.setAttribute("playsinline", ""); v.setAttribute("aria-hidden", "true");
    // In the page (but invisible) so requestVideoFrameCallback keeps firing everywhere.
    v.style.cssText = "position:fixed;left:0;top:0;width:2px;height:2px;opacity:0;pointer-events:none;z-index:-1";
    v.srcObject = s;
    document.body.appendChild(v);
    video = v;
    // A track that ends by itself (camera unplugged, permission revoked) switches it off.
    for (const tr of s.getTracks()) tr.addEventListener?.("ended", () => { if (stream === s) { wanted = false; release(); set(false); } });
    await v.play().catch(() => {});
    if (!v.videoWidth) await new Promise((res) => { v.addEventListener("loadedmetadata", res, { once: true }); setTimeout(res, 3000); });
    if (!wanted || video !== v) return null;
    set(true);
    return v;
  }

  function launch() {
    starting ||= open().finally(() => { starting = null; });
    return starting;
  }

  const onVisibility = () => {
    if (!wanted) return;
    if (document.hidden) { release(); set(false); }
    else if (!stream) launch().catch((e) => console.warn("parallax camera", e));
  };
  if (typeof document !== "undefined") document.addEventListener("visibilitychange", onVisibility);

  return {
    get running() { return running; },
    get video() { return video; },
    async start() {
      wanted = true;
      if (video && stream) return video;
      if (typeof document !== "undefined" && document.hidden) return null; // starts when visible
      try { return await launch(); } catch (e) { wanted = false; release(); set(false); throw e; }
    },
    stop() { wanted = false; release(); set(false); },
    onChange(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    destroy() { this.stop(); listeners.clear(); if (typeof document !== "undefined") document.removeEventListener("visibilitychange", onVisibility); },
  };
}
