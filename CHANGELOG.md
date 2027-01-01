# Changelog

All notable changes to Hearth. One version covers the server, the bridge, the web app, the
Android app and the Home Assistant integration (see [docs/releases.md](docs/releases.md)).
Each release starts with a short summary written by hand; the list below it comes from the
commit messages, grouped by area.
## [0.9.0-rc.23] – 2027-01-01

Access from away over https: when the access names the server (`hosts` of the pairing service), the
Android app uses `https://<that name>` after *Set up*, at home and away, and stays logged in. The
sound for the phone as a speaker keeps its own port. Music queued on the phone before the address
changed plays on instead of losing its login. An https address typed without a port no longer gets
`:9330`. An access from before keeps working as it is (see docs/android.md).

## [0.9.0-rc.22] – 2026-12-31

Access from away also works when the app was set up with the name of a reverse proxy: after *Set
up* the app changes to the server's IP address, which the access reaches, and stays logged in. The
screen says so when an address doesn't work away from home. `/api/status` names the plain HTTP
port (`http_port`).

## [0.9.0-rc.21] – 2026-12-31

The Android app can get its own WireGuard access by itself: when the server names a pairing
service of the home network (`away_service`), Settings → This device → Access from away offers
*Set up*. Log in once in the browser, compare the number and allow it; no configuration to make,
scan or paste. *Remove* gives the access back. Importing a FRITZ!Box or other configuration works
as before (see docs/android.md).

While away, the app asks before music starts in a room at home, also over mobile data or another
VPN app. New plugin Parallax (off by default): Now Playing as a window into 3D space that follows
your head.

## [0.9.0-rc.20] – 2026-12-18

The Android app reaches Hearth from away through its own WireGuard connection (Settings → This
device → Access from away, or the "Can't reach Hearth" page): import a FRITZ!Box (or any
wg-quick) configuration by QR code, file or paste; the app goes direct at home and through the
tunnel on mobile data or other Wi-Fi, switches mid-playback without stopping, and keeps
read-ahead, the cache, offline downloads and kept plays working through it. Only the app's own
traffic uses the tunnel (no VPN permission); the configuration stays sealed on the phone. Each
app needs its own connection in the FRITZ!Box (see docs/android.md).

## [0.9.0-rc.19] – 2026-12-18

Haven can hand the sound of a film to a Hearth zone: Haven links itself as an app (approve it in
Settings → Users and roles → Linked apps), plays the sound on the chosen speakers and keeps the
picture in step. Such sound never counts as a play and stays out of the history and the activity
log (`history: false` on `POST /api/zones/{id}/url`); zone states carry `position_at_ms` for the
sync.

## [0.9.0-rc.18] – 2026-12-18

People can log in with their FreeIPA account: members of the FreeIPA group `hearth-users` may
log in, members of `hearth-admins` are admins. An account is made at the first login; an
existing account with the same name is linked and keeps its history, playlists and settings.
Hearth keeps no password for them. On computers of the domain, the browser logs in by itself
with the Kerberos ticket (single sign-on); the login form stays for phones and other computers.
Local accounts keep working, also while FreeIPA can't be reached.

### People
- FreeIPA login (LDAPS, groups hearth-users/hearth-admins, accounts linked by name) and single sign-on with Kerberos (HTTP Negotiate)

## [0.9.0-rc.17] – 2026-12-17

Stopping a tab in Hearth no longer starts the song that played in the zone before: the zone
stops, and its queue waits for Play. Moving a tab to another zone stops the old one the same way.

### Inputs and capture
- Browser extension: Stop stops the zone instead of going on with the queue (75956e9)

## [0.9.0-rc.16] – 2026-12-17

Playing a Spotify track after a long break no longer fails with "Device not found". Spotify
forgets an idle Hearth device without telling it; Hearth now connects the device again and
starts the track once more, a few seconds later than usual.

### Spotify
- Connect a device again when Spotify says "Device not found" (7b47982)

## [0.9.0-rc.15] – 2026-12-16

The browser extension no longer stutters now and then while a video plays. It takes the
sound on the browser's audio thread (an AudioWorklet), so a busy page only delays it a moment.
rc.14's attempt to blank stale blocks also muted good ones on small hiccups.

