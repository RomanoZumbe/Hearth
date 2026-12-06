# Settings

**Settings** is the last item in the sidebar. Its pages are in six groups: **You**,
**Speakers**, **Listening**, **Library**, **Home and add-ons** and **Household**. On a wide
screen they're listed on the left; on a phone you see the list first and each page opens on its
own, with a way back. **Find a setting** at the top finds a page by its name and by the
settings on it (try "replaygain", "naming pattern" or "stereo pair"); Enter opens the first.

Which pages you see depends on your role and on what Hearth found: *Sonos* appears only with
Sonos speakers, *Users and roles* and *Change log* only for admins once accounts exist. Plugins
can add pages of their own, or a section to one of these pages (Milkdrop's presets are part of
*Appearance*), and parts of Hearth switched off in *Plugins* take their pages with them. The
page you're on is part of the address, so links and reloads keep it; old addresses (from
before the groups) still lead to the right page.

Settings that the server needs before it starts (folders, ports, kinds of devices) live in
`hearth.toml`; see [configuration](configuration.md).

## You

| Page | What's there | More |
|---|---|---|
| **Account** | Your colour, password, PIN, where you're logged in, API tokens, notifications | [Users](users.md#settings--account-everyone) |
| **Appearance** | Appearance profile, theme and variants, theme editor, import/export, icons, wave bar and wave themes, Now Playing colours and display, VU meters, cover size; Milkdrop's presets (with the plugin on) | [Appearance](appearance.md) |
| **Layout** | Presets, sidebar, phone bottom bar, player bar, zone control, album cards, track lists, Now Playing parts, start page | [Appearance](appearance.md#layout) |
| **This device** | In a browser: use this browser as a speaker, and its name. In the Android app: the phone as a speaker, sharing its audio, calibration, update check, the server address | [Speakers](speakers.md#browsers), [Android app](android.md) |

## Speakers

| Page | What's there | More |
|---|---|---|
| **Speakers** | This server's sound cards and inputs; every bridge with its cards, inputs, screen, controls, update and power; network speakers; the Snapcast server and its clients; physical media. Each speaker's name opens **its page** (below) | [Speakers](speakers.md), [Bridges](bridges.md) |
| **Zones** | Names and icons of zones and groups; how announcements play in each zone | [Zones](zones.md#names-and-icons), [announcements](playback.md#announcements) |
| **Sonos** | Stereo pairs, and each pair's speaker levels | [Speakers](speakers.md#sonos) |
| **Room correction**, **Rotary knob** | The plugins' own pages, when they're on | [Correction](room-correction.md#measuring-and-correcting-the-room-correction-plugin), [Knob](knob.md) |

**A speaker's page** has everything about one speaker: shown or hidden, its name, buffer,
sync and volume range; its zone (name and icon, announcements, EQ); its correction and speaker
setup (headroom, parametric EQ per channel, a convolution filter, crossover, levels, distances,
polarity, the level test signal) with **Measure…** from the Room correction plugin; for a Sonos
stereo pair its speaker levels; inside the Android app its calibration. See
[correction and speaker setup](room-correction.md).

## Listening

| Page | What's there | More |
|---|---|---|
| **Playback** | ReplayGain mode and preamp; your own EQ presets | [Playback](playback.md#replaygain), [EQ](eq.md#your-own-presets) |
| **Alarms** | Alarms: time, days, speakers, what to play, volume, fade-in, test | [Playback](playback.md#alarms) |
| **Streaming and radio** | TIDAL credentials, the Spotify account login and its speakers | [Streaming](streaming-and-radio.md) |

## Library

| Page | What's there | More |
|---|---|---|
| **Music folders** | The folders Hearth reads, scanning, the sound analysis' progress | [Library](library.md) |
| **Tags and genres** | Tag categories and every tag: rename, colour, move, merge, delete | [Tags](tags.md) |
| **Metadata and recognition** | The Discogs token for the cover search; the AcoustID key and the silence settings for recognising line inputs | [Metadata](metadata.md#covers), [Inputs](inputs.md#acoustid) |
| **Recording and ripping** | Music folder and naming pattern for imports, recording limits, CD ripping | [Recording and ripping](recording-and-ripping.md#settings--recording-and-ripping) |

## Home and add-ons

| Page | What's there | More |
|---|---|---|
| **Home Assistant** | (Admins) The address and token of your Home Assistant, a connection test, and which of its players become Hearth speakers | [Home Assistant](home-assistant.md#home-assistants-players-as-hearth-speakers) |
| **Plugins** | (Admins) Installed plugins: switch on and approve, settings, who may use them, upload, remove. **Built into Hearth:** switch off parts of Hearth you don't use (party mode, alarms, reports, radio, streaming services, recording, speaker kinds, the VU meter, …); their pages disappear while they're off | [Plugins](plugins.md#built-into-hearth) |
| **AI tools** | The MCP plugin's page, when it's on | [AI tools](ai-mcp.md) |

## Household

| Page | What's there | More |
|---|---|---|
| **Users and roles** | Guests, people, permissions, zone limits, device tokens, linked apps (such as Home Assistant) | [Users](users.md#settings--users-and-roles-admins) |
| **Change log** | (Admins) What admins changed, with undo where possible | [Users](users.md#change-log) |
| **About and updates** | Which Hearth this is (version, bridge protocol, plugin API), the setup wizard. (Admins) **Updates:** whether a newer version is out, its notes and how to update this install, the bridge builds taken from the release, the daily check on or off | [Releases](releases.md#update-notice) |

![Settings → Playback](images/settings-playback.png)

## Who may change what

With accounts, most pages need the *settings* permission (admins by default). Appearance and
Layout need *appearance*, Alarms needs *alarms*, Tags and genres needs *metadata*. *This
device* and *Account* are open to everyone. See [users](users.md).
