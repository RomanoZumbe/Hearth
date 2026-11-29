// Mixes (plugin API 1): the frontend of the Mixes plugin. Its rows on "For you" (mixes, moods,
// smart playlists, radio) come from Hearth itself (`/api/foryou/plugins`), which asks the
// plugin's backend; this adds what only a browser needs: a bar on "For you" to make and manage
// smart playlists, "Start radio" on tracks, albums and artists, and "More / Less like this" on
// Now Playing while a radio plays.

const SORTS = [
  ["random", "Random"], ["title", "Title"], ["artist", "Artist"], ["added", "Recently added"], ["year", "Newest first"],
  ["plays", "Most played"], ["least_played", "Least played"], ["tempo", "Tempo (slow to fast)"],
];

export function activate(hearth) {
  const { h, icon, toast, modal } = hearth.ui;

  /** Start a radio in the selected zone: Hearth queues the first tracks with your rights and the
   *  plugin keeps the queue going. */
  async function startRadio(kind, id, title) {
    const z = hearth.zone();
    if (!z) { toast("Pick a zone first"); return; }
    try {
      await hearth.api(`/foryou/plugins/mixes/radio-${kind}-${id}/play`, { method: "POST", body: { zone: z.id } });
      radioCache.delete(z.id);
      toast(`Radio: ${title || "more like this"}`);
    } catch (e) { toast(e.message); }
  }

  // ----- smart playlists -----

  function editor(existing, done) {
    let close;
    const name = h("input", { class: "input mx-name", placeholder: "Name", value: existing?.name || "", maxlength: 80 });
    const query = h("input", { class: "input mx-query", placeholder: "Search, e.g. genre:jazz year:1950-1969 -fav:", value: existing?.query || "" });
    const sort = h("select", { class: "input mx-sort" }, SORTS.map(([v, l]) => h("option", { value: v, selected: (existing?.sort || "random") === v }, l)));
    const count = h("input", { class: "input mx-count", type: "number", min: 1, max: 2000, placeholder: "No limit", value: existing?.limit_count ?? "" });
    const minutes = h("input", { class: "input mx-minutes", type: "number", min: 1, max: 1440, placeholder: "No limit", value: existing?.limit_minutes ?? "" });
    const shared = h("input", { type: "checkbox", class: "mx-shared", checked: !!existing?.shared });
    const preview = h("div", { class: "mx-preview small muted" }, "");
    const body = () => ({
      name: name.value.trim(), query: query.value.trim(), sort: sort.value, shared: shared.checked,
      limit_count: Number(count.value) || null, limit_minutes: Number(minutes.value) || null,
    });
    let timer = 0;
    const refresh = () => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const b = body();
        if (!b.query) { preview.replaceChildren(""); return; }
        try {
          const r = await hearth.backend("smart/preview", { method: "POST", body: { ...b, name: b.name || "preview" } });
          preview.replaceChildren(
            r.error ? h("span", { class: "mx-error" }, r.error) : h("span", { class: "mx-count-line" }, `${r.count} track${r.count === 1 ? "" : "s"}`),
            ...(r.tracks || []).slice(0, 8).map((t) => h("div", { class: "mx-preview-track" }, `${t.title} — ${t.artist}`)),
          );
        } catch (e) { preview.replaceChildren(h("span", { class: "mx-error" }, e.message)); }
      }, 300);
    };
    for (const el of [query, sort, count, minutes]) el.addEventListener("input", refresh);
    const save = h("button", {
      class: "btn primary mx-save",
      onclick: async () => {
        try {
          const b = body();
          if (existing) await hearth.backend(`smart/${existing.id}`, { method: "PUT", body: b });
          else await hearth.backend("smart", { method: "POST", body: b });
          close?.();
          done?.();
        } catch (e) { toast(e.message); }
      },
    }, existing ? "Save" : "Create");
    const panel = modal((p) => p.append(
      h("h2", {}, existing ? "Edit smart playlist" : "New smart playlist"),
      h("label", { class: "field" }, h("span", {}, "Name"), name),
      h("label", { class: "field" }, h("span", {}, "Search"), query),
      h("p", { class: "small muted" }, "Hearth's search: words, artist:, album:, genre:, year:1990-1999, tag:, fav:, a minus to leave out."),
      h("div", { class: "mx-grid" },
        h("label", { class: "field" }, h("span", {}, "Order"), sort),
        h("label", { class: "field" }, h("span", {}, "At most (tracks)"), count),
        h("label", { class: "field" }, h("span", {}, "At most (minutes)"), minutes)),
      h("label", { class: "field-row" }, shared, h("span", {}, " Everyone in the household sees it")),
      preview,
      h("div", { class: "modal-actions" }, save),
    ), "mx-editor");
    close = () => { panel.closest(".modal-root")?.querySelector(".modal-x")?.click(); };
    refresh();
    name.focus();
  }

  async function manager() {
    let list = [];
    try { list = await hearth.backend("smart"); } catch (e) { toast(e.message); return; }
    const reload = () => { manager(); rerender(); };
    modal((p) => p.append(
      h("h2", {}, "Smart playlists"),
      list.length ? h("div", { class: "mx-list" }, list.map((s) => h("div", { class: "mx-item", "data-smart": s.id },
        h("div", { class: "mx-item-text" }, h("div", { class: "mx-item-name" }, s.name), h("div", { class: "small muted" }, s.query + (s.shared ? " · shared" : ""))),
        s.mine ? h("button", { class: "icon-btn sm mx-edit", title: "Edit", onclick: () => editor(s, reload) }, icon("pencil")) : null,
        s.mine ? h("button", {
          class: "icon-btn sm mx-delete", title: "Delete",
          onclick: async () => {
            if (!confirm(`Delete "${s.name}"?`)) return;
            try { await hearth.backend(`smart/${s.id}`, { method: "DELETE" }); reload(); } catch (e) { toast(e.message); }
          },
        }, icon("x")) : null)))
        : h("p", { class: "muted" }, "None yet."),
      h("div", { class: "modal-actions" }, h("button", { class: "btn primary mx-new", onclick: () => editor(null, reload) }, "New smart playlist")),
    ), "mx-manager");
  }

  /** The "For you" page again (after a change). */
  const rerender = () => { if (location.hash === "" || location.hash.startsWith("#/albums") || location.hash === "#/") hearth.ui.render(); };

  hearth.slots.add("foryou.rows", () => h("div", { class: "mx-bar" },
    h("button", { class: "btn mx-new-smart", onclick: () => editor(null, rerender) }, icon("plus"), " Smart playlist"),
    h("button", { class: "btn mx-manage", onclick: manager }, icon("list"), " Manage"),
    h("button", {
      class: "btn mx-refresh", title: "Make your mixes again now",
      onclick: async () => {
        try { await hearth.backend("refresh", { method: "POST" }); rerender(); toast("Mixes made again"); } catch (e) { toast(e.message); }
      },
    }, icon("repeat"), " New mixes")));

  // ----- radio -----

  hearth.menus.track({ label: "Start radio", icon: "radio", run: (t) => startRadio("track", t.id, t.title) });

  hearth.slots.add("album.actions", ({ album }) => album?.id
    ? h("button", { class: "btn mx-radio-album", title: "A radio from this album", onclick: () => startRadio("album", album.id, album.title) }, icon("radio"), " Radio")
    : null);
  hearth.slots.add("artist.actions", ({ artist }) => artist?.id
    ? h("button", { class: "btn mx-radio-artist", title: "A radio from this artist", onclick: () => startRadio("artist", artist.id, artist.name) }, icon("radio"), " Radio")
    : null);

  // Is a radio playing in a zone? Asked at most every 20 s per zone (Now Playing renders often).
  const radioCache = new Map();
  function radioActive(zoneId, repaint) {
    const c = radioCache.get(zoneId);
    if (c && Date.now() - c.at < 20000) return c.active;
    radioCache.set(zoneId, { at: Date.now(), active: c?.active || false });
    hearth.backend(`radio/${encodeURIComponent(zoneId)}`).then((r) => {
      const was = c?.active || false;
      radioCache.set(zoneId, { at: Date.now(), active: !!r.active });
      if (was !== !!r.active) repaint();
    }).catch(() => {});
    return c?.active || false;
  }

  hearth.slots.add("now.actions", ({ zone, item }) => {
    if (!zone?.id || !item?.track_id) return null;
    const box = h("span", { class: "mx-steer" });
    const paint = () => {
      if (!radioActive(zone.id, paint)) { box.replaceChildren(); return; }
      const steer = (more) => async () => {
        try {
          await hearth.backend("radio/steer", { method: "POST", body: { zone: zone.id, track: item.track_id, more } });
          toast(more ? "More like this" : "Less like this");
        } catch (e) { toast(e.message); }
      };
      box.replaceChildren(
        h("button", { class: "icon-btn mx-more", title: "More like this", onclick: steer(true) }, icon("plus")),
        h("button", { class: "icon-btn mx-less", title: "Less like this", onclick: steer(false) }, icon("x")),
      );
    };
    paint();
    return box;
  });
}