### Inputs and capture
- Browser extension: the tap runs as an AudioWorklet; no more stale, torn or blanked blocks (259ef94)

## [0.9.0-rc.14] – 2026-12-16

Playing YouTube in a zone from the button on the video no longer stutters for minutes after
the next video loads: you hear a brief gap and the music goes on. A live input that comes up
short is filled with silence at once instead of being stretched one frame at a time.

A tab playing in Hearth shows the Hearth flame as its icon. On that tab, the toolbar button
pauses and goes on. The right-click menu shows the zone, moves the tab to another one without
starting over, and has Pause and Stop. On Firefox that menu is on the tab itself.

### Inputs and capture
- Browser extension: a busy page's held-back sound no longer stutters the zone for minutes (71ba7a4)
- Browser extension: flame tab icon, toolbar button pauses the playing tab, zone switch in the right-click menu (1b457cd)

## [0.9.0-rc.13] – 2026-12-15

An album you have and also saved on Spotify shows once in Albums, as your own copy; its page
switches between the versions (Source: Mine · Spotify), and your choice is remembered.

### Library and history
- One album from several sources shows once, your own copy first; its page switches the source (8ed2ca2)

## [0.9.0-rc.12] – 2026-12-15

The Spotify track that plays is marked in colour on album, playlist and search pages, like your
own tracks.

### Streaming and Spotify
- The playing Spotify track is marked on album, playlist and search pages, like a library track (e40d0d8)

## [0.9.0-rc.11] – 2026-12-14

A Spotify album played from Hearth goes on to the next track again after you group a speaker in
while it plays; and should Spotify's end report ever get lost, the zone moves on by itself 5 s
after the track's length.

### Streaming and Spotify
- Spotify in the queue: a regroup no longer loses track of the playing entry; overrun safety net (5fc3943)

## [0.9.0-rc.10] – 2026-12-14

No more dropouts with Spotify and other live sources on Sonos: they arrive as they happen, so
Hearth couldn't send them ahead like files, and the speaker played right at the edge. Network
speakers now get a head start of up to 4 s, which their buffer holds; live sources start that
much later there.

### Speakers and sync
- Live sources on network speakers: a head start of silence, so Wi-Fi hiccups don't drop out (484d1c6)

## [0.9.0-rc.9] – 2026-12-14

Spotify tracks are handled like your own: on every Spotify page and in search each row has
the heart, Add to playlist, Track details, Play next, Add to queue and a check box. Hearth's
playlists and favourites take Spotify tracks next to your own, and saving a queue keeps them.

### Streaming and Spotify
- Spotify tracks like your own: heart, playlists, details, selection, on every Spotify page (bf974b5)

## [0.9.0-rc.8] – 2026-12-14

Two new ways to get music in. The **browser extension** for Chromium and Firefox plays a tab's
sound (YouTube and other sites) in a zone you pick. **Spotify in your library:** your saved
albums, followed artists, playlists and Liked Songs show up next to your own music, marked, with
a source filter (All · Mine · Spotify) on every library page and in search, and Spotify music
now plays through Hearth's own queue, mixed with your tracks (Play, Play next, Add to queue).
Live inputs no longer replace the queue: what they interrupt carries on where it was.

### Library and history
- Live inputs keep the queue: they play now and the interrupted track resumes where it was (e432634)

### Streaming and Spotify
- Spotify: permissions for the library, and Check access (Spotify library plan, phase 0) (9ccec5c)
- Spotify: playlist tracks through /items (the old path is refused since 2026); Check access tries saving (a5b37b2)
- Spotify library in Hearth: saved albums, followed artists and playlists, with a source filter (881b250)
- Spotify in Hearth's queue: play, play next and add Spotify music, mixed with your own (93a45ed)

### Other
- Browser extension: play a tab's sound (YouTube and other sites) in a zone (c9d24bd)

### Plans
- Spotify library plan: phase 0 results; the library mirrors Spotify read-only for now (284922e)

## [0.9.0-rc.7] – 2026-12-13

