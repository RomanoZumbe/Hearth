// UI test "mediagui" (listening plan phase 1b): physical media in the web app. The Inputs view's
// medium chip and menu (default, the input's media, your own media), choosing one when an input
// with several media is played, the chip in the player bar and Now Playing (changed from there),
// and the medium in the History view with its filter. This server's input with a tone (silent
// virtual output).
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 8000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const zone = (await call("GET", "/zones"))[0];
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await go("#/inputs"); await sleep(900);
const row = () => $('li[data-input="local"]');
const chip = () => row()?.querySelector(".input-medium");
check("each input has a medium chip ('Medium' until one is set)", !!chip() && /Medium/.test(text(chip())));

// your own medium
chip().click();
const pop = () => $(".popover.medium-pop");
check("the chip opens the input's media: default, the media it has, your own", await until(() => !!pop()) && !!pop().querySelector('select[aria-label="Default medium"]') && pop().querySelectorAll(".medium-allowed input").length === 9);
[...pop().querySelectorAll("button")].find((b) => text(b).includes("Your own media")).click();
const om = () => $(".modal.own-media");
await until(() => !!om());
om().querySelector('input[aria-label="Name"]').value = "Lathe cut";
om().querySelector('.medium-icons [data-icon="reel"]').click();
[...om().querySelectorAll("button")].find((b) => text(b) === "Add").click();
check("your own medium added (name and icon)", await until(async () => (await call("GET", "/media")).media.some((m) => m.name === "Lathe cut" && m.icon === "reel")) && await until(() => /Lathe cut/.test(text(om()))));
om().querySelector(".modal-x").click(); await sleep(300);

// the input's media: vinyl and cassette, vinyl by default
await go("#/albums"); await go("#/inputs"); await sleep(800);
chip().click(); await until(() => !!pop());
pop().querySelector('.medium-allowed input[data-medium="vinyl"]').click();
check("ticking vinyl: it's the input's medium and its default", await until(async () => { const m = await call("GET", "/media"); return m.inputs.local?.allowed?.join() === "vinyl" && m.inputs.local.default === "vinyl"; }));
await until(() => /Vinyl/.test(text(chip() || { textContent: "" })));
chip().click(); await until(() => !!pop());
pop().querySelector('.medium-allowed input[data-medium="cassette"]').click();
check("…and cassette too", await until(async () => (await call("GET", "/media")).inputs.local?.allowed?.join() === "vinyl,cassette"));
check("the chip shows the default", await until(() => /Vinyl/.test(text(chip() || { textContent: "" }))));

// playing it: choose the medium
row().querySelector('button[title="Play"]').click();
check("playing an input with several media asks which", await until(() => pop()?.querySelectorAll(".medium-choice").length === 2) && /What's playing/.test(text(pop())));
pop().querySelector('.medium-choice[data-medium="cassette"]').click();
check("…cassette chosen: the zone plays it", await until(async () => (await call("GET", `/zones/${zone.id}`)).medium?.id === "cassette"));
check("the player bar shows the medium", await until(() => !!$(".player .medium-chip") && /Cassette/.test(text($(".player .medium-chip")))));
$(".player .medium-chip").click();
await until(() => pop()?.querySelectorAll(".medium-choice").length === 2);
pop().querySelector('.medium-choice[data-medium="vinyl"]').click();
check("…changed from the player bar: vinyl", await until(async () => (await call("GET", `/zones/${zone.id}`)).medium?.id === "vinyl") && await until(() => /Vinyl/.test(text($(".player .medium-chip")))));
await go("#/now"); await sleep(700);
check("Now Playing shows it too", await until(() => /Vinyl/.test(text($(".np-quality .np-medium") || { textContent: "" }))));

// History: the sessions with their medium, and the filter
await sleep(1500);
await call("POST", `/zones/${zone.id}/control`, { action: "stop" });
await go("#/history"); await sleep(900);
const rows = () => [...$$(".play-row")];
check("the History has the sessions: Cassette and Vinyl on the input", await until(() => rows().length === 2 && /Vinyl/.test(text(rows()[0])) && /Cassette/.test(text(rows()[1]))));
const mf = $('.plays-tools select[aria-label="Medium"]');
check("…a medium filter with every medium", !!mf && [...mf.options].some((o) => text(o) === "Lathe cut"));
mf.value = "cassette"; mf.dispatchEvent(new w.Event("change"));
check("…filtering: only the cassette session", await until(() => rows().length === 1 && /Cassette/.test(text(rows()[0]))));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
