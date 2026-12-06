# AI tools (MCP)

Hearth can be used by an AI tool of your choice, such as Claude Desktop, Claude Code or Home
Assistant's Assist, through the [Model Context Protocol](https://modelcontextprotocol.io) (MCP).
You ask the tool, in your own words, to play something, make a playlist or tidy up artist
names, and it uses Hearth to do it.

Hearth itself calls no AI service and sends nothing anywhere. The AI runs in the tool you
connect; that tool decides which AI it uses and what it sends where.

This is the **AI tools (MCP)** plugin (`plugins/mcp`). It comes with Hearth and is off until
an admin switches it on in Settings → Plugins and approves what it asks for (see
[Plugins](plugins.md)).

## What an AI tool can do

| Group | Tools |
|---|---|
| Listening and control | `list_zones`, `now_playing`, `play` (a search, an album, a playlist or tracks; now, next or at the end), `control` (pause, resume, skip, seek, shuffle, repeat), `set_volume`, `group_zones`, `ungroup_zone`, `start_radio` (a radio like a track, an album or an artist; only while the Mixes plugin is on) |
| Library and search | `search` (Hearth's [search language](search.md)), `get_album`, `get_artist`, `library_stats`, `listening_report` (most played artists, albums, tracks or genres in a period), `for_you` |
| Playlists | `list_playlists`, `create_playlist` (from tracks or a search), `add_to_playlist` |
| Suggestions | `suggest_metadata_fixes`, `list_suggestions`, `get_room_correction`, `suggest_correction` |

**`start_radio`** uses the [Mixes plugin's radio](for-you.md#radio): it replaces the zone's
queue with tracks like the track, album or artist, and Mixes keeps adding more until something
else plays. When Mixes is off, not installed, or not allowed for the person, the tool isn't
offered. Like in the web app, only users and admins start a radio that keeps going; a
listener's tool is told to use `play` instead. In party mode the first tracks become a request.

It can also read three resources (the search language, a library summary and the zones) and
offers three ready prompts: **Make a playlist** for a mood or an occasion, **Tidy artist
names**, and **Explain a room measurement**.

**Suggestions never change anything by themselves.** Library fixes and room correction advice
land in **Review → Suggestions**, showing the values before and after. Someone who may edit
metadata accepts or rejects each one. Accepting is a normal edit: it's written to the files,
it shows in the change log under the person accepting, and it can be undone there (Settings →
Change log).

## Connecting an AI tool

Open **Settings → AI tools**. It shows Hearth's MCP address
(`http://<your-hearth>:9330/api/plugins/mcp/r/mcp`). Pick your tool and press **Connect: make a
token for me**: Hearth makes a personal API token (shown only once) and the setup for that tool.
Tokens are listed in Settings → Account, where you can remove one to cut the tool off.

On a server without accounts no token is needed.

### Claude Code

```sh
claude mcp add --transport http hearth http://hearth.local:9330/api/plugins/mcp/r/mcp \
  --header "Authorization: Bearer <token>"
```

### Claude Desktop

Claude Desktop starts local servers, so Hearth's own program acts as a small bridge
(`hearth mcp-stdio`). Save the token in a file only you can read, then add this to Claude
Desktop's config (Settings → Developer → Edit config):

```json
{
  "mcpServers": {
    "hearth": {
      "command": "/opt/hearth/hearth",
      "args": ["mcp-stdio", "--url", "http://hearth.local:9330/api/plugins/mcp/r/mcp",
               "--token-file", "/home/me/.config/hearth-token.txt"]
    }
  }
}
```

`command` is wherever the `hearth` program is on the computer running Claude Desktop (it's one
file; the release archives have it). Instead of `--token-file` you can set the `HEARTH_TOKEN`
environment variable.

### Home Assistant (Assist)

Add the **Model Context Protocol** integration (Settings → Speakers & services → Add
integration) with the address and `?key=<token>` on the end, since that integration can't send
headers. The token is then part of the address, so keep it to your home network. Then let your
AI conversation agent for Assist use the Hearth tools.

### Other MCP clients

Hearth speaks MCP's Streamable HTTP transport (protocol revision 2025-06-18; 2025-03-26 is also
accepted): POST one JSON-RPC message per request with `Authorization: Bearer <token>`. Answers
are plain JSON; there are no server-sent event streams, so `GET` answers 405. Without a token,
or with a wrong one, Hearth answers 401 with `WWW-Authenticate: Bearer`; a person whose role
may not use the plugin (Users → Permissions) gets 403.

## Who the AI acts as

Everything the tool does runs as **the person whose token it uses**. Their role, Users →
Permissions and zone limits apply exactly as in the web app: a listener's tool can't change the
queue, and a speaker limited to 30% stays there. Playlists it makes are that person's. The
activity feed and the change log show it as "Ann via Claude Desktop".

## Settings for admins

Settings → Plugins → AI tools (MCP):

- **Groups of tools**: listening and control, library and search, playlists, suggestions. A
  group switched off disappears from the tool's list.
- **Highest volume an AI tool may set** (60% by default): `set_volume` never goes above it,
  whatever the person's own limits allow.
- **Tool calls per person and minute** (60 by default).

Who may use the plugin at all is set in Users → Permissions, as for every plugin.

## Not (yet) offered

- Announcements: Hearth's announcements play an audio file and Hearth has no speech of its own.
- Deleting anything, changing settings, and editing metadata directly (only through Review).
