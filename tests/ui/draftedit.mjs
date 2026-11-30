// UI test "drafteditgui" (ripping and recording plan, phase 3): a recording's waveform with its
// parts in Review. With the keyboard (dragging is checked in a real browser, layoutshots): move
// a cut, move the playhead, split there, merge, delete a part, undo, trim silence, save; listen
// from the playhead and play in the zone (a virtual output).
import "./lib.mjs";

const call = async (path, { method = "GET", body } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const key = (el, k, shift = false) => el.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, shiftKey: shift, bubbles: true }));
w.HTMLMediaElement.prototype.play = function () { this.dispatchEvent(new w.Event("play")); return Promise.resolve(); };
w.HTMLMediaElement.prototype.pause = function () { this.dispatchEvent(new w.Event("pause")); };
const R = 44100;

const zone = (await call("/zones")).json.find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
const d = (await call("/drafts/test", { method: "POST", body: { session: true, tail: 1, album: "Edits", album_artist: "Cut Band",
  tracks: [{ title: "One", gap: 0.5, seconds: 2, freq: 440 }, { title: "Two", gap: 1, seconds: 2, freq: 660 }, { title: "Three", gap: 1, seconds: 2, freq: 880 }] } })).json;
const parts = async () => (await call(`/drafts/${d.id}`)).json.tracks.map((t) => [t.title, t.start_sample / R, t.end_sample / R]);
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await go(`#/review/${d.id}`); await sleep(1000);
const rec = () => $(".rv-rec");
const btn = (a) => $(`.rv-rec [data-action="${a}"]`);
check("a recording: its waveform with the three parts, labelled, and their cuts", !!rec() && (await until(() => $$(".rv-rec .rv-part").length === 3)) && $(".rv-peaks").getAttribute("d").length > 1000
  && $$(".rv-part-label").map(text).join("|") === "1 One|2 Two|3 Three" && $$(".rv-cut").length === 6, $$(".rv-cut").length);
check("…nothing to save yet", btn("save-cuts").disabled && btn("undo").disabled);

// move the end of part 1 by 0.5 s
const cut = (i, edge) => $(`.rv-cut[data-part="${i}"][data-edge="${edge}"]`);
for (let k = 0; k < 5; k++) key(cut(0, "end"), "ArrowRight");
check("a cut moves with the arrow keys (0.1 s a step); Save is offered", Math.abs(+cut(0, "end").getAttribute("aria-valuenow") - 3.0) < 0.001 && !btn("save-cuts").disabled, cut(0, "end").getAttribute("aria-valuenow"));
key(cut(0, "end"), "ArrowRight", true);
check("…a long step stops at the next part; then the two share one cut", Math.abs(+cut(0, "end").getAttribute("aria-valuenow") - 3.5) < 0.001 && !cut(1, "start"), cut(0, "end").getAttribute("aria-valuenow"));
btn("undo").click(); await sleep(50);
check("Undo: back as saved", Math.abs(+cut(0, "end").getAttribute("aria-valuenow") - 2.5) < 0.001 && btn("save-cuts").disabled);
for (let k = 0; k < 5; k++) key(cut(0, "end"), "ArrowRight");
btn("save-cuts").click();
check("Save cuts: part 1 now ends at 3.0 s", await until(async () => JSON.stringify((await parts())[0]) === JSON.stringify(["One", 0.5, 3]), 8000) && await until(() => btn("save-cuts").disabled), JSON.stringify(await parts()));

// the playhead, split, merge, delete
const svg = $(".rv-wave");
for (let k = 0; k < 4; k++) key(svg, "ArrowRight", true);
for (let k = 0; k < 2; k++) key(svg, "ArrowRight");
check("the playhead moves with the arrow keys: 4.2 s", Math.abs(+svg.getAttribute("aria-valuenow") - 4.2) < 0.001 && /0:04/.test(text($(".rv-head"))), svg.getAttribute("aria-valuenow"));
btn("split").click(); await sleep(50);
check("split at the playhead: four parts, the new one selected", $$(".rv-rec .rv-part").length === 4 && !!$('.rv-part.sel[data-part="2"]'));
btn("save-cuts").click();
check("…saved: Two ends at 4.2 s, a new part from there", await until(async () => (await parts()).length === 4, 8000) && JSON.stringify((await parts()).slice(1, 3)) === JSON.stringify([["Two", 3.5, 4.2], ["", 4.2, 5.5]]), JSON.stringify(await parts()));
check("…the track list follows", await until(() => $$(".rv-tracks tbody tr").length === 4));
// part 2 (Two) selected by moving the playhead back into it, merged with the next
for (let k = 0; k < 3; k++) key(svg, "ArrowLeft");
check("…merge with next is offered for the part under the playhead", !btn("merge").disabled && !!$('.rv-part.sel[data-part="1"]'));
btn("merge").click(); await sleep(50);
btn("delete-part").click(); await sleep(50);
check("merge, then delete that part: two left", $$(".rv-rec .rv-part").length === 2);
btn("save-cuts").click();
check("…saved: One and Three", await until(async () => (await parts()).map((p) => p[0]).join() === "One,Three", 8000), JSON.stringify(await parts()));

// trim: One (0.5..3.0) has 0.5 s of silence at its end
btn("trim").click();
check("trim silence: proposed for One, not saved yet", await until(() => /trimmed from 1 part/.test(text($(".rv-rec-status")))) && !btn("save-cuts").disabled && Math.abs(+cut(0, "end").getAttribute("aria-valuenow") - 2.7) < 0.02, cut(0, "end").getAttribute("aria-valuenow"));
btn("save-cuts").click();
check("…saved", await until(async () => Math.abs((await parts())[0][2] - 2.7) < 0.02, 8000), JSON.stringify(await parts()));

// listening
btn("listen").click(); await sleep(50);
check("Listen: the session's audio from the playhead", /\/api\/drafts\/\d+\/session\/audio$/.test($(".rv-session-audio").src) && /Pause/.test(text(btn("listen"))));
btn("listen").click();
btn("play-zone").click();
check("Play in the zone: the draft plays there", await until(async () => (await call(`/zones/${zone.id}`)).json.state === "playing") && (await call(`/zones/${zone.id}`)).json.queue[0]?.album === "Edits");
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" } });

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
