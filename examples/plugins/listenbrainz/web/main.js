// ListenBrainz (plugin API 1): the web part. Each person enters their own ListenBrainz token on
// the plugin's tab in Settings; it is kept as their own value ("token"), which the backend
// (plugin.wasm) reads when one of their plays ends.
export function activate(hearth) {
  const { h, toast } = hearth.ui;
  hearth.settings.tab({
    title: "ListenBrainz",
    async render(view) {
      const store = hearth.storage;
      const mine = store?.user ? await store.user.get("token").catch(() => null) : null;
      const sent = store?.shared ? await store.shared.get("sent").catch(() => null) : null;
      const input = h("input", { type: "password", class: "rename-input", value: mine || "", placeholder: "Your ListenBrainz user token", autocomplete: "off", "aria-label": "ListenBrainz token" });
      const save = h("button", { class: "btn", onclick: async () => {
        try {
          await store.user.set("token", input.value.trim() || null);
          toast(input.value.trim() ? "Your token is saved: your plays go to ListenBrainz" : "Token removed");
        } catch (e) { toast(e.message); }
      } }, "Save");
      view.append(
        h("h2", {}, "ListenBrainz"),
        h("p", { class: "muted" }, "Your plays in Hearth are submitted to ListenBrainz with your token (listenbrainz.org → Settings → User token). Only plays that count (at least 30 s, and half the track or 4 minutes) are sent."),
        store?.user
          ? h("div", { class: "row", style: { gap: "8px", display: "flex" } }, input, save)
          : h("p", { class: "muted" }, "Without user accounts the admin sets one token in Settings → Plugins → ListenBrainz."),
        h("p", { class: "small muted" }, `Listens submitted so far: ${Number(sent) || 0}`),
      );
    },
  });
}
