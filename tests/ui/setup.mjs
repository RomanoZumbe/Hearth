// UI test "setupgui" (release plan, phase 2): the first-run setup wizard on a fresh server with
// no config file. It opens by itself; steps: admin (kept open here), music (the folder browser
// picks the test music), name, the speakers found (nothing plays), phones & apps, done; the
// library fills; Settings → Music folders lists the folder; Settings → About and updates opens the setup again.
// argv[3]: the folder the browser may show (it holds the test libraries).
import "./lib.mjs";
import { realpathSync } from "node:fs";

const ROOTDIR = realpathSync(process.argv[3]);
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const step = () => $(".setup-body")?.dataset.step;
const next = async () => { $('.setup-nav [data-action="next"]').click(); await sleep(400); };

await import(fileUrl(`${WEB}/app.js`));
check("a fresh server opens the setup", await until(() => w.location.hash === "#/setup" && !!$(".setup-view")), w.location.hash);
check("…six steps, starting with the admin account", $$(".setup-steps li").length === 6 && step() === "admin", $$(".setup-steps li").map(text).join(","));
check("…which can be left out (Hearth stays open)", /keep Hearth open/.test(text($(".setup-body"))));
check("…the password hint says what the server asks for (6 characters)", /\b6 characters/.test($('[data-field="password"]').placeholder), $('[data-field="password"]').placeholder);
await next();
check("music: the folder browser starts at the allowed folder", step() === "music" && await until(() => !!$(`.folder-dir[data-path="${ROOTDIR}"]`)), $$(".folder-dir").map((b) => b.dataset.path).join(","));
check("…no folder yet", await until(() => !!$(".folders-none")));
$(`.folder-dir[data-path="${ROOTDIR}"]`).click();
check("…into it: the test libraries", await until(() => !!$(`.folder-dir[data-path="${ROOTDIR}/basic"]`)));
$(`.folder-dir[data-path="${ROOTDIR}/basic"]`).click();
check("…and one level further, with the way back", await until(() => text($(".folder-here")).includes(`${ROOTDIR}/basic`) && !!$('.folder-here [data-action="up"]')));
$('.folder-here [data-action="add-folder"]').click();
check("use this folder: listed as added here", await until(() => !!$(`.folder-row[data-path="${ROOTDIR}/basic"][data-source="added"]`)));
check("…the scan finds its tracks", await until(async () => (await api("/status")).library.tracks > 0, 10000));
await next();
check("name: the server's name", step() === "name" && $('[data-field="server-name"]').value === "Hearth");
$('[data-field="server-name"]').value = "Den";
$('[data-action="save-name"]').click();
check("…saved", await until(async () => (await api("/setup/state")).name === "Den"));
await next();
check("speakers: the ones found are listed (nothing plays)", step() === "speakers" && await until(() => $$(".setup-speakers [data-output]").length === 1));
await next();
check("phones & apps: where to open Hearth, the app, Home Assistant", step() === "phones" && /Android app/.test(text($(".setup-body"))) && /Home Assistant/.test(text($(".setup-body"))));
await next();
check("done: says the music is being read", step() === "done" && /tracks so far/.test(text($(".setup-body"))), text($(".setup-body")));
$('.setup-nav [data-action="finish"]').click();
check("start listening: the albums, and the setup is finished", await until(async () => w.location.hash === "#/albums" && (await api("/setup/state")).done === true));
check("the albums are there", await until(() => $$(".card").length > 0, 8000));

await go("#/settings/library"); await sleep(600);
check("Settings → Music folders: the folder, added here", !!$(`.folder-row[data-path="${ROOTDIR}/basic"]`) && /added here/.test(text($(`.folder-row[data-path="${ROOTDIR}/basic"]`))));
await go("#/settings/about"); await sleep(600);
check("Settings → About and updates: the version", /^\d+\.\d+\.\d+/.test(text($('.about-hearth [data-about="version"]'))), text($(".about-hearth")));
check("…updates: off in the config here (tests never ask GitHub), so the checkbox can't switch it on",
  await until(() => !!$('.about-hearth .updates [data-update="off"]')) && /switched off in the server's config/.test(text($(".about-hearth .updates"))) && $('.about-hearth .updates input[type="checkbox"]').disabled === true, text($(".about-hearth")));
$('[data-action="open-setup"]').click(); await sleep(600);
check("…opens the setup again, at the start", w.location.hash === "#/setup" && step() === "admin");
$('.setup-nav [data-action="skip"]').click();
check("skip setup closes it", await until(() => w.location.hash === "#/albums"));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
