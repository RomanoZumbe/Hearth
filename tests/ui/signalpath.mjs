// UI test "signalpathgui": quality indicator in the player bar, signal path popover with
// live updates, Now Playing chip (run via tests/run.sh).
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const post = (p, b, m = "POST") => nativeFetch(BASE + "/api" + p, { method: m, headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const fl = (await api("/albums")).find((a) => a.title === "First Light");
await post(`/zones/${zone.id}/queue`, { album_id: fl.id, mode: "replace" });
await sleep(2500);

const fmt = $(".player .fmt") || $(".fmt");
check("quality indicator in the player bar", fmt.classList.contains("sp-lossless") && text(fmt).includes("Lossless") && !!fmt.querySelector(".sp-dot"), `${fmt.className} ${text(fmt)}`);
fmt.click(); await sleep(300);
const pop = () => $(".popover.sp-pop");
check("popover opens", !!pop() && text(pop().querySelector(".sp-title")) === "Signal path");
check("overall badge", text(pop().querySelector(".sp-badge")) === "Lossless");
const labels = () => [...pop().querySelectorAll(".sp-label")].map(text);
check("chain: source, the speaker's buffer, then output", labels().join("|") === "FLAC|Buffer|Virtual Output 1", labels().join("|"));
check("legend", [...pop().querySelectorAll(".sp-legend > span")].map(text).join(",") === "Lossless,Enhanced,High quality,Low quality,information");

// live update while open: EQ → Enhanced
await post(`/outputs/null-1/eq`, { enabled: true, preamp_db: 0, auto_preamp: false, bands: [{ kind: "peak", freq: 1000, gain_db: 3, q: 1 }] }, "PUT");
await sleep(2000);
check("popover updates live", !!pop() && text(pop().querySelector(".sp-badge")) === "Enhanced" && labels().includes("EQ · 1 band"), pop() && labels().join("|"));
check("indicator follows", fmt.classList.contains("sp-enhanced"));
await nativeFetch(BASE + "/api/outputs/null-1/eq", { method: "DELETE", headers: authHeaders });

// a +24 dB preamp
await post(`/outputs/null-1/eq`, { enabled: true, preamp_db: 24, auto_preamp: false, bands: [] }, "PUT");
await sleep(2500);
// the peak limiter catches it (playback fine-tuning plan, phase 3): its step instead of clipping
check("peak limiter step in the popover, no clipping", labels().includes("Peak limiter") && !pop()?.querySelector(".sp-clipping"), pop() && labels().join("|"));
await nativeFetch(BASE + "/api/outputs/null-1/eq", { method: "DELETE", headers: authHeaders });
w.document.querySelector(".backdrop")?.click(); await sleep(200);

// Now Playing chip opens the same view
await go("#/now"); await sleep(1500);
const chip = $(".np-chip.sp");
check("Now Playing quality chip", !!chip && text(chip).includes("Lossless"), chip && text(chip));
chip?.click(); await sleep(300);
check("chip opens the signal path", !!pop() && labels()[0] === "FLAC");

await control2("stop"); await sleep(1500);
check("stopped: popover says nothing is playing", !!pop() && text(pop()).includes("Nothing is playing"));
check("indicator cleared", text(fmt) === "");

// sync fine-tuning from Settings → Speakers (phase 4)
await go("#/settings/devices"); await sleep(800);
const devRow = () => [...$$(".device-row")].find((r) => text(r).includes("Virtual Output 1"));
const syncBtn = [...devRow().querySelectorAll("button")].find((b) => text(b) === "Sync");
check("Sync button on the device", !!syncBtn);
syncBtn.click(); await sleep(300);
check("sync popover", !!$(".popover.sync-pop") && text($(".popover .sync-val")) === "0 ms");
[...$$(".popover .sync-steps button")].find((b) => text(b) === "+10").click(); await sleep(900);
let o1 = (await api("/outputs")).find((o) => o.id === "null-1");
check("applied live (+10 ms)", o1.sync_offset_ms === 10 && text($(".popover .sync-val")) === "+10 ms", o1.sync_offset_ms);
w.document.querySelector(".backdrop")?.click(); await sleep(700);
check("device row shows the offset", text(devRow()).includes("sync +10 ms"), text(devRow()));
[...devRow().querySelectorAll("button")].find((b) => text(b) === "+10 ms").click(); await sleep(300);
[...$$(".popover .sync-steps button")].find((b) => text(b) === "Reset").click(); await sleep(900);
o1 = (await api("/outputs")).find((o) => o.id === "null-1");
check("reset", o1.sync_offset_ms === 0, o1.sync_offset_ms);
w.document.querySelector(".backdrop")?.click();

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
