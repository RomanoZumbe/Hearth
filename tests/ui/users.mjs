// UI test "usersgui" (multi-user phase 1): creating the first admin in Settings → Users and roles, the
// person in the top bar and their menu, adding people, roles, passwords, device tokens, guests,
// Settings → Account (colour, logins, API tokens), switching person with a PIN, logging out, the
// login page (wrong and right password, "Continue as guest"). jsdom can't reload: after a login
// the test asks the app what a reload would show (window.hearthMe).
import "./lib.mjs";

// a cookie jar, as a browser would have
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
const call = async (path, { method = "GET", body, cookie } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (root, label) => [...(root?.querySelectorAll("button") || [])].find((b) => text(b) === label);
const submit = (form) => form.dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
const typeIn = (input, v) => { input.value = v; input.dispatchEvent(new w.Event("input", { bubbles: true })); };
const reload = async () => { w.document.querySelector(".login-screen")?.remove(); await w.hearthMe(); await sleep(300); };
const tabs = () => $$(".tabs a").map((a) => text(a));
w.confirm = () => true;

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);

// ---- before any user: open; Settings → Users and roles offers to create the admin
check("open server: no person in the top bar", $("#user-btn").hidden === true);
await go("#/settings/users"); await sleep(300);
check("Settings has Users and roles (no Account tab yet)", tabs().includes("Users and roles") && !tabs().includes("Account"), tabs().join());
check("…which offers to create the first admin", /Create an admin account/.test(text($(".users-settings"))) && !!$(".users-settings form"));
const sf = $(".users-settings form");
const [sName, sPw, sPw2, sPin] = sf.querySelectorAll("input");
typeIn(sName, "Anna"); typeIn(sPw, "anna-pass-1"); typeIn(sPw2, "anna-pass-x");
submit(sf); await sleep(300);
check("the two passwords must match", /aren't the same/.test(text($(".users-settings .login-err"))));
typeIn(sPw2, "anna-pass-1"); typeIn(sPin, "1357");
submit(sf); await sleep(900);
const adminCookie = cookieHeader();
check("admin created, logged in (session cookie)", !!jar.hearth_session && (await call("/me", { cookie: adminCookie })).json.who.user.name === "Anna");
await reload();
check("the person in the top bar: avatar with initials and name", !$("#user-btn").hidden && text($("#user-btn .ub-name")) === "Anna" && text($("#user-btn .avatar")) === "A");
await go("#/settings/users"); await sleep(600);
check("Settings: Account and Users", tabs().includes("Account") && tabs().includes("Users and roles"), tabs().join());

// ---- Settings → Users and roles: guests, people, devices
check("guests can listen (on by default), the home network named", $(".users-settings input[type=checkbox]").checked && /Home network: .*192\.168\.0\.0\/16/.test(text($(".users-settings"))));
check("people: Anna (you)", await until(() => $$(".people-list [data-user]").length === 1 && /Anna \(you\)/.test(text($(".people-list")))));
const af = $(".add-person");
const [aName, aRole, aPw, aPin] = [af.querySelector("input"), af.querySelector("select"), ...af.querySelectorAll("input[type=password]")];
typeIn(aName, "Ben"); aRole.value = "user"; typeIn(aPw, "ben-pass-1"); typeIn(aPin, "2468");
submit(af); await sleep(800);
check("adding someone", await until(() => $$(".people-list [data-user]").length === 2) && /Ben/.test(text($(".people-list"))) && toastText() === "Ben added", toastText());
let ben = (await call("/users", { cookie: adminCookie })).json.find((u) => u.name === "Ben");
check("…with their role and PIN", ben.role === "user" && ben.has_pin);
const benRow = () => $(`.people-list [data-user="${ben.id}"]`);
const roleSel = benRow().querySelector("select");
roleSel.value = "listener"; roleSel.dispatchEvent(new w.Event("change", { bubbles: true })); await sleep(700);
check("changing the role", (await call("/users", { cookie: adminCookie })).json.find((u) => u.id === ben.id).role === "listener" && toastText() === "Ben is now a listener", toastText());
benRow().querySelector('[data-action="password"]').click(); await sleep(100);
const pwIn = benRow().querySelector(".person-edit input");
check("a new password, inline", !benRow().querySelector(".person-edit").hidden && pwIn.type === "password");
typeIn(pwIn, "ben-pass-2"); btn(benRow().querySelector(".person-edit"), "Save").click(); await sleep(900);
check("…saved: Ben logs in with it", (await call("/login", { method: "POST", body: { name: "Ben", password: "ben-pass-2" } })).status === 200);
check("the self row can't be disabled or deleted", !$(`.people-list [data-user="1"] [data-action="disable"]`) && !$(`.people-list [data-user="1"] [data-action="delete"]`));
const dForm = $(".add-device");
typeIn(dForm.querySelector("input"), "Kitchen Pi"); submit(dForm); await sleep(800);
const token = text($(".users-settings .token-box code"));
check("a device token, shown once with a copy button", /^[0-9a-f]{64}$/.test(token) && !!btn($(".token-box"), "Copy") && /shown only now/.test(text($(".token-box"))), token);
check("…it works as a device", (await (await nativeFetch(`${BASE}/api/me`, { headers: { authorization: `Bearer ${token}` } })).json()).who?.label === "Kitchen Pi");
check("…listed", await until(() => /Kitchen Pi/.test(text($(".devices-list")))));
btn($(".devices-list [data-device]"), "Revoke").click(); await sleep(800);
check("…revoked", (await nativeFetch(`${BASE}/api/zones`, { headers: { authorization: `Bearer ${token}` } })).status !== 200 || (await call("/devices", { cookie: adminCookie })).json.length === 0);

// ---- Settings → Account
await go("#/settings/account"); await sleep(700);
check("Account: name and role", /Anna/.test(text($(".account-settings"))) && /admin/.test(text($(".account-settings .um-role"))));
$$(".color-chip")[1].click(); await sleep(700);
check("picking a colour: saved, and the avatar takes it", (await call("/me", { cookie: adminCookie })).json.who.user.color === "#3987e5" && $("#user-btn .avatar").style.background !== "");
await sleep(300);
check("where you're logged in: this browser marked", await until(() => /this browser/.test(text($(".sessions-list")))));
const nt = $(".new-token");
typeIn(nt.querySelector("input"), "Home Assistant"); submit(nt); await sleep(800);
const apiTok = text($(".account-settings .token-box code"));
check("an API token for scripts", /^[0-9a-f]{64}$/.test(apiTok) && (await (await nativeFetch(`${BASE}/api/me`, { headers: { authorization: `Bearer ${apiTok}` } })).json()).who.session === "api");
check("…listed among the logins", await until(() => /Home Assistant/.test(text($(".sessions-list")))));

// ---- the menu: switch person with a PIN
$("#user-btn").click(); await sleep(300);
const items = $$(".popover.user-menu [data-action]").map((b) => b.dataset.action);
check("the menu: account, switch person, log out", items.join() === "account,switch,logout", items.join());
$('.popover.user-menu [data-action="switch"]').click(); await sleep(300);
const pinPeople = () => $$(".pin-person").map((b) => text(b.querySelector(".small"))).join();
check("switching: the PIN page with the people who have one", await until(() => !!$(".login-screen") && pinPeople() === "Anna,Ben" && !!$(".login-close")), `${!!$(".login-screen")} ${pinPeople()} ${text($(".login-card")).slice(0, 120)}`);
$(`.pin-person[data-user="${ben.id}"]`).click(); await sleep(100);
const pinIn = $(".pin-input");
typeIn(pinIn, "0000"); submit($(".login-card")); await sleep(1100);
check("a wrong PIN says so", /Wrong PIN\./.test(text($(".login-err"))), text($(".login-err")));
typeIn($(".pin-input"), "2468"); submit($(".login-card")); await sleep(900);
await reload();
check("switched to Ben", text($("#user-btn .ub-name")) === "Ben");
await go("#/settings/appearance"); await sleep(300);
check("Ben is a listener: Account, no Users and roles", tabs().includes("Account") && !tabs().includes("Users and roles"), tabs().join());
check("…and can't open the people list", (await call("/users", { cookie: cookieHeader() })).status === 403);

// ---- guests off, log out: the login page
await call("/settings/access", { method: "PUT", body: { guests: false }, cookie: adminCookie });
$("#user-btn").click(); await sleep(200);
$('.popover.user-menu [data-action="logout"]').click(); await sleep(600);
check("logged out: the session cookie is gone", !jar.hearth_session);
await reload();
check("guests off: the login page, no way around it", !!$(".login-screen") && !$(".login-close") && !$('.login-card [data-action="guest"]'));
check("…with password and PIN", $$(".login-card .seg button").map((b) => text(b)).join() === "Password,PIN");
const [lName, lPw] = $$(".login-card input");
typeIn(lName, "Anna"); typeIn(lPw, "nope-nope"); submit($(".login-card")); await sleep(1100);
check("a wrong password says so", /Wrong name or password\./.test(text($(".login-err"))), text($(".login-err")));
typeIn(lPw, "anna-pass-1"); submit($(".login-card")); await sleep(900);
check("the right one logs in", !!jar.hearth_session);
await reload();
check("…as Anna", text($("#user-btn .ub-name")) === "Anna" && !$(".login-screen"));

// ---- guests on: a guest sees "Guest" and can log in from the menu
await call("/settings/access", { method: "PUT", body: { guests: true }, cookie: adminCookie });
await call("/logout", { method: "POST", cookie: cookieHeader() });
delete jar.hearth_session;
await reload();
check("a guest: no login page, “Guest” in the top bar", !$(".login-screen") && text($("#user-btn .ub-name")) === "Guest");
$("#user-btn").click(); await sleep(200);
const gItems = $$(".popover.user-menu [data-action]").map((b) => b.dataset.action);
check("…the menu: switch in with PIN, log in", gItems.join() === "switch,login", gItems.join());
$('.popover.user-menu [data-action="login"]').click(); await sleep(300);
check("…the login page can be closed, or continue as guest", !!$(".login-close") && !!$('.login-card [data-action="guest"]'));
$('.login-card [data-action="guest"]').click(); await sleep(100);
check("…continuing as guest closes it", !$(".login-screen"));
await go("#/settings/appearance"); await sleep(300);
check("a guest has no Account or Users tab", !tabs().includes("Account") && !tabs().includes("Users and roles"), tabs().join());

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
