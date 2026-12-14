// Settings: Hearth's address, linking (an admin approves this browser in Hearth), its name, and
// where the page button shows.
"use strict";

const ext = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
let pollTimer = 0;

async function load() {
  const st = await ext.runtime.sendMessage({ type: "options-state" });
  $("server").value = st.server ? st.server.replace(/\/$/, "") : "";
  $("name").value = st.name;
  $("browser-note").textContent = st.browser === "Firefox"
    ? "Firefox can't capture a whole tab: it sends the page's video or audio player. Players that make their sound another way (some games, some music sites) stay silent."
    : "The toolbar button and the right-click menu send the whole tab; the button on a video sends just that player.";
  show(st);
  const s = await ext.storage.local.get(["pageButton", "blockedSites"]);
  $("page-button").checked = s.pageButton !== false;
  $("blocked").value = (s.blockedSites || []).join("\n");
}

function show(st) {
  $("pending").hidden = !st.pending;
  $("linked").hidden = !st.linked;
  $("link").textContent = st.linked ? "Link again" : "Link with Hearth";
  if (st.pending) {
    $("code").textContent = st.pending.code;
    startPolling();
  }
  if (st.linked) $("linked-text").textContent = st.open ? `Connected to ${st.server} (it has no logins).` : `Linked as ${st.user || "you"} with ${st.server}.`;
}

function startPolling() {
  clearInterval(pollTimer);
  pollTimer = setInterval(async () => {
    const r = await ext.runtime.sendMessage({ type: "link-poll" });
    if (r.state === "pending") return;
    clearInterval(pollTimer);
    $("link-state").textContent = r.state === "approved" ? "" : r.state === "denied" ? "Hearth said no." : r.state === "expired" ? "The request expired; try again." : "";
    $("link-state").className = "small warn";
    show(await ext.runtime.sendMessage({ type: "options-state" }));
  }, 2000);
}

$("link").onclick = async () => {
  $("link-state").textContent = "";
  const r = await ext.runtime.sendMessage({ type: "link", server: $("server").value, name: $("name").value });
  if (r?.error) {
    $("link-state").textContent = r.error;
    $("link-state").className = "small warn";
    return;
  }
  show(await ext.runtime.sendMessage({ type: "options-state" }));
};

$("unlink").onclick = async () => {
  await ext.runtime.sendMessage({ type: "unlink" });
  show(await ext.runtime.sendMessage({ type: "options-state" }));
};

$("name").onchange = () => ext.runtime.sendMessage({ type: "rename", name: $("name").value });
$("page-button").onchange = (e) => ext.storage.local.set({ pageButton: e.target.checked });
$("blocked").onchange = (e) => ext.storage.local.set({ blockedSites: e.target.value.split(/\s+/).map((x) => x.trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "")).filter(Boolean) });

load();
