// AI tools (MCP), the web part: a tab in Settings that shows the MCP address and connects an
// AI tool. "Connect" makes a personal API token for you (shown once) and the config for the
// chosen tool. Everything an AI tool does runs as you: your permissions and zone limits apply.
const CLIENTS = [
  ["claude-code", "Claude Code"],
  ["claude-desktop", "Claude Desktop"],
  ["home-assistant", "Home Assistant (Assist)"],
  ["other", "Another MCP client"],
];

function snippet(client, url, token) {
  const auth = token ? `Bearer ${token}` : "";
  switch (client) {
    case "claude-code":
      return `claude mcp add --transport http hearth ${url}${token ? ` \\\n  --header "Authorization: ${auth}"` : ""}`;
    case "claude-desktop":
      // Claude Desktop starts local (stdio) servers; Hearth's binary proxies to the address
      return JSON.stringify({
        mcpServers: {
          hearth: {
            command: "/opt/hearth/hearth",
            args: ["mcp-stdio", "--url", url, ...(token ? ["--token-file", "/path/to/hearth-token.txt"] : [])],
          },
        },
      }, null, 2) + (token ? `\n\n# save the token in /path/to/hearth-token.txt (only you should read it):\n${token}` : "");
    case "home-assistant":
      return `Settings → Speakers & services → Add integration → "Model Context Protocol"\nServer URL: ${url}${token ? `?key=${token}\n\n(Home Assistant's MCP client can't send headers; the token rides in the address, so keep it to your home network.)` : ""}\n\nThen pick an AI conversation agent for Assist and let it use the Hearth tools.`;
    default:
      return `MCP Streamable HTTP endpoint: ${url}${token ? `\nHeader: Authorization: ${auth}` : ""}`;
  }
}

export function activate(hearth) {
  const { h, toast } = hearth.ui;
  hearth.settings.tab({
    title: "AI tools",
    group: "home",
    async render(view) {
      const url = `${location.origin}/api/plugins/mcp/r/mcp`;
      let client = "claude-code";
      const out = h("pre", { class: "mcp-snippet small", style: { whiteSpace: "pre-wrap", wordBreak: "break-all" } }, snippet(client, url, ""));
      const pick = h("select", { "aria-label": "AI tool", onchange: (e) => { client = e.target.value; out.textContent = snippet(client, url, ""); } },
        CLIENTS.map(([id, label]) => h("option", { value: id }, label)));
      const connect = h("button", {
        class: "btn small", "data-action": "mcp-connect",
        onclick: async (e) => {
          e.currentTarget.disabled = true;
          try {
            const label = `AI: ${CLIENTS.find(([id]) => id === client)[1]}`;
            const r = await hearth.api("/me/tokens", { method: "POST", body: { label } });
            out.textContent = snippet(client, url, r.token);
            toast("Token made: it's shown only now");
          } catch (err) {
            // a server without accounts needs no token
            out.textContent = snippet(client, url, "");
            toast(err.message);
          }
          e.currentTarget.disabled = false;
        },
      }, "Connect: make a token for me");
      view.replaceChildren(...[
        h("h2", {}, "AI tools (MCP)"),
        h("p", { class: "muted" }, "Let an AI tool of your choice use Hearth: play music, search, make playlists, and suggest library fixes or room correction changes that wait in Review until someone accepts them. Hearth itself calls no AI service; the tool decides which AI it uses and what it sends where."),
        h("p", { class: "small" }, "Address: ", h("code", { class: "mcp-url" }, url)),
        h("p", { class: "small muted" }, "Everything the tool does runs as the person whose token it uses, with their permissions and zone limits. Volume is capped (Settings → Plugins → AI tools)."),
        h("div", { class: "actions" }, pick, connect),
        out,
        h("p", { class: "small muted" }, "Tokens appear in Settings → Account, where you can remove them. More in the docs: docs/ai-mcp.md."),
      ].filter(Boolean));
    },
  });
}
