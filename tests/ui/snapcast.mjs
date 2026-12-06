// UI test "snapcastgui": Settings → Speakers, the Snapcast section (group sync plan, phase 1).
// Server state and port, connected clients as speakers (address and version), switching the
// server off and on, a port that is taken. A minimal client (Hello and Time) is written here.
import "./lib.mjs";
import net from "node:net";

w.confirm = () => true;
const PORT = +(process.env.HEARTH_SNAP_PORT || 11705);
const EP = +(process.env.HEARTH_EP_PORT || 19361);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !(await cond()); t += 50) await sleep(50); return cond(); };

/** A Snapcast client that says Hello and asks for the time now and then. */
function client(id, host) {
  const sock = net.connect(PORT, "127.0.0.1");
  const msg = (type, payload) => {
    const h = Buffer.alloc(26);
    h.writeUInt16LE(type, 0);
    h.writeUInt32LE(payload.length, 22);
    return Buffer.concat([h, payload]);
  };
  const json = (v) => { const b = Buffer.from(JSON.stringify(v)); const l = Buffer.alloc(4); l.writeUInt32LE(b.length); return Buffer.concat([l, b]); };
  sock.on("connect", () => sock.write(msg(5, json({ ID: id, HostName: host, ClientName: "Snapclient", Version: "0.0-gui", Instance: 1, MAC: id, OS: "test", Arch: "x86_64", SnapStreamProtocolVersion: 2 }))));
  sock.on("error", () => {});
  sock.on("data", () => {});
  const t = setInterval(() => { if (!sock.destroyed) sock.write(msg(4, Buffer.alloc(8))); }, 1000);
  return { close() { clearInterval(t); sock.destroy(); } };
}

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
await go("#/settings/devices"); await sleep(800);
const section = () => $(".snapcast-settings");
const serverRow = () => section()?.querySelector('[data-snapcast="server"]');
check("Snapcast section in Settings → Speakers", !!section() && text(section()).includes("Snapcast clients"));
check("…server row: running on its port, no clients", await until(() => text(serverRow()).includes(`Running on port ${PORT}`) && text(serverRow()).includes("0 clients")), text(serverRow()));
check("…port field and switch", section().querySelector('input[aria-label="Snapcast port"]').value === String(PORT) && section().querySelector('input[aria-label="Snapcast server"]').checked);
// the announcement stays off in tests (a real client on the network must never find a test server)
const ann = () => section().querySelector('input[aria-label="Announce on the network"]');
check("…announce switch, off here", ann() && !ann().checked && !text(serverRow()).includes("announced"));
const codec = () => section().querySelector('select[aria-label="Snapcast audio format"]');
check("…audio format: FLAC by default", codec()?.value === "flac");
codec().value = "pcm"; codec().dispatchEvent(new w.Event("change"));
check("switch to 16-bit PCM: saved, server keeps running", await until(async () => (await api("/settings/snapcast")).codec === "pcm" && codec()?.value === "pcm") && (await api("/settings/snapcast")).running);
codec().value = "flac"; codec().dispatchEvent(new w.Event("change"));
check("…and back to FLAC", await until(async () => (await api("/settings/snapcast")).codec === "flac"));

const c1 = client("aa:bb:cc:dd:ee:01", "living-room-pi");
const row = () => section()?.querySelector('[data-output="snap:aa:bb:cc:dd:ee:01"]');
check("a client appears as a speaker", await until(() => row() && text(row()).includes("living-room-pi"), 6000), text(section()));
// the page draws its cached status first and the fresh one a moment later
check("…with its address and version", await until(() => text(row()).includes("127.0.0.1") && text(row()).includes("Snapclient 0.0-gui")), text(row()));
check("…counted on the server row", await until(() => text(serverRow()).includes("1 client connected")), text(serverRow()));
check("…and listed as a zone", (await api("/zones")).some((z) => z.outputs.some((o) => o.id === "snap:aa:bb:cc:dd:ee:01" && o.kind === "snapcast")));
check("not repeated under the other device groups", $$('[data-output="snap:aa:bb:cc:dd:ee:01"]').length === 1);

// off
const sw = () => section().querySelector('input[aria-label="Snapcast server"]');
sw().checked = false; sw().dispatchEvent(new w.Event("change"));
check("switched off: shown as off", await until(() => text(serverRow()) .includes("Off") && serverRow().closest(".device-row").classList.contains("off")), text(serverRow()));
check("…the client is gone", await until(async () => !(await api("/outputs")).some((o) => o.kind === "snapcast") && !row(), 5000));
check("…saved on the server", (await api("/settings/snapcast")).enabled === false);
c1.close();

// a port that is taken
const port = () => section().querySelector('input[aria-label="Snapcast port"]');
sw().checked = true;
port().value = String(EP); port().dispatchEvent(new w.Event("change"));
check("taken port: the error is shown", await until(() => text(serverRow()).includes("Not running") && text(serverRow()).includes(String(EP))), text(serverRow()));
port().value = String(PORT); port().dispatchEvent(new w.Event("change"));
check("back on its port", await until(() => text(serverRow()).includes(`Running on port ${PORT}`)), text(serverRow()));
const c2 = client("aa:bb:cc:dd:ee:02", "office-pi");
check("clients connect again", await until(() => section()?.querySelector('[data-output="snap:aa:bb:cc:dd:ee:02"]'), 6000));
c2.close();
check("disconnected client disappears", await until(() => !section()?.querySelector('[data-output="snap:aa:bb:cc:dd:ee:02"]'), 6000));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
