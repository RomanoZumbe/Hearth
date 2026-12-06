// Rotary knob (plugin API 1): the web part. A tab in Settings that lists the knobs the backend
// has found (firmware version, zone) and lets an admin update their firmware with the build the
// plugin carries. The button calls the plugin's own route (POST …/r/flash), which Hearth lets
// only admins reach; the backend hands the image to the bridge. Progress shows below (and in
// Settings → Plugins).
//
// Kiosk mode (knob plan, phase 5): on a bridge's screen, the knob plugged into that bridge can
// drive the web UI ("Drive the screen" in the knob's menu). The backend sends what the knob
// does as messages; here they move the app's focus ring (hearth.ui.focus): turn = next or
// previous item, press = open it, long press = back, double press = leave.
export function activate(hearth) {
  const { h, toast } = hearth.ui;
  const kiosk = hearth.kiosk;
  if (kiosk?.bridge) {
    hearth.messages.on((m) => {
      if (!m || m.kind !== "kiosk" || m.bridge !== kiosk.bridge) return; // another bridge's knob
      const f = hearth.ui.focus;
      switch (m.op) {
        case "start":
          f.start();
          toast("The knob drives this screen: turn to move, press to open, long-press to go back, double-press to stop");
          break;
        case "stop":
          f.stop();
          break;
        case "move":
          if (!f.active()) f.start();
          f.move(m.steps || 0);
          break;
        case "activate":
          if (!f.active()) f.start();
          // the page may change: keep the ring on what is there next
          if (f.activate()) setTimeout(() => f.active() && f.move(0), 400);
          break;
        case "back":
          if (!f.active()) f.start();
          f.back();
          setTimeout(() => f.active() && f.move(0), 400);
          break;
        default:
          break;
      }
    });
  }
  hearth.settings.tab({
    title: "Rotary knob",
    group: "speakers",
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
              const r = await hearth.backend("flash", { method: "POST", body: { device } });
              toast(r?.note || "Firmware update started");
            } catch (err) { toast(err.message); e.currentTarget && (e.currentTarget.disabled = false); }
          },
        }, `Update to ${fw.version || "?"}`);
        view.replaceChildren(...[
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
        ].filter(Boolean)); // (replaceChildren would print a null as the text "null")
      };
      await paint();
      const timer = setInterval(() => { if (view.isConnected) paint(); else clearInterval(timer); }, 3000);
    },
  });
}
