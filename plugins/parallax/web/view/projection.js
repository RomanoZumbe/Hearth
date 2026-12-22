// Off-axis projection for the parallax view: the camera sits at the viewer's eye and looks
// straight at the screen plane (z = 0) without turning; the frustum always passes through the
// edges of the visible window (the view's canvas). Units are centimetres, the origin is the
// centre of that window, +z points towards the viewer (see CONTRACTS.md).

/** Frustum bounds at the near plane for an eye in front of a window of `screen` size. */
export function frustum(eye, screen, near) {
  const z = Math.max(1, eye.z); // never at or behind the glass
  const k = near / z;
  return {
    left: (-screen.widthCm / 2 - eye.x) * k,
    right: (screen.widthCm / 2 - eye.x) * k,
    top: (screen.heightCm / 2 - eye.y) * k,
    bottom: (-screen.heightCm / 2 - eye.y) * k,
  };
}

/** Put a THREE.PerspectiveCamera at the eye with the asymmetric frustum of the window. */
export function applyOffAxis(camera, eye, screen, near = 1, far = 2000) {
  const f = frustum(eye, screen, near);
  camera.position.set(eye.x, eye.y, Math.max(1, eye.z));
  camera.rotation.set(0, 0, 0);
  camera.updateMatrixWorld(true);
  camera.near = near;
  camera.far = far;
  camera.projectionMatrix.makePerspective(f.left, f.right, f.top, f.bottom, near, far);
  camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
}

/**
 * The view's window in centimetres: its size, and where its centre sits relative to the centre
 * of the physical screen (what the head tracker measures against). `rect` is the canvas's
 * client rect, `scr` the display in CSS pixels ({ width, height, left, top } of the browser
 * window's content on the screen), `calib` gives the display's size in cm.
 */
export function windowRect(rect, scr, calib) {
  const cmPerPx = calib.widthCm / (scr.width || 1);
  const cx = scr.left + rect.left + rect.width / 2, cy = scr.top + rect.top + rect.height / 2;
  return {
    widthCm: rect.width * cmPerPx,
    heightCm: rect.height * cmPerPx,
    offsetCm: { x: (cx - scr.width / 2) * cmPerPx, y: -(cy - scr.height / 2) * cmPerPx },
  };
}

/** Where the browser's page content sits on the screen, in CSS pixels (best effort). */
export function contentOnScreen(win = globalThis) {
  const s = win.screen || {};
  const full = !!win.document?.fullscreenElement;
  if (full) return { width: s.width || win.innerWidth, height: s.height || win.innerHeight, left: 0, top: 0 };
  // the window's toolbars sit above the content; their height is outer minus inner
  const chrome = Math.max(0, (win.outerHeight || 0) - (win.innerHeight || 0));
  return {
    width: s.width || win.innerWidth,
    height: s.height || win.innerHeight,
    left: (win.screenX || 0) - (s.availLeft || 0),
    top: (win.screenY || 0) - (s.availTop || 0) + chrome,
  };
}

/** The eye relative to the window's centre (the tracker measures it relative to the screen's). */
export const eyeInWindow = (eye, win) => ({ x: eye.x - win.offsetCm.x, y: eye.y - win.offsetCm.y, z: eye.z });
