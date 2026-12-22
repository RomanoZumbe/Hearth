// Colours of the parallax view (plan P14): Hearth's Now Playing colour setting decides.
// "From the cover" (html[data-np-colors="cover"], the default) takes the accent from the cover
// like the app's own Now Playing; "From the theme" uses the theme's colours throughout.

/** The average colour of a picture's more saturated pixels (as the app's npCoverColor). */
export function coverAccent(img, doc = globalThis.document) {
  try {
    const c = doc.createElement("canvas");
    c.width = c.height = 24;
    const ctx = c.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0, 24, 24);
    return accentOf(ctx.getImageData(0, 0, 24, 24).data);
  } catch { return null; } // tainted or unavailable
}

/** RGBA bytes → "rgb(…)" of the saturated pixels, or null when there are too few. */
export function accentOf(d) {
  let r = 0, g = 0, b = 0, n = 0;
  for (let i = 0; i + 2 < d.length; i += 4) {
    const mx = Math.max(d[i], d[i + 1], d[i + 2]), mn = Math.min(d[i], d[i + 1], d[i + 2]);
    if (mx - mn > 40 && mx > 60) { r += d[i]; g += d[i + 1]; b += d[i + 2]; n++; }
  }
  return n > 8 ? `rgb(${Math.round(r / n)},${Math.round(g / n)},${Math.round(b / n)})` : null;
}

/** A CSS variable's value resolved to a colour string (e.g. "rgb(…)"), or the fallback. */
function cssColor(name, fallback, parent) {
  const doc = parent?.ownerDocument || globalThis.document;
  if (!doc?.createElement) return fallback;
  const probe = doc.createElement("span");
  probe.style.color = `var(${name}, ${fallback})`;
  (parent || doc.body).append(probe);
  const c = globalThis.getComputedStyle?.(probe).color || "";
  probe.remove();
  return c && c !== "" ? c : fallback;
}

/** Whether the person wants the cover's colours (Hearth's Now Playing colours setting). */
export const fromCover = (doc = globalThis.document) => (doc?.documentElement?.dataset?.npColors || "cover") !== "theme";

/** The view's colours: the theme's, with the cover's accent when the setting says so. */
export function currentColors(rootEl, cover = null) {
  const theme = {
    accent: cssColor("--accent", "#e0a040", rootEl),
    accent2: cssColor("--accent-2", "#c06030", rootEl),
    text: cssColor("--text", "#f0f0f0", rootEl),
    text2: cssColor("--text-2", "#b0b0b0", rootEl),
    bg: cssColor("--bg", "#101014", rootEl),
  };
  const useCover = fromCover(rootEl?.ownerDocument) && !!cover;
  // like the app's Now Playing "from the cover": the cover's colour as accent, white text
  if (fromCover(rootEl?.ownerDocument)) return { ...theme, accent: cover || theme.accent, accent2: cover || theme.accent2, text: "#ffffff", text2: "rgba(255,255,255,0.72)", bg: "#0b0b0f", fromCover: useCover };
  return { ...theme, fromCover: false };
}
