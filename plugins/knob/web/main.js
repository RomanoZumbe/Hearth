// Rotary knob (plugin API 1): the web part. A tab in Settings that lists the knobs the backend
// has found (firmware version, zone) and lets an admin update their firmware with the build the
// plugin carries. The backend does the work: the button only leaves a request in the plugin's
// shared storage ("flash_request"), which the backend picks up within two seconds and hands to
// the bridge. Progress shows below (and in Settings → Plugins).
export function activate(hearth) {
  const { h, toast } = hearth.ui;
  hearth.settings.tab({
    title: "Rotary knob",
    async render(view) {
      const store = hearth.storage;
      const paint = async () => {
        const status = (await store?.shared?.get("status").catch(() => null)) || {};
        const note = await store?.shared?.get("flash_note").catch(() => null);
        const serial = await hearth.api("/serial").catch(() => null);
        const flashes = serial?.flashes || [];
        const fw = status.firmware || {};
        const knobs = status.knobs || [];
        const update = (device) => h("button", {
          class: "btn small", "data-action": "flash", "data-device": device, disabled: !fw.available,
          onclick: async (e) => {
            if (!confirm(`Update the knob's firmware to ${fw.version}? It restarts afterwards.`)) return;
            e.currentTarget.disabled = true;
            try {
              await store.shared.set("flash_request", { device, at: Date.now() });
              toast("Firmware update requested");
            } catch (err) { toast(err.message); }
          },
        }, `Update to ${fw.version || "?"}`);
        view.replaceChildren(
          h("h2", {}, "Rotary knob"),
          h("p", { class: "muted" }, "Plug a CrowPanel 1.46\" knob into a Hearth bridge by USB. Turn it for the volume, press to pause, double-press for the next track, long-press for the menu (zone, favourites, playlists, radio, inputs)."),
          h("p", { class: "small muted" }, fw.available ? `This plugin carries firmware ${fw.version}.` : "This plugin carries no firmware build, so it can't update knobs (see docs/knob.md)."),
          knobs.length
            ? h("div", { class: "knob-list" }, knobs.map((k) => {
              const f = flashes.find((x) => x.device === k.device);
              return h("div", { class: "device-row knob-row", "data-device": k.device },
                h("div", { class: "grow" },
                  h("div", { style: { fontWeight: 600 } }, k.device),
                  h("div", { class: "small muted" }, `Firmware ${k.fw || "?"}${k.zone ? ` · controls ${k.zone}` : ""}${f ? ` · update: ${f.state}${f.total ? ` ${Math.round((f.done / f.total) * 100)} %` : ""}` : ""}`)),
                fw.available && k.fw !== fw.version ? update(k.device) : null);
            }))
            : h("p", { class: "muted knob-none" }, "No knob connected."),
          note ? h("p", { class: "small muted knob-note" }, String(note)) : null,
        );
      };
      await paint();
      const timer = setInterval(() => { if (view.isConnected) paint(); else clearInterval(timer); }, 3000);
    },
  });
}
