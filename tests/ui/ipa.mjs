// UI test "ipagui" (plan/freeipa-login.md): the login page with FreeIPA and single sign-on. jsdom
// can't do HTTP Negotiate, so the test's fetch plays the browser: while "this computer has a
// ticket", requests to /api/login/sso carry Hearth's fake Kerberos ticket. Checks: no ticket →
// the form with "Log in with this computer's account"; a ticket → logged in by itself; logging
// out pauses it (the form shows, the button logs in); a FreeIPA password on the form; Settings →
// Account and Users and roles for linked people. jsdom can't reload: the test asks the app what
// a reload would show (window.hearthMe).
import "./lib.mjs";
import { writeFileSync } from "node:fs";

writeFileSync(process.env.HEARTH_LDAP_FAKE, JSON.stringify({ users: {
  romano: { password: "ipa-romano", groups: ["hearth-users", "hearth-admins"] },
  anna: { password: "ipa-anna", groups: ["hearth-users"] },
} }));

let ticket = null; // the principal of this computer's Kerberos ticket
const jar = {};
const cookieHeader = () => Object.entries(jar).map(([k, v]) => `${k}=${v}`).join("; ");
globalThis.fetch = async (url, init = {}) => {
  const headers = { ...(init.headers || {}) };
  if (cookieHeader()) headers.cookie = cookieHeader();
  const u = new URL(url, BASE);
  if (u.pathname === "/api/login/sso" && ticket) headers.authorization = `Negotiate ${Buffer.from(`FAKE-GSS:${ticket}`).toString("base64")}`;
  const r = await nativeFetch(u, { ...init, headers });
  for (const sc of r.headers.getSetCookie?.() || []) {
    const [k, v] = sc.split(";")[0].split("=");
    if (v && !/Max-Age=0/.test(sc)) jar[k] = v; else delete jar[k];
  }
  return r;
};
const call = async (path, { method = "GET", body, cookie } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const submit = (form) => form.dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
const typeIn = (input, v) => { input.value = v; input.dispatchEvent(new w.Event("input", { bubbles: true })); };
// a new tab: the "tried once" mark goes (jsdom's storage, and Node's own where it has one)
const newTab = () => { for (const st of [w.sessionStorage, globalThis.sessionStorage]) { try { st?.clear(); } catch { /* none */ } } };
const reload = async () => { w.document.querySelector(".login-screen")?.remove(); await w.hearthMe(); await sleep(400); };
const tabs = () => $$(".tabs a").map((a) => text(a));

// Hearth with a local admin Romano (linked at his first FreeIPA login); guests off
const setup = await call("/setup", { method: "POST", body: { name: "Romano", password: "local-romano" } });
await call("/settings/access", { method: "PUT", body: { guests: false }, cookie: setup.cookie });

await import(`${WEB}/app.js`);
await sleep(1200);

// ---- no ticket: the form, with the single sign-on button
check("no ticket: the login page", !!$(".login-screen"));
check("…asks for the FreeIPA name and password", /FreeIPA name and password/.test(text($(".login-card"))), text($(".login-card")));
const ssoBtn = () => $('.login-card [data-action="sso"]');
check("…offers this computer's account", !!ssoBtn() && text(ssoBtn()) === "Log in with this computer's account");
ssoBtn().click(); await sleep(500);
check("…which says why it didn't work", /didn't log you in/.test(text($(".login-card .login-err"))), text($(".login-card .login-err")));

// ---- a ticket: logged in by itself
ticket = "romano@HOME.LAN";
newTab();
await reload();
check("a ticket: logged in without the form (session cookie)", !!jar.hearth_session);
await reload();
check("…as Romano, his existing account", !$(".login-screen") && text($("#user-btn .ub-name")) === "Romano" && (await call("/me", { cookie: cookieHeader() })).json.who.user.ipa === "romano");

// ---- Settings for linked people
await go("#/settings/account"); await sleep(400);
check("Settings → Account: the password is FreeIPA's", /Change your password in FreeIPA/.test(text($(".ipa-password"))) && !$(".change-password"));
await go("#/settings/users"); await sleep(800);
check("Users and roles: the FreeIPA box", $(".ipa-info") && !$(".ipa-info").hidden && /hearth-users/.test(text($(".ipa-info"))) && /Single sign-on is on/.test(text($(".ipa-info"))), text($(".ipa-info")));
const row = $$(".people-list [data-user]").find((r) => /Romano/.test(text(r)));
check("…Romano marked FreeIPA, without a password button", !!row?.querySelector(".ipa-badge") && !row.querySelector('[data-action="password"]'));
check("Account and Users tabs", tabs().includes("Account") && tabs().includes("Users and roles"), tabs().join());

// ---- logging out pauses single sign-on here
await fetch("/api/logout", { method: "POST" });
check("logging out pauses it on this browser", jar.hearth_sso === "off" && !jar.hearth_session, JSON.stringify(jar));
newTab();
await reload();
check("…a reload shows the form although the ticket is there", !!$(".login-screen") && !jar.hearth_session);
ssoBtn().click(); await sleep(600);
check("…the button logs in, and lifts the pause", !!jar.hearth_session && !jar.hearth_sso, JSON.stringify(jar));
await reload();
check("…as Romano", text($("#user-btn .ub-name")) === "Romano");

// ---- the form with a FreeIPA password (a phone, a computer outside the domain)
await fetch("/api/logout", { method: "POST" });
ticket = null;
newTab();
await reload();
const card = $(".login-card");
typeIn(card.querySelector('input[name="username"]'), "anna"); typeIn(card.querySelector('input[name="password"]'), "ipa-anna");
submit(card); await sleep(800);
check("Anna logs in on the form with her FreeIPA password", !!jar.hearth_session);
await reload();
check("…a new account, a user", text($("#user-btn .ub-name")) === "anna" && (await call("/me", { cookie: cookieHeader() })).json.who.user.role === "user");

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