The first published release candidate since rc.1: it also contains rc.2 to rc.6 below (phones
playing on their own and offline, Settings in groups, Spotify Connect devices in daily use,
sound card buffers on busy Raspberry Pis, everyone's own Spotify history, the recording
editor's markers, the MCP and Mixes plugins). New in rc.7: cutting a recording needs room only
for its tracks; a cut that fails anyway keeps the recording whole and leaves nothing
half-made, and **Cut again** in Review cuts it the same way once there is room.

### Library and history
- Recordings: cutting needs room for the parts only; a failed cut leaves nothing half-made; Cut again (89b1bfb)

## [0.9.0-rc.6] – 2026-12-12

Spotify plays show up in the history again for whoever they belong to: with accounts, plays
of live inputs had no person (and no zone), so "Me" and the zone filter left them out. Choose
whose they are under Settings → Streaming and radio → Spotify → Spotify plays count for.

### Library and history
- History: Spotify plays count for a person, input plays keep their zone (8f3111b)

## [0.9.0-rc.5] – 2026-12-12

The recording editor gets a selected marker with correction buttons: each step is heard at
once (a start's first second, an end's last second), and clicking the waveform moves what is
playing.

### Library and history
- Recording editor: a selected marker with correction buttons, heard at once (0339401)

### Docs
- Docs: keep a settings path on one line (check_settings_names) (15a0270)

## [0.9.0-rc.4] – 2026-12-12

Audio a live input loses before a zone reads it (Spotify on a Sonos had gaps that no counter
showed) now counts as dropouts and is logged. Spotify devices can be recorded when the owner
allows it in Settings → Streaming and radio → Spotify (off by default).

### Streaming and Spotify
- Live inputs: lost audio counts as dropouts; Spotify recording can be allowed (803e62e)

## [0.9.0-rc.3] – 2026-12-12

Fixes from the first days on the applicationserver. Sound cards get a 40 ms buffer of their
own, so a busy Raspberry Pi (a kiosk screen next to the bridge) no longer drops out, and such
dropouts are counted and explained. Spotify devices capture their sound in steady 20 ms
chunks instead of 2 s bursts that were partly lost. The Docker image keeps groups given with
group_add, and the docs explain how to build a Spotify-capable image yourself (Google Chrome
with Widevine may not be shipped in Hearth's image).

### Speakers and sync
- Sound cards: a 40 ms buffer of their own; dropouts in the card are counted (24c08f0)

### Streaming and Spotify
- Capture: parec with a 20 ms latency, so Spotify devices don't drop out (27bf0c8)

### Docs
- Docker: build your own Spotify image; entrypoint keeps group_add, HEARTH_UMASK (16d7480)

## [0.9.0-rc.2] – 2026-12-11

The second release candidate, made for the Android app's update. Phones play on their own: an
own player with read-ahead and music kept offline, "This phone" in the zone picker, and a
choice in Settings → This device between being a speaker zone and the own player. Settings come
in groups with a search and a page per speaker; Sonos stereo pairs get each side's level and
room correction. Themes can animate page changes (fade, sliding panels, rise, zoom).

### Room correction
- Room correction: match a Sonos stereo pair's sides by measuring (66d5870)

### People
- Permissions: a listener could add and remove physical media; the permissions matrix suite (aafd194)

### Bridges and the Pi image
- Bridge image: keeps its state in /data; the smoke test starts it (3a4039a)
- Bridge CD drives: found with cd-info 2.2, and shown when the tools are missing (689badf)

### Speakers and sync
- Sonos stereo pairs: each speaker's level, in Settings -> Sonos (c006bc6)

### Library and history
- Ripping: the server looks for missing cd-info/cd-paranoia again every 30 s (16ca4eb)
- Ripping: find cd-paranoia under Gentoo's name, libcdio-paranoia (35c5740)

### Web app and looks
- Website: the docs on GitHub Pages with a landing page (cfebf36)
- Website: the landing page's title doesn't repeat the name (516b365)
- Settings in groups with a search (settings plan, phase 1) (882d2ed)
- Settings: content where it belongs (settings plan, phase 2) (b85b73e)
- Settings: a page per speaker (settings plan, phase 3) (2b9cca7)
- Settings: plugins say where their settings go (settings plan, phase 4) (f8f2fe2)
- Settings: docs and texts name the new pages; a check keeps them right (settings plan, phase 5) (fab2350)

### Android app
- Android app: a drag on the player bar no longer moves the whole app out of view (f60dbdb)
- Android app: measuring with the phone's microphone, recorded by the app (b69d347)

### Other
- AI phase 1: plugin route headers, act_as_caller, cross-plugin reads, Review → Suggestions (a7db2ab)
- AI phases 2–3: the MCP plugin (plugins/mcp) (6605b8c)
- AI phase 4: hearth mcp-stdio, a stdio proxy for MCP clients that start local servers (852a8ce)
- AI phase 5: docs/ai-mcp.md, plugin docs, plan status and finalization checks (7b8db6c)
- AI tools: 401 with a Bearer challenge without a person's token; test fixes (4818b12)
- Automatic playlists phase 2: plugin rows on For you (d4e93d2)
- Automatic playlists phases 3-5: the Mixes plugin (ddc87e6)
- Automatic playlists phase 6: docs, and the plan and finalization checklist (bd23395)
- Mixes tests: listeners only after an admin allows them, sound features drive moods and tempo sort (3b92448)
- Mixes: radio keeps the best tracks under the artist rule, stops when its queue is replaced, finished short tracks aren't skips (5df7b28)
- AI tools: start_radio through the Mixes plugin's radio, as the person (938ff77)
- Releases: update notice, update steps per install type, bridge builds from the server's release (release plan phase 7) (7d6c153)
- Finalization phase 1: the acceptance checklist (plan/acceptance.md) (811ea8b)
- Finalization phase 3: API and config docs checked against the code in CI (fe4157e)
- tools/check_release.sh: a published release checked from the outside (f9e4ef5)
- The upgrade suite: a 0.9.0-rc.1 database opened by this server (44adb2e)
- tools/soak.sh: hours of busy silent playback watched for leaks and dropouts (22fff9a)
- End-to-end suites in a real browser; the zone button ran under the volume (3916e45)
- soak: make two EQ presets when the server has none (the built-ins live in the web app) (9636fc8)
- Finalization phase 2: the full run recorded in plan/acceptance.md; acoustid waits for the entry's end (de62748)
- Finalization phases 1-3: as-built notes, the soak's results (32dbddc)
- Soak: name why no zones were found; final 2-hour results in the notes (ea7f131)
- Phones: popovers open inside a pinch-zoomed screen; the page no longer scrolls (250e9b0)
- Radio Browser unreachable: 502 like MusicBrainz, not 400 (9aefb74)
- Player bar: the cover no longer flickers (ee7ce94)
- Server: a restart no longer hangs while a speaker streams (374e8ea)
- CI: plugin routes in the API docs; the server ends without a forced exit (388c78e)
- check_settings_names: Windows' own Settings → Apps is another program's (0a2112d)
- rustfmt: a renamed message's line (61b0fcb)
- Offline plan, phase 1: track files, resolving, plays from the phone (02cbf81)
- Offline plan, phases 2-3 and 5: the phone's own player, downloads, offline view (1ce4774)
- Offline plan, phase 4: Play on phone and Keep offline in the web app (45432a6)
- Offline plan, phase 6: plays from the phone, docs; read-ahead fix (cfe868f)
- Offline plan, follow-up: "This phone" in the zone picker; speaker or own player (47a69b9)
- Themes: page change animations ([motion] page and speed) (2b329d7)
- Version 0.9.0-rc.2 (the Android app built from it is already out) (549693c)

### Docs
- Docs: Docker and the release downloads first, building from source as an alternative (2e5eca5)
- Docs and website up to date; pages no longer print "null" (1ffaec7)

### Plans
- Plan: Hearth on Windows (platform layer, native server and bridge) (d941155)
## [0.9.0-rc.1] – 2026-11-29

### Plugins
- Plugins phase 1: extension points in the web app (99f5ce5)
- Plugins phase 2: plugin packages and Settings → Plugins (d9c06ce)
- Plugins phase 3: the live waveform feed and the Milkdrop plugin (2bd64ce)
- Milkdrop: the community preset packs come with it, on by default (be481b5)
- Plugins phase 4: plugin backends in WebAssembly (688f9a8)
- Plugins phase 5 (fast-tracked part): zone, library, cover, level and serial host functions (1ed1612)
- Plugins phases 5 and 6: synchronous hooks, plugin routes, plugin databases (95cb2ce)
- Plugins phase 7: Hearth's optional features as built-in plugins (f5d8cfa)
- Room correction plugin: scale the inverse filter without a second full convolution (1b1d986)
- Room correction plugin: analyses fit the plugin's 64 MB (fc7e6b5)
- Plugins: only admins change shared values, unless the manifest lets users (17eaa81)
- Plugins: track actions honour when(track) and get the row's track (cae57b0)
- Plugins: library.write does something now (7fecbd5)
- Plugins: library writes act for the household with an admin's rights (05b65e6)

### Room correction
- Room correction phase 1: the per-output correction chain with stage slots (6ca7139)
- Room correction phase 2: speaker setup stages (b3be9ee)
- Room correction phase 3: the convolution stage (362096b)
- Room correction part B, phase 4 (core): what a measuring plugin may ask of Hearth (3d44312)
- Room correction part B, phases 4, 6, 7: the Room correction plugin (WASM backend) (5c932be)
- Room correction part B, phase 5: the measuring wizard; tests (ee584bc)
- Room correction part B, phase 9: docs and plan (96527bb)

### People
- Multi-user phase 0: save the queue as a playlist (6644961)
- Multi-user phase 1: accounts and login; queue drag and drop; artist pictures (96ccbbe)
- Multi-user phase 2: permissions everywhere (d1bb173)
- Multi-user phase 3: collaborative queue and playlists (dd9808d)
- Multi-user phase 4: statistics per person and about the people (74fd11b)
- Multi-user phase 5: party mode and requests (4386377)
- Multi-user phase 6: per-user favourites, profiles and For you (2a531fc)
- Multi-user phase 7: zone permissions and limits (87d39d4)
- Multi-user phase 8: activity and avatars (8eaa072)
- Multi-user phase 9: per-user album and track EQ (d637b96)
- Multi-user phase 10: shared listening sessions (b899dbf)
- Multi-user phase 11: admin change log with undo (e32c5df)
- Multi-user: test fixes after the full run (590b3a9)
- Up next: only say so in a zone you share (a5d8380)
- Shared listening: starting playback or adding songs makes you a listener (c6bd134)
- Permissions test: announcements need the Control ability (e9b5507)
- Permissions test: listeners see the new About tab (the version; setup is for admins) (544b463)
- Change log: summaries name what changed (3518aec)
- Change log: a speaker is named as it was before the change (a rename named the new name twice) (c93aefd)

### Bridges and the Pi image
- Bridge phase 1: Cargo workspace with shared hearth-core crate (ee01479)
- Bridge phase 2: audio inputs on the server (b4d85d2)
- Bridge phase 3: bridge protocol and server registry (884e995)
- Bridge phase 4: the hearth-bridge program (74463a6)
- Bridge phase 4b: hardware and system volume for sound cards (0b39794)
- Bridge phase 5: Settings -> Devices for bridges, volume source, output rename (cf18465)
- Bridge phase 6: parity suite, reconnect comeback, live rename/format; same-id card/input fix (029a4eb)
- Pi image phase 1: arm64 builds of server and bridge (691f923)
- Pi image phase 2: kiosk mode for a bridge's screen (26f3c8f)
- Pi image phase 3: pi-gen image with first-boot setup, /data partition, read-only system (c99ae22)
- Pi image phase 4: screen and power settings from the server (b95dd1f)
- Pi image phase 5: bridge updates from the server (cb2feb9)
- Pi image phase 6: buttons, rotary knob, IR remote (258b591)
- Pi image phase 7: server role (85ff0a5)
- Fixes from the first real Pi (1c85da0)
- Bridge: generic USB serial passthrough and ESP32 flasher (HEP messages 33-38) (c18d679)
- Server: USB serial devices on bridges for plugins (devices.serial) (e28ddf7)
- Pi image: USB serial devices for the hearth user; knob plan phase 3 done (bb7e20d)
- Pi image check: mtools on the host when installed; exits 1 on a failure (1b583ea)

### Speakers and sync
- MPD players as outputs (HiFiBerry OS, Volumio, moOde); new themes (7203f82)
- Device volume ranges (e5e1cc0)
- Server-side parametric EQ per output with live spectrum view (dcf7ca9)
- Signal path: every step from source to speaker with quality ratings (a8c91c3)
- Playback health: endpoint status reports and dropout counting (b792f63)
- Sync fine-tuning per speaker (2d7c5b4)
- Browser endpoints, phase 1: HEP over a WebSocket (4a767ab)
- Browser endpoints, phase 2: the player in the web app (f1ad635)
- Browser endpoints, phase 3: This Browser in the interface (3014278)
- Browser endpoints, phase 5: HTTPS next to HTTP (5d42e04)
- Browser endpoints, phase 4: FLAC over WebCodecs, startup settling (519b6de)
- Group sync phase 1: Snapcast-compatible server (c608712)
- Group sync phase 2: Snapcast FLAC, volume both ways, mDNS (44607db)
- Group sync phase 3: measure where MPD and Sonos really are (896a550)
- Group sync phase 4: per-output write-ahead and hold queue (14bd401)
- Group sync phase 5: mixed groups start together (9dc9375)
- Group sync phase 6: follow drift and rebuffers while playing (1e0e4d2)
- Group sync phase 7: calibration against the reported position (f3aa944)
- Sonos/UPnP: notice a speaker that stopped playing Hearth's stream on its own (54d1d1d)

### Library and history
- Live inputs: stream a device's system audio to any zone (f1f7ca5)
- Tags with categories; genres from files and MusicBrainz (01ffa49)
- Audio analysis: waveform seek bar, loudness, measured ReplayGain (6a297b8)
- Metadata phase 1: custom album covers (657c428)
- Metadata phase 2: edit track and album info (3136d79)
- Metadata phase 3: edit several tracks at once; Zones page cover flicker (cbf9c35)
- Metadata phase 4: write edits to files (optional, explicit) (43c33d7)
- Metadata phase 5: own EQ presets (88652fe)
- Metadata phase 6: EQ per album or track and speaker; profile save order (6c0fd45)
- Recognition phase 1: what plays on live inputs (bridge PCs via MPRIS) (e78e780)
- Recognition phase 2: phones report what they play (34d541f)
- Recognition phase 3: listening history of live inputs (ae02ff6)
- Recognition phase 4: AcoustID on line inputs (862411a)
- Listening phase 1: recording plays; History view (7f3b970)
- Listening phase 1b: physical media on inputs; Up next follows the queue (b90de8c)
- Listening phases 2–3: reports API and charts in History; speaker filter (004a542)
- Listening phase 4: year in review; queue covers no longer flicker (2ce0927)
- Listening phase 6: speaker metadata and stream plays on Sonos (62db03b)
- Artists only on compilations get a page (their songs, the albums they appear on) (3fe1a05)
- Ripping plan phase 1: review inbox, FLAC file writer, drafts and import (d9c57a1)
- Ripping plan phase 2: recording live inputs into Review (07f6e24)
- Ripping plan phase 3: the recording editor (waveform, cuts, split, merge, trim, preview) (cf734b6)
- Ripping plan phase 4: ripping CDs on the server (disc ID, AccurateRip, straight import or Review) (d7cd279)
- Ripping plan phases 5-6: ripping on bridges (HEP CD messages), Pi image packages and staging (5ae843a)
- Year and genre for recordings and rips from MusicBrainz; how music came into the library (origins); CD tools checked properly (de1557a)
- MPRIS: find the desktop's session bus when the environment doesn't name it; say once when it can't be reached (1726329)
- Scan: never remove tracks of a music folder that can't be read (48a538a)

### Web app and looks
- Zone panel, zone icons, tabbed settings; new themes (fed0c0a)
- Now playing view and album/track/artist detail panels (4507d5c)
- Collapsible sidebar and expandable now playing view (f4d5b87)
- Seek bar: loudness waveform scaled per track, live wave option (897e85d)
- Theming phase 1: theme format v2 (typed look sections), variants, density and fonts (5af6299)
- Theming phase 2: album card styles, surfaces, backgrounds, theme folders (b375e01)
- Theming phase 3: appearance profiles on the server (b931a4e)
- Theming phase 4: icon sets (c7080b0)
- Theming phase 5: layout (d12aab3)
- Theming phase 6: in-app theme editor; calmer look picker (4fb0ea7)
- Wave bar phase 1: no line behind the live wave, separate places (1a54477)
- Wave bar phase 2: wave theme files and server side (1ff2d9c)
- Wave bar phase 3: renderers, colours and a wave theme picker per place (ffc6af9)
- Wave bar phase 4: music effects (d525f92)
- Wave bar phase 5: UI theme wave colours and suggestion, profile colour overrides (b3e8c71)
- Wave bar phase 6: wave theme editor (55f33e4)
- UI phase 0: phone album page in one column (89309ff)
- UI phase 0b: expanded Now Playing, wide short screens, phone track rows, card names (4f4dd91)
- UI phase 1: Inputs get their own view (4fc56fd)
- UI phase 2: Now Playing colours from the cover or the theme (e28d67c)
- UI phase 3: VU meter view, realistic meters, appliance screens, Display panel (20f45aa)
- UI phase 4: zone control and zone panel layout; Now Playing on wide screens (dc15f6b)
- UI phase 5: tag extras (picture, icon, description, links) (fcbb498)
- Settings → App: Check for updates (asks the app to look on the server now) (f88282f)
- Nav: hidden links stay hidden; Activity goes under More on phones once it appears (82a0217)
- Now Playing: a visualizer as the background of the usual view (9c781b9)
- Settings → Plugins: no more redraw loop (bf3512f)
- Web: no stray "null" text where a part is left out (5040def)

### Android app
- Android app: web UI, system media controls, phone as a synced speaker (bd1d085)
- Android: share the phone's audio with Hearth as a live input (cb2835f)

### Streaming and Spotify
- Streaming: TIDAL and Spotify catalogs, linking, Sonos playback; internet radio (b85830c)
- Spotify Connect phase 2: the account login, and Spotify search with the account's token (51990c9)
- Spotify Connect phase 3: devices, a hidden browser per speaker, its sound as a protected input (dbf7b4a)
- Spotify Connect phases 4–5: zones follow the devices; play from Hearth (e12a3aa)

### Home Assistant
- Home Assistant phase 1: mDNS announcement, zone homes, linked apps, play an address, save and restore (5b74617)
- Home Assistant phase 2: the custom integration, its setup and the speakers as media players (ec65904)
- Home Assistant phase 3: media browser, play media, services, sensors, events, diagnostics (9ed3fd2)
- Home Assistant phase 4: announcements (25b62f8)
- Home Assistant phase 5: Home Assistant's media players as Hearth outputs (d36c0b9)
- Home Assistant phase 6: documentation; the plan is done (a7649b0)

### Rotary knob
- Knob: bring-up results, factory firmware backed up locally (a6b0507)
- Knob: test firmware (ESP-IDF + LVGL, built in Docker) (dc630f6)
- Knob firmware 0.2.0: protocol, screens and knobctl (knob plan, phase 2) (bee7e2d)
- Knob phase 4: the rotary knob as a WASM plugin (1b3d242)
- Knob phase 5: the knob drives its bridge's screen (kiosk navigation) (d0b0643)
- Knob phase 6: docs (driving the screen, flashing, restoring the factory firmware), plan done (8845ad6)
- Knob: firmware updates only through an admin-only plugin route (f2229e8)
- Knob: an unknown knob is a 404 before a missing firmware build; people test on one local day (1e4bbee)

### Other
- Hearth: local-first music server with web client (86e6c68)
- Artwork, themes, zone names, compilation merging (13f3e23)
- Persistence, access key, library and playback features, calibration, Cast, FLAC endpoints (3f6bedc)
- Advanced search; network buffer for Sonos/UPnP, MPD and Cast zones (c38cc90)
- Redo audio decoded ahead when the queue changes under it (be76737)
- Fix spectrum display on network-speaker zones (23ce05c)
- Ignore the generated TLS folder (eec9fa0)
- Ignore the staging folder (75d674b)
- Cargo.lock: libc for hearth-core (9ee3264)
- Initial commit (57ed331)
- Convolution test: leave room for a shared CPU in the timing check (00d63d4)
- Release plan phase 1: one version for all of Hearth (a80ef55)
- Release plan phase 2: no config file needed, a setup wizard, music folders in the app (50b6689)
- Release plan phase 3: Docker images for the server and the bridge (a510c23)
- Config tests: look for the default hearth.toml in an empty folder, not the working directory (029fb26)
- Release plan phase 4: release archives for Linux x86-64 and arm64 (8691435)
- Setup test: read the version from the About tab's version field (2460801)
- CI: GitHub Actions workflow; tests/run.sh lists, shards and leaves out the local group (7decee2)
- CI: the test folder as a fixed path (runner.temp isn't available in job-level env) (4d80c89)
- Fix races CI found: database locked, a failed scan, bridge mixer levels, History filters (f1a357e)
- Database writes begin as IMMEDIATE transactions; party test counts from one snapshot (e03885d)
- CI: cast joins the local group; plan: phase 5 done, as built (946feda)
- Format with rustfmt; CI enforces it (8da2297)
- Release workflow: archives, Docker images, app, HACS zip, Pi image, checksums and provenance (619cbb4)
- Release workflow: ffmpeg for the Docker smoke test's test music (9d83cce)
- Release workflow: image tags without "+" (dry runs of development versions) (3e05042)
- Release workflow: download only the release's own artifacts (6aec13e)
- Announcements: each zone's settings in Settings → Zones (a619cb2)
- Search page: results plugins add, under each plugin's name (6821faf)
- Playback fine-tuning phases 1-2: buffer per speaker and Auto (d2bd6d2)
- Playback fine-tuning phases 3-4: peak limiter and loudness-matched EQ (74143ff)
- Playback fine-tuning phase 5: docs and the finalization checklist (6797e74)
- Automatic playlists phase 1: sound features and moods as data (f6f9d06)

### Docs
- Documentation: a guide per feature area, with screenshots (1c288b7)
- README: what Hearth does, screenshots, setup and first steps, links to the docs (0f7c718)
- Docs: multi-user phases 7–11 (zone limits, activity and avatars, own EQ, shared listening, change log) (9b60ef9)
- Docs: correction and speaker setup (room correction part A) (9f80326)
- Docs: guides for plugin authors (plugins plan, phase 8) (af5f8d1)
- Docs: bring everything up to date after the plugin, room correction, Home Assistant, knob and Spotify plans (005ac36)
- Docs: screenshots of the correction page, the room correction plugin, Settings → Plugins, Home Assistant, linked apps, activity, the change log and Milkdrop as background (7795366)

### Plans
- Plan: the web app as a Hearth endpoint (This Browser zone) (ebf32ce)
- Plan: hearth-bridge (shared hearth-core crate, audio in, bridge protocol) (90c85f7)
- Plan: wave bar (separate places, wave themes, music effects, colour overrides) (e4c7332)
- Plans: UI features, live input recognition (4e01ad2)
- UI plan: expanded Now Playing fix, wide short screens, card names (c99eabc)
- Plan: covers, metadata editing, album/track EQ (ff01eb0)
- Plan: listening history, reports and visualizations (with physical media on inputs) (17fd2cc)
- Plan: multi-user mode (accounts, roles, collaboration, per-user statistics, party mode, per-user EQ, shared sessions, change log) (57388a5)
- Plan: room correction and speaker setup (measuring, targets, import, convolution) (a62462d)
- Plans: plugins, and a Spotify Connect plugin (dabca1f)
- Plan: Home Assistant integration (7455e02)
- Plan (plugins): DSP stage slots, importers, capture and test-signal permissions (505f8ee)
- Plan (room correction): core DSP chain with stage slots, the rest as a built-in plugin (0559daa)
- Plan: CrowPanel rotary knob plugin (94310a9)
- Plan (knob): Elecrow example code may be used (dab40b3)
- Plan (knob): generic serial passthrough and ESP32 flasher on the bridge, no knob code there (75506dc)
- Plan (room correction): phase 1 done, as built (cce2195)
- Plan (Roon-inspired): optional phases 5–6 dropped (a1d6261)
- Docs and plan: plugin hooks, routes and databases (plugins phases 5 and 6) (7e2977a)
- Docs and plan: built-in plugins (plugins phase 7) (6dac0bb)
- Plan: easy setup, releases and versioning (f3162e8)
- Plan: playback fine-tuning (buffer per speaker with Auto, loudness-matched EQ with a peak limiter) (4330a12)
- Plan: automatic playlists (sound features, smart playlists, mixes, radio, moods) (bb73049)
- Plan: AI through MCP (Hearth as an MCP server plugin) (4a2e467)
- Plan (automatic playlists): sound features and the For You slot in the core, everything else as the plugins/mixes plugin (34da653)
- Plan: finalization of the current phase (check every feature, fix, then the docs) (792da53)
- Plan (release): phase 6 done, as built (63e37c7)

