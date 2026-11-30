// UI test "analysisgui": waveform seek bar and analysis in the track details (run via tests/run.sh).
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
// wait for the background analysis
for (let i = 0; i < 120; i++) {
  const a = (await api("/status")).analysis;
  if (a && a.total > 0 && a.analysed === a.total) break;
  await sleep(500);
}
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const fl = (await api("/albums")).find((a) => a.title === "First Light");
await nativeFetch(BASE + `/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: fl.id, mode: "replace" }) });
await sleep(2500);
check("seek bar shows the waveform", $(".seek-wrap").classList.contains("has-wf") && !!$(".seek-wrap canvas.seek-wf"));
const key = (k) => w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true }));
const wave = () => JSON.parse(w.localStorage.getItem("hearth.wave") || "{}");
key("w"); await sleep(600);
check("W switches the player bar to the live wave", wave().bar?.source === "live" && $(".seek-wrap").classList.contains("has-scope") && $(".seek-wrap").classList.contains("has-wf"), JSON.stringify(wave()));
key("w"); await sleep(600);
check("then to the plain slider", wave().bar?.source === "plain" && !$(".seek-wrap").classList.contains("has-wf"));
check("…Now Playing keeps its own", (wave().now?.source || "waveform") === "waveform");
await go("#/settings/appearance"); await sleep(800);
const segBtns = [...$$('.seg.wave-source[data-place="bar"] button')];
check("appearance: wave bar choice per place", segBtns.map(text).join("|") === "Waveform|Live wave|Plain" && segBtns[2].classList.contains("on") && $$(".seg.wave-source").length === 2, segBtns.map(text).join("|"));
segBtns[0].click(); await sleep(600);
check("back to the waveform", wave().bar?.source === "waveform" && $(".seek-wrap").classList.contains("has-wf") && !$(".seek-wrap").classList.contains("has-scope"));

const t = (await api(`/albums/${fl.id}`)).tracks[0];
await go(`#/album/${fl.id}`); await sleep(800);
$$('tr[data-track] button[title="Track details"]')[0].click(); await sleep(800);
const sections = [...$$(".modal .section-title")].map(text);
check("track details: Analysis section", sections.includes("Analysis"), sections.join(","));
const modalText = text($(".modal"));
check("loudness and peak shown", /Loudness-?\d+\.\dLUFS/.test(modalText.replace(/\s+/g, "")) && modalText.includes("true peak"), modalText.slice(0, 400));
check("measured gain explained", modalText.includes("Measured gain"));
await control2("stop");

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
