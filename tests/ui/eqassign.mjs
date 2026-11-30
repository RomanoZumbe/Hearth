// UI test "eqassigngui" (metadata plan phase 6): "EQ for this album / track" on a speaker.
// The album page's EQ button and chips, a track row's EQ button and mark, the window (speaker,
// your presets / built-in / the speaker's own curve, add or replace, change, remove), and the EQ
// chip in the player bar, Now Playing and the zone panel while the album plays (silently, on a
// virtual output).
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label || b.title === label);
const m = () => $(".modal.eq-assign");
const btnLike = (label) => [...$$("button")].find((b) => text(b).trim() === label);

const outs = await call("GET", "/outputs");
const [o1, o2] = outs;
const zones = await call("GET", "/zones");
const z1 = zones.find((z) => z.outputs.some((o) => o.id === o1.id));
w.localStorage.setItem("hearth.zone", z1.id);
const album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
await call("POST", "/eq/presets", { name: "My room", eq: { enabled: true, preamp_db: -2, auto_preamp: false, bands: [{ kind: "peak", freq: 200, gain_db: -3, q: 1, enabled: true }] } });
await go(`#/album/${album.id}`); await sleep(900);

check("the album page has an EQ button, no chips yet", !!$(".album-eq-btn") && !$(".eq-assign-chips"));
$(".album-eq-btn").click();
check("…it opens 'EQ for this album'", await until(() => !!m()?.querySelector(".ea-form")) && text(m().querySelector("h2")) === "EQ for this album" && /No EQ for this album yet/.test(text(m())));
const [spk, pick] = m().querySelectorAll(".ea-form select");
check("…speakers to choose from; your presets, the built-in ones and the speaker's own EQ as curves", spk.options.length === outs.length &&
  [...pick.querySelectorAll('optgroup[label="Your presets"] option')].map((o) => text(o)).join() === "My room" && pick.querySelectorAll('optgroup[label="Built-in"] option').length === 7 && !!pick.querySelector('option[value="speaker"]'));
check("…a picture of the chosen curve", await until(() => !!m().querySelector(".ea-preview svg.eq-mini")));
spk.value = o1.id;
pick.value = "b:Warm"; pick.dispatchEvent(new w.Event("change"));
m().querySelector('input[value="replace"]').click();
btn(m(), "Set EQ").click();
check("Set EQ: stored for that speaker, 'replace'", await until(async () => { const l = await call("GET", `/eq/assignments?album_id=${album.id}`); return l.length === 1 && l[0].output_id === o1.id && l[0].label === "Warm" && l[0].mode === "replace"; }));
check("…the album page shows 'EQ on <speaker>: Warm'", await until(() => text($(".eq-assign-chips .eq-item-chip") || { textContent: "" }) === `EQ on ${o1.name}: Warm`));

// a preset on the other speaker, then change and remove
$(".album-eq-btn").click();
await until(() => !!m()?.querySelector(".ea-form"));
const [spk2, pick2] = m().querySelectorAll(".ea-form select");
spk2.value = o2.id; pick2.value = [...pick2.options].find((o) => text(o) === "My room").value; pick2.dispatchEvent(new w.Event("change"));
btn(m(), "Set EQ").click();
check("a preset on the second speaker (added)", await until(async () => (await call("GET", `/eq/assignments?album_id=${album.id}`)).some((a) => a.output_id === o2.id && a.preset_id && a.mode === "add")));
check("…two chips now", await until(() => $$(".eq-assign-chips .eq-item-chip").length === 2));
$(".eq-assign-chips .eq-item-chip").click();
check("a chip opens the window with both listed", await until(() => m()?.querySelectorAll(".ea-row").length === 2));
const row2 = [...m().querySelectorAll(".ea-row")].find((r) => r.dataset.output === o2.id);
btn(row2, "Remove").click();
check("…Remove takes one away", await until(async () => (await call("GET", `/eq/assignments?album_id=${album.id}`)).length === 1));
w.document.querySelector(".modal .modal-x")?.click(); await sleep(200);

// a track's own EQ
await go(`#/album/${album.id}`); await sleep(800);
const rows = () => [...$$("table.tracks tr[data-track]")];
const t1 = +rows()[0].dataset.track;
rows()[0].querySelector('button[title="EQ for this track…"]').click();
check("track rows: 'EQ for this track…' opens the window for the track", await until(() => text(m()?.querySelector("h2") || { textContent: "" }) === "EQ for this track"));
const [s3, p3] = m().querySelectorAll(".ea-form select");
s3.value = o1.id; p3.value = "b:Bright"; p3.dispatchEvent(new w.Event("change"));
btn(m(), "Set EQ").click();
check("…the row gets an EQ mark", await until(() => !!rows()[0]?.querySelector(".eq-mark")));

