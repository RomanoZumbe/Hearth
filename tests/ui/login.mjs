// UI test "login": with an access key the client asks for it (run via tests/run.sh).
import "./lib.mjs";

// Record login answers (jsdom can't really reload the page).
const logins = [];
const realFetch = globalThis.fetch;
globalThis.fetch = async (url, init) => {
  const r = await realFetch(url, init);
  if (String(url).includes("/api/login")) logins.push(r.status);
  return r;
};
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
check("unlock screen shown", !!$(".login-screen") && text($(".login-card")).includes("access key"));
check("only one unlock screen", $$(".login-screen").length === 1);
const input = $(".login-card input[type=password]");
input.value = "wrong";
$(".login-card").dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
await sleep(1200);
check("wrong key rejected", text($(".login-card")).includes("isn't right") && logins[0] === 401);
input.value = process.env.HEARTH_TEST_KEY;
$(".login-card").dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
await sleep(600);
check("right key accepted", logins[1] === 204, JSON.stringify(logins));
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
