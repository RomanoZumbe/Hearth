// Ratings, an example Hearth plugin (plugin API 1): five stars on the album page, everyone's
// average beside them. The ratings live in the plugin's own database; its backend answers
// hearth.backend("album/<id>").

/** "★★★☆☆"-style text for an average (rounded to half stars, shown as whole ones). */
export function starsText(avg) {
  const n = Math.round(Number(avg) || 0);
  return "★".repeat(Math.max(0, Math.min(5, n))) + "☆".repeat(5 - Math.max(0, Math.min(5, n)));
}

export function activate(hearth) {
  const { h, toast } = hearth.ui;

  hearth.slots.add("album.actions", ({ album }) => {
    if (!album?.id) return null;
    const box = h("span", { class: "ratings-box", "data-album": album.id, style: { display: "inline-flex", alignItems: "center", gap: "4px", marginLeft: "8px" } });
    const paint = (r) => {
      const mine = r?.mine || 0;
      box.replaceChildren(
        ...[1, 2, 3, 4, 5].map((n) => h("button", {
          class: `icon-btn sm ratings-star${n <= mine ? " on" : ""}`, "data-stars": n, title: n === mine ? "Remove your rating" : `Rate ${n} of 5`,
          style: { color: n <= mine ? "var(--accent)" : "var(--text-3)", fontSize: "18px", lineHeight: "1" },
          onclick: async (e) => {
            e.stopPropagation();
            try { paint(await hearth.backend(`album/${album.id}`, { method: "PUT", body: { stars: n === mine ? 0 : n } })); } catch (err) { toast(err.message); }
          },
        }, n <= mine ? "★" : "☆")),
        h("span", { class: "small muted ratings-avg" }, r?.count ? `${Number(r.average).toFixed(1)} · ${r.count} rating${r.count === 1 ? "" : "s"}` : "no ratings yet"),
      );
    };
    hearth.backend(`album/${album.id}`).then(paint).catch(() => paint(null));
    return box;
  });
}
