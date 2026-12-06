// UI test "rippinggui" (ripping plan, phase 4): the CD drive in Review and on Inputs (no disc;
// ripping with progress, Cancel; done), the toasts, a ripped draft's AccurateRip chips and the
// choice between releases, Eject, Settings → Recording and ripping → Ripping. The drive, the disc and the
// online services are fakes (see tests/api/ripping.py).
import "./lib.mjs";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";

const [CD, STATUS, DISCIDS] = [process.env.RIP_CD, process.env.RIP_STATUS, process.env.RIP_DISCIDS];
const DRIVE = "fakesr0";
const call = async (path, { method = "GET", body } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 15000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return !!(await cond()); };

const wav = (pcm) => {
  const h = Buffer.alloc(44);
  h.write("RIFF", 0); h.writeUInt32LE(36 + pcm.length, 4); h.write("WAVEfmt ", 8); h.writeUInt32LE(16, 16); h.writeUInt16LE(1, 20); h.writeUInt16LE(2, 22);
  h.writeUInt32LE(44100, 24); h.writeUInt32LE(176400, 28); h.writeUInt16LE(4, 32); h.writeUInt16LE(16, 34); h.write("data", 36); h.writeUInt32LE(pcm.length, 40);
  return Buffer.concat([h, pcm]);
};
const tone = (f, sectors) => { const n = sectors * 588, b = Buffer.alloc(n * 4); for (let i = 0; i < n; i++) { const v = Math.round(Math.sin(2 * Math.PI * f * i / 44100) * 8000); b.writeInt16LE(v, i * 4); b.writeInt16LE(v, i * 4 + 2); } return b; };
const mbId = (lsns, leadout) => {
  let s = `01${lsns.length.toString(16).toUpperCase().padStart(2, "0")}${(leadout + 150).toString(16).toUpperCase().padStart(8, "0")}`;
  for (let i = 0; i < 99; i++) s += (i < lsns.length ? lsns[i] + 150 : 0).toString(16).toUpperCase().padStart(8, "0");
  return createHash("sha1").update(s).digest("base64").replace(/\+/g, ".").replace(/\//g, "_").replace(/=/g, "-");
};
function disc(secs, { speed = 40, releases } = {}) {
  const d = `${CD}/${DRIVE}`;
  mkdirSync(d, { recursive: true });
  const sectors = secs.map((s) => Math.round(s * 75));
  const lsns = sectors.map((_, i) => sectors.slice(0, i).reduce((a, b) => a + b, 0));
  const leadout = sectors.reduce((a, b) => a + b, 0);
  sectors.forEach((s, i) => writeFileSync(`${d}/${String(i + 1).padStart(2, "0")}.wav`, wav(tone(300 + 100 * i, s))));
  writeFileSync(`${d}/cdinfo.txt`, [`CD-ROM Track List (1 - ${lsns.length})`, "  #: MSF       LSN    Type   Green? Copy? Channels Premphasis?",
    ...lsns.map((o, i) => `${String(i + 1).padStart(3)}: 00:00:00  ${String(o).padStart(6, "0")} audio  false  no    2        no`), `170: 00:00:00  ${String(leadout).padStart(6, "0")} leadout`].join("\n") + "\n");
  writeFileSync(`${d}/speed`, String(speed));
  writeFileSync(`${d}/damaged`, "");
  const id = mbId(lsns, leadout);
  if (releases) writeFileSync(`${DISCIDS}/${id}.json`, JSON.stringify({ releases: releases(id) }));
}
const insert = () => writeFileSync(`${STATUS}/${DRIVE}.inserted`, "");
const takeOut = () => { if (existsSync(`${STATUS}/${DRIVE}.inserted`)) rmSync(`${STATUS}/${DRIVE}.inserted`); };

await call("/settings/ripping", { method: "PUT", body: { eject: false } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(900);
await go("#/review"); await sleep(700);
const card = () => $(`.rip-card[data-drive="${DRIVE}"]`);
check("Review: the CD drive, no disc", !!card() && /No disc/.test(text(card())) && !card().querySelector('[data-action="rip"]'), text(card()));

disc([4, 4], { speed: 2 });
insert();
check("a disc: a toast, ripping with progress (track 1 of 2), Cancel", await until(() => /Ripping the CD in CD drive fakesr0/.test(toastText())) && await until(() => /track [12] of 2/.test(text(card())) && !!card().querySelector(".rip-bar") && !!card().querySelector('[data-action="cancel-rip"]')), text(card()));
check("…the draft shows as ripping", await until(() => [...$$(".rv-card")].some((c) => /Ripping…/.test(text(c)))));
check("…done: a toast, and the card says it waits in Review", await until(() => /waiting in Review/.test(toastText()), 20000) && await until(() => /waiting in Review/.test(text(card()))), toastText());
const draft = (await call("/drafts")).json.drafts.find((d) => d.kind === "rip");
await go(`#/review/${draft.id}`); await sleep(700);
check("a ripped draft: each track's AccurateRip result", $$(".ar-chip").length === 2 && $$(".ar-chip").every((c) => /not in AccurateRip/.test(text(c))), $$(".ar-chip").map(text));
check("…and why it waits", /MusicBrainz doesn't know this disc/.test(text($(".view"))));
await call(`/drafts/${draft.id}`, { method: "DELETE" });
await go("#/inputs"); await sleep(600);
check("Inputs: the drive too, with Eject", !!card() && !!card().querySelector('[data-action="eject"]'));
card().querySelector('[data-action="eject"]').click();
check("Eject: the disc comes out", await until(() => !existsSync(`${STATUS}/${DRIVE}.inserted`) && /No disc/.test(text(card()) || "")), text(card()));

// several releases
const r = (id, title, artist, did, titles) => ({ id, title, date: "2020", country: "DE", "artist-credit": [{ name: artist, joinphrase: "" }], media: [{ position: 1, discs: [{ id: did }], tracks: titles.map((t, i) => ({ title: t, position: i + 1 })) }] });
disc([1, 1, 1], { releases: (did) => [r("rel-tones", "Tones LP", "Tone Band", did, ["a", "b", "c"]), r("rel-1", "First Light (Deluxe)", "Test Band", did, ["x", "y", "z"])] });
insert();
check("a disc several releases have: done", await until(async () => (await call("/rips")).json.drives[0].state === "done", 20000));
takeOut();
const d2 = (await call("/drafts")).json.drafts.find((d) => d.kind === "rip");
await go(`#/review/${d2.id}`); await sleep(700);
check("…Review asks which release it is", /Which release is it\?/.test(text($(".view"))) && $$('.rv-releases .me-mb-rel').length === 2);
$('.rv-releases .me-mb-rel[data-release="rel-tones"]').click();
check("…choosing one names the tracks", await until(async () => (await call(`/drafts/${d2.id}`)).json.tracks.map((t) => t.title).join() === "Song One,Song Two,Song Three")
  && await until(() => $$('.rv-tracks input[data-field="title"]').map((i) => i.value).join() === "Song One,Song Two,Song Three"));

// settings
await go("#/settings/import"); await sleep(800);
const box = $("#ripping-settings");
check("Settings → Recording and ripping → Ripping: the drive, review when unsure, not ejecting (as set), secure", !!box && box.querySelector(`input[data-drive="${DRIVE}"]`)?.checked && !!box.querySelector('.seg [data-value="unsure"].on') && !box.querySelector('[data-key="eject"]').checked && box.querySelector('[data-key="secure"]').checked);
box.querySelector('.seg [data-value="always"]').click();
check("…review always", await until(async () => (await call("/settings/ripping")).json.review === "always"));
const on = $(`#ripping-settings input[data-drive="${DRIVE}"]`);
on.checked = false; on.dispatchEvent(new w.Event("change", { bubbles: true }));
check("…ripping off for the drive", await until(async () => (await call("/settings/ripping")).json.off.includes(DRIVE)));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
