// UI test "linksgui" (Home Assistant plan, phase 1): Settings → Users and roles → Linked apps. An app asks
// for access: admins get a toast, the request shows with its code and a person to act as;
// Approve links it (the app's poll gets a token that works), Unlink ends it, Deny refuses.
import "./lib.mjs";

const jar = {};
const cookieHeader = () => Object.entries(jar).map(([k, v]) => `${k}=${v}`).join("; ");
globalThis.fetch = async (url, init = {}) => {
  const headers = { ...(init.headers || {}) };
  if (cookieHeader()) headers.cookie = cookieHeader();
  const r = await nativeFetch(new URL(url, BASE), { ...init, headers });
  for (const sc of r.headers.getSetCookie?.() || []) {
    const [k, v] = sc.split(";")[0].split("=");
    if (v && !/Max-Age=0/.test(sc)) jar[k] = v; else delete jar[k];
  }
  return r;
};
const call = async (path, { method = "GET", body, cookie, token } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}), ...(token ? { authorization: `Bearer ${token}` } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
// logged in before the app starts, and its live connection carries the login (events below)
await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Admin", password: "admin-pass-1" }) });
const NativeWS = Object.getPrototypeOf(globalThis.WebSocket);
const wsBase = BASE.replace(/^http/, "ws");
globalThis.WebSocket = w.WebSocket = class extends NativeWS { constructor(u) { super(u.replace(/^wss?:\/\/[^/]+/, wsBase), { headers: { cookie: cookieHeader() } }); } };
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);

// an app asks while the admin is elsewhere: a toast
await go("#/albums"); await sleep(400);
const ask = (await call("/links", { method: "POST", body: { app: "Home Assistant", name: "Living room HA" } })).json;
check("an admin elsewhere hears about the request", await until(() => /Home Assistant asks to be linked/.test(toastText())), toastText());

await go("#/settings/users"); await sleep(900);
const req = () => $(`.linked-apps .link-request[data-link="${ask.id}"]`);
check("Linked apps: the request, its code, a person to act as", await until(() => !!req()) && new RegExp(ask.code).test(text(req())) && /Living room HA/.test(text(req())), text($(".linked-apps")));
const sel = req().querySelector('select[data-field="user"]');
const uma = [...sel.options].find((o) => /Uma/.test(o.textContent));
sel.value = uma.value;
req().querySelector('[data-action="approve-link"]').click();
check("approved: listed as linked, acting as Uma", await until(() => !req() && /Acts as Uma/.test(text($(".linked-apps .linked-app")))), text($(".linked-apps")));
const poll = (await call(`/links/${ask.id}?poll=${ask.poll}`)).json;
check("…the app's token works", poll.state === "approved" && (await call("/me", { token: poll.token })).json.who.user?.name === "Uma", JSON.stringify(poll));

w.confirm = () => true;
$('.linked-apps [data-action="unlink"]').click();
check("unlinked: gone, the token stops working", await until(() => !$(".linked-apps .linked-app")) && (await call("/me", { token: poll.token })).json.who?.kind !== "user");

const ask2 = (await call("/links", { method: "POST", body: { app: "Home Assistant" } })).json;
check("a new request shows while the page is open", await until(() => !!$(`.linked-apps .link-request[data-link="${ask2.id}"]`)));
$(`.linked-apps .link-request[data-link="${ask2.id}"] [data-action="deny-link"]`).click();
check("denied: gone, the app is told", await until(() => !$(".linked-apps .link-request")) && (await call(`/links/${ask2.id}?poll=${ask2.poll}`)).json.state === "denied");
check("nothing left: a hint how to link", /No apps linked yet/.test(text($(".linked-apps"))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