// playing: the player bar, Now Playing and the zone panel show what applies
await call("POST", `/zones/${z1.id}/queue`, { album_id: album.id, mode: "replace" });
check("while the first track plays: the player bar shows its own EQ (Bright)", await until(() => text($(".player .eq-item-chip") || { textContent: "" }).includes("Bright"), 6000), text($(".player") || { textContent: "" }).slice(0, 200));
await call("POST", `/zones/${z1.id}/control`, { action: "next" });
check("…the next track: the album's (Warm)", await until(() => text($(".player .eq-item-chip") || { textContent: "" }).includes("Warm"), 6000));
await go("#/now"); await sleep(800);
check("Now Playing shows the chip too", await until(() => text($(".np-eq .eq-item-chip") || { textContent: "" }).includes("Warm")));
$(".np-eq .eq-item-chip").click();
check("…it opens the album's EQ window", await until(() => text(m()?.querySelector("h2") || { textContent: "" }) === "EQ for this album"));
w.document.querySelector(".modal .modal-x")?.click(); await sleep(200);

// another client removes it: the chip goes
await call("DELETE", `/eq/assignments?album_id=${album.id}&output_id=${encodeURIComponent(o1.id)}`);
check("removed elsewhere: the chips go away at once", await until(() => !$(".np-eq .eq-item-chip") && !$(".player .eq-item-chip")));
await call("POST", `/zones/${z1.id}/control`, { action: "stop" });

// the Equalizer page edits the playing album's / track's EQ directly (no preset needed)
await call("POST", `/zones/${z1.id}/queue`, { album_id: album.id, mode: "replace" });
await until(async () => (await call("GET", `/zones/${z1.id}`)).now_playing?.album_id === album.id);
await go(`#/eq/${encodeURIComponent(o1.id)}`); await sleep(900);
const tgt = (t) => $(`.eq-target[data-target="${t}"]`);
check("Equalizer: choose what to change — Speaker, This album, This track (with names)", !!tgt("speaker") && tgt("speaker").classList.contains("active") && text(tgt("album")).includes("First Light") && !tgt("album").disabled);
tgt("album").click();
check("…'This album': the album is the target, nothing stored yet, the power button hidden", await until(() => tgt("album")?.classList.contains("active") && /No EQ for this album/.test(text($(".eq-target-info")))) && $(".eq-power").hidden);
[...$$(".eq-builtin")].find((b) => b.dataset.builtin === "Late night").click();
check("…changing the curve saves it for the album on this speaker (own curve, added)", await until(async () => { const l = await call("GET", `/eq/assignments?album_id=${album.id}`); return l.some((a) => a.output_id === o1.id && a.label === "Own curve" && a.mode === "add" && a.eq.bands[0].gain_db === -6); }));
check("…the speaker's own EQ is untouched", !((await call("GET", `/outputs/${encodeURIComponent(o1.id)}/eq`)).eq?.bands?.[0]?.gain_db === -6));
check("…the page says it's this album's EQ and offers Remove", await until(() => /This album's EQ on/.test(text($(".eq-target-info"))) && !!btnLike("Remove this album's EQ") && /Saved for this album/.test(text($(".eq-status")))));
$('.eq-target-info input[value="replace"]').click();
check("…'Instead of the speaker's own EQ' saved", await until(async () => (await call("GET", `/eq/assignments?album_id=${album.id}`)).find((a) => a.output_id === o1.id)?.mode === "replace"));
check("…the player bar's chip shows it", await until(() => /Own curve/.test(text($(".player .eq-item-chip") || { textContent: "" }))));
tgt("track").click();
check("'This track': a separate EQ (none yet)", await until(() => tgt("track")?.classList.contains("active") && /No EQ for this track/.test(text($(".eq-target-info")))));
tgt("album").click();
await until(() => !!btnLike("Remove this album's EQ"));
btnLike("Remove this album's EQ").click();
check("Remove: the album's EQ on this speaker is gone", await until(async () => !(await call("GET", `/eq/assignments?album_id=${album.id}`)).some((a) => a.output_id === o1.id)));
tgt("speaker").click();
check("back to 'Speaker': editing the speaker's own EQ again (power button back)", await until(() => tgt("speaker")?.classList.contains("active") && !$(".eq-power").hidden && $(".eq-target-info").hidden));
await call("POST", `/zones/${z1.id}/control`, { action: "stop" });

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
