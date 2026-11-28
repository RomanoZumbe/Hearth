// Example Hearth plugin (plugin API 1): a page of links with a nav link, a player bar button,
// and the link each person opened last (per-user storage). Everything goes through the `hearth`
// object; nothing reaches into the web app itself.

/** "name | address" lines → [{ name, url }], only http(s) addresses. */
export function parseLinks(text) {
  return String(text || "").split("\n").map((line) => {
    const [name, url] = line.split("|").map((s) => s.trim());
    return name && /^https?:\/\//i.test(url || "") ? { name, url } : null;
  }).filter(Boolean);
}

export function activate(hearth) {
  const { h, toast } = hearth.ui;
  const settings = () => hearth.settings.values();

  hearth.routes.add("page", {
    title: settings().title || "Links",
    icon: "link",
    nav: true,
    async render(view) {
      const last = hearth.storage ? await hearth.storage.user.get("last").catch(() => null) : null;
      const links = parseLinks(settings().links);
      view.append(
        h("div", { class: "view-head" }, h("h1", {}, settings().title || "Links")),
        links.length
          ? h("ul", { class: "links-list", style: { listStyle: "none", padding: 0 } }, links.map((l) => h("li", { style: { margin: "8px 0" } },
            h("a", { href: l.url, target: "_blank", rel: "noopener noreferrer", class: "btn ghost", onclick: () => hearth.storage?.user.set("last", l.name).catch(() => {}) }, l.name),
            last === l.name ? h("span", { class: "muted small last-opened", style: { marginLeft: "8px" } }, "opened last") : null)))
          : h("p", { class: "muted" }, "No links yet: add them in Settings → Plugins → Links."),
      );
    },
  });

  if (settings().bar_button) {
    hearth.slots.add("player.buttons", () => h("a", { class: "icon-btn sm links-bar-btn", href: "#/p/links/page", title: settings().title || "Links" }, hearth.ui.icon("link")));
  }

  // a track row action: look the track up on MusicBrainz (opens a new tab)
  hearth.menus.track({ label: "Find on MusicBrainz", icon: "search", run: async (track) => {
    try {
      const t = await hearth.api(`/tracks/${track.id}`);
      const q = encodeURIComponent(`${t.title || ""} ${t.artist || ""}`.trim());
      window.open(`https://musicbrainz.org/search?type=recording&query=${q}`, "_blank", "noopener");
    } catch (e) { toast(e.message); }
  } });
}
