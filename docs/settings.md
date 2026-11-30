# Settings

**Settings** is the last item in the sidebar. Its tabs depend on your role and on what Hearth
found: *Sonos* appears only with Sonos speakers, *App* only inside the Android app, *Users*
and *Change log* only for admins once accounts exist. Plugins can add tabs of their own (for
example *Milkdrop* or *Rotary knob*), and parts of Hearth switched off in *Plugins* take their
tabs with them. The tab you're on is part of the address, so links and
reloads keep it.

Settings that the server needs before it starts (folders, ports, kinds of devices) live in
`hearth.toml`; see [configuration](configuration.md).

| Tab | What's there | More |
|---|---|---|
| **Appearance** | Appearance profile, theme and variants, theme editor, import/export, icons, wave bar and wave themes, Now Playing colours and display, VU meters, cover size | [Appearance](appearance.md) |
| **Layout** | Presets, sidebar, phone bottom bar, player bar, zone control, album cards, track lists, Now Playing parts, start page | [Appearance](appearance.md#layout) |
| **Zones** | Names and icons of zones and groups; how announcements play in each zone | [Zones](zones.md#names-and-icons), [announcements](playback.md#announcements) |
| **Playback** | ReplayGain mode and preamp | [Playback](playback.md#replaygain) |
| **Alarms** | Alarms: time, days, speakers, what to play, volume, fade-in, test | [Playback](playback.md#alarms) |
| **Tags** | Tag categories and every tag: rename, colour, move, merge, delete | [Tags](tags.md) |
| **EQ presets** | Your own EQ curves | [EQ](eq.md#your-own-presets) |
| **Devices** | This server's sound cards and inputs; every bridge with its cards, inputs, screen, controls, update and power; network speakers; volume source, volume range and sync per speaker; the Snapcast server and its clients; physical media | [Speakers](speakers.md), [Bridges](bridges.md) |
| **Correction** | Per speaker: headroom, parametric EQ per channel, a convolution filter, speaker setup (crossover, levels, distances, polarity), the level test signal | [Correction and speaker setup](room-correction.md) |
| **This Browser** | Use this browser as a speaker, and its name | [Speakers](speakers.md#browsers) |
| **Sonos** | Stereo pairs | [Speakers](speakers.md#sonos) |
| **Streaming** | TIDAL credentials, the Spotify account login, the Discogs token, the AcoustID key and silence settings | [Streaming](streaming-and-radio.md) |
| **Home Assistant** | (Admins) The address and token of your Home Assistant, a connection test, and which of its players become Hearth speakers | [Home Assistant](home-assistant.md#home-assistants-players-as-hearth-speakers) |
| **Import** | Music folder and naming pattern for imports, recording limits, CD ripping | [Recording and ripping](recording-and-ripping.md#settings--import) |
| **App** | (In the Android app) the phone as a speaker, sharing its audio, calibration, update check, the server address | [Android app](android.md) |
| **Account** | Your colour, password, PIN, where you're logged in, API tokens | [Users](users.md#settings--account-everyone) |
| **Users** | Guests, people, permissions, zone limits, device tokens, linked apps (such as Home Assistant) | [Users](users.md#settings--users-admins) |
| **Change log** | (Admins) What admins changed, with undo where possible | [Users](users.md#change-log) |
| **About** | Which Hearth this is (version, bridge protocol, plugin API), the setup wizard. (Admins) **Updates:** whether a newer version is out, its notes and how to update this install, the bridge builds taken from the release, the daily check on or off | [Releases](releases.md#update-notice) |
| **Plugins** | (Admins) Installed plugins: switch on and approve, settings, who may use them, upload, remove. **Built into Hearth:** switch off parts of Hearth you don't use (party mode, alarms, reports, radio, streaming services, recording, speaker kinds, the VU meter, …); their tabs below disappear while they're off | [Plugins](plugins.md#built-into-hearth) |

![Settings → Playback](images/settings-playback.png)

## Who may change what

With accounts, most tabs need the *settings* permission (admins by default). Appearance and
Layout need *appearance*, Alarms needs *alarms*, Tags needs *metadata*. *This Browser*,
*Account* and *App* are open to everyone. See [users](users.md).
