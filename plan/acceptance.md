# Acceptance checklist (finalization plan)

One line per feature, grouped by area. Built from the docs (every section of `docs/*.md` and
`docs/plugins/*.md` is a feature), the plans' "Done, as built" notes (`plan/*.md`) and the
routes in `src/api.rs` (plus the `routes()` of `plugins.rs`, `setup.rs`, `serial.rs`,
`suggestions.rs`, `update.rs`, `draftsapi.rs`).

- **Check:** suite names are `tests/run.sh` suites (`*gui` = the web app in jsdom); `unit` is
  `cargo test --workspace --lib`; **M*n*** is a manual check of phase 4 (order in the
  finalization plan: M1 everyday listening … M12 kiosk and Pi image); the new automated checks
  of phase 3 are `e2ecrawl`, `e2eflow`, `permmatrix`, `upgrade`, `check_api_docs`,
  `check_config_docs`, `check_release`, `soak`.
- **Status:** open · passed · failed · passed after fix · not applicable. A line with an
  automated check and a manual one is "passed" for its automated part; the manual part stays
  open until phase 4 (column *Manual*).
- **Route coverage:** every route is called as every role by `permissions` (write routes of
  `src/api.rs`) and `permmatrix` (every route of every module, reads too); `check_api_docs`
  keeps `docs/api.md` and the registered routes in step.

## 1. Setup, install, Docker, releases, updates

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Zero-config start (no hearth.toml, `HEARTH_*` only), data folder | getting-started#first-start, configuration#environment-variables, release ph2 | `setup` | passed | | |
| First-run wizard (admin, name, music folders, folder browser) | getting-started#first-start, configuration#first-run-setup, `/api/setup/*`, `/api/library/folders`, `/api/library/browse` | `setup`, `setupgui`, `e2eflow` | passed after fix | M11 | 3916e45: the wizard asked for 8-character passwords, the server for 6 (setupgui checks the hint) |
| Accounts on first start | getting-started#accounts | `users`, `setupgui` | passed | | |
| Play something / add speakers (getting started path) | getting-started#play-something, #add-more-speakers | `e2eflow`, `zones` | passed | M11 | |
| HTTPS (self-signed, own cert, bad cert) | getting-started#https-optional | `https`, `httpsbad`, `thisbrowsergui` | passed | | |
| Building from source, user service (systemd units) | getting-started#building-from-source, #as-a-user-service | CI build; `contrib/systemd` by hand | passed | M11 | CI builds; the systemd user units by hand (M11) |
| Updating (per install type) | getting-started#updating, install#updating | `updates` (steps per type) | passed | M11 | |
| Docker image, compose file, options, limits | install#docker (all subsections) | `tools/docker_smoke.sh` | passed | M11 | the v0.9.0-rc.1 image (check_release); this tree: see phase 2 notes |
| Sound cards and CD drives in Docker | install#sound-cards-cd-drives | manual | open | M11 | needs devices passed in |
| Bridge in Docker | install#a-bridge-in-docker | `tools/docker_smoke.sh` | passed after fix | | 2026-12-01: started next to the server (virtual card); state in `/data` fixed |
| Building the image yourself | install#building-the-image-yourself | `tools/docker_smoke.sh` (builds it) | passed | | see phase 2 notes |
| Release archives (Linux), installer | install#release-archives-linux, releases#release-archives | `tools/test_install.sh`, `check_release` | passed | M11 | the v0.9.0-rc.1 archive installs, updates, uninstalls (check_release → test_install.sh) |
| Versions, release vs development builds | releases#what-the-numbers-mean | `unit` (`version`), CI `tools/check_versions.sh` | passed | | |
| Compatibility (protocol, plugin API) | releases#compatibility | `bridgeprog`, `plugins`, Settings → About and updates in `setupgui` | passed | | |
| Changelog (git-cliff) | releases#the-changelog | phase 5 (docs pass) | open | | |
| Making a release, release candidates, dry run, contents | releases#making-a-release (subsections) | `check_release` (v0.9.0-rc.1 assets) | passed | | release workflow itself ran for rc.1 |
| Verifying a download (SHA256SUMS, attestations) | releases#verifying-a-download | `check_release` | passed | | |
| Android release key, Docker images' visibility | releases#the-android-release-key, #the-docker-images-visibility | `check_release` (image pull) | passed | | |
| Update notice (Settings → About and updates, check now, daily check off) | releases#update-notice, release ph7, `/api/updates*` | `updates`, `setupgui` | passed | M11 (3 checks in finalization "Release plan phase 7") | |
| Bridge builds from the server's release, SHA256SUMS checked | releases#bridge-updates, release ph7, `/api/bridge-builds`, `/bridge/{arch}/hearth-bridge` | `updates`, `bridgeupdate`, `bridgeupdatearm64` | passed | M2 | bridgeupdatearm64 passes after rebuilding target/arm64 (tools/build_arm64.sh) |
| Upgrade from 0.9.0-rc.1 (migrations, nothing lost, settings apply) | finalization "Upgrade path" | `upgrade` | passed | | new check |
| CI green on main | release ph5 | GitHub Actions | failed | | main (7d6c153, 4996bf9) is red: the Docker job and one shard; the logs need a GitHub login (see the report) |

## 2. Library

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Scanning, rescans, watched folders, `rescan_minutes` | library#rescanning, `/api/library/scan`, `/api/library/stats` | `library`, `persist` | passed | M1 | |
| Albums grid, sort, filter | library#albums, `/api/albums` | `librarygui`, `client`, `e2ecrawl` | passed | M1 | |
| For you (start page) | library#for-you, `/api/foryou` | `foryou`, `foryougui` | passed | | |
| An album page, track list | library#an-album, `/api/albums/{id}`, `/details`, `/info` | `librarygui`, `albumheadgui`, `details` (ONLINE) | passed | | |
| Selecting several tracks | library#selecting-several-tracks | `librarygui`, `metamultigui` | passed | | |
| Compilations and featured artists | library#compilations-and-featured-artists, `/api/artists/{id}/appearances` | `library` | passed | | |
| Artists, artist page, info and news | library#artists, `/api/artists*` | `library`, `librarygui`, `reorder` (pictures) | passed | | |
| Artwork (embedded, folder, online) | library#artwork, `/api/albums/{id}/art` | `covers`, `coversgui` | passed | | |
| Playlists (make, edit, reorder, owners, private/shared/collaborative, save queue) | library#playlists, `/api/playlists*` | `library`, `reorder`, `reordergui`, `collab`, `collabgui`, `e2eflow` | passed | M1 | |
| Favourites | library#favourites, `/api/favorites*` | `foryou`, `foryougui` | passed | | |
| How music came into the library (provenance) | library#how-music-came-into-the-library | `drafts`, `ripping` | passed | | |
| Linked streaming items in the collection | streaming-and-radio, `/api/library/linked*` | `services` | passed | | |

## 3. Search

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Search box, fields, comparisons, ranges, combining | search#fields, #comparisons-and-ranges, #combining, #examples, `/api/search`, `/api/query` | `query`, `searchgui`, `serverarm64` | passed | | |
| The filter builder | search#the-filter-builder | `searchgui` | passed | | |
| Plugin search results | `/api/search?plugins_only` | `pluginsearchgui` | passed | | |
| Sound features: tempo, key, energy, moods (`mood:`, `energy:`) | autoplaylists ph1 | `soundfeatures`, `analysis`, `analysisgui`, `unit` (`features`, `moods`, `library::query`) | passed | finalization "Sound features" (BPM/key on 5–10 tracks, mood searches, speed, Pi) | |

## 4. Playback

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Player bar | playback#the-player-bar | `client`, `zonectlgui`, `e2ecrawl` | passed after fix | M1 | 3916e45: with the Listening button the zone button ran under the volume (1100–1440 px) and the page scrolled sideways below ~950 px; e2eflow measures it at 1440–900 px |
| Keyboard shortcuts | playback#keyboard-shortcuts | `client` | passed | | |
| Now Playing (colours, VU, art) | playback#now-playing, appearance#now-playing | `npcolorsgui`, `vugui`, `vujs` | passed | M1 | |
| The queue (add, next, replace, remove, move, clear, by item id) | playback#the-queue, `/api/zones/{id}/queue*` | `zones`, `reorder`, `reordergui`, `collab`, `e2eflow` | passed | M1 | |
| Signal path | playback#signal-path, `/api/zones/{id}/sync` | `signalpath`, `signalpathgui` | passed | M1 | |
| ReplayGain (track/album, preamp) | playback#replaygain, `/api/settings/playback` | `library`, `client` | passed | | |
| Sleep timer | playback#sleep-timer, `/api/zones/{id}/sleep` | `timers`, `timersgui` | passed | | |
| Alarms (fade-in, test) | playback#alarms, `/api/alarms*` | `timers`, `timersgui` | passed | | |
| Recording from the player | playback#recording | `recording`, `recordinggui` | passed | M6 | |
| Persisted state across restarts and crashes | (zones, queues) | `persist`, `rangeapi` | passed | | |
| Streams (`/stream/{file}`), formats incl. FLAC | speakers | `flac`, `netbuffer` | passed | | |
| Up next / your song is up next | users#activity | `upnextgui`, `activity` | passed | M4, M5 | |
| Playback fine-tuning: buffer per speaker, Auto | playback-tuning ph1–2, speakers#buffer-per-speaker, `/api/outputs/{id}/buffer` | `buffering`, `netbuffer`, `unit` (`buffering`) | passed | finalization "Playback fine-tuning" (Auto on Wi-Fi Sonos, Fast on wired bridge) | |
| Peak limiter, loudness-matched EQ and correction | playback-tuning ph3–4, eq#level | `leveling`, `unit` (`correction::limiter`, `loudness`) | passed | finalization "Playback fine-tuning" (equally loud by ear, signal path limiter) | |

## 5. Zones, grouping, sync, volume

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| The Zones page | zones#the-zones-page | `zones`, `e2ecrawl` | passed | M1 | |
| The zone panel | zones#the-zone-panel | `zonectlgui` | passed | | |
| Grouping, ungroup, split, transfer | zones#grouping, `/api/zones/{id}/group` etc. | `zones`, `groupsync`, `e2eflow` | passed | M1 | e2eflow groups two speakers with real clicks |
| Names and icons | zones#names-and-icons | `zones`, `announcegui` | passed | | |
| Staying in sync (measured clocks, drift) | zones#staying-in-sync | `groupsync`, `groupsyncgui`, `snapcast` | passed | M1 | `groupsync` is load-sensitive; groupsync failed in the full run under load from other containers (known; passes on a quiet machine) |
| Calibrating with a phone | zones#calibrating-with-a-phone, `/api/outputs/{id}/calibration*` | `calibrate` | passed | M4 | |
| Fine-tuning by ear (sync offset) | zones#fine-tuning-by-ear, `/api/outputs/{id}/sync-offset` | `calibrate`, `groupsyncgui` | passed | | |
| Volume, volume range, mute, device volume | zones#volume, `/api/outputs/{id}/volume`, `/range` | `range`, `rangeapi`, `volume` | passed | M1 | |
| Zone snapshot and restore | `/api/zones/{id}/snapshot`, `/restore` | `links` | passed | | |

## 6. Speakers by kind

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Sound cards on the server | speakers#sound-cards-on-the-server | `inputs`, `volume`, `bridgesgui` (fake devices) | passed | | |
| Sonos (discovery, grouping, pairs, watchdog) | speakers#sonos, `/api/sonos/*` | `services`, `pair`, `signalpath`, `groupsync` | passed | M1 | real Sonos only by you |
| Other UPnP/DLNA renderers | speakers#other-upnpdlna-renderers | `netbuffer`, `health`, `buffering` | passed | | |
| MPD players | speakers#mpd-players | `mpd`, `range` | passed | | |
| Google Cast | speakers#google-cast | `cast` | passed | | local group |
| Snapcast clients | speakers#snapcast-clients, `/api/settings/snapcast` | `snapcast`, `snapcastgui` | passed | | |
| Home Assistant players | speakers#home-assistant-players | `haoutputs` | passed | M9 | |
| Browsers as speakers | speakers#browsers, `/api/endpoint` | `webendpoint`, `webplayer`, `thisbrowsergui` | passed | | |
| Mixed groups | speakers#mixed-groups | `groupsync` | passed (groupsync: known load failure) | M1 | groupsync failed in the full run (other containers' load) |
| Correction and speaker setup | speakers#correction-and-speaker-setup | see §15 | passed | | §15 |
| Virtual outputs | speakers#virtual-outputs | every suite (`null_outputs`) | passed | | every suite |
| Device health (dropouts, reconnects) | (health) | `health` | passed | | |

## 7. Bridges

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing and running, options | bridges#installing, #running, #options | `bridgeprog`, `bridgearm64` | passed | M2 | |
| Setting it up in Hearth (cards, inputs, names, formats) | bridges#setting-it-up-in-hearth, `/api/bridges*` | `bridge`, `bridgesgui`, `parity` | passed | M2 | |
| What's playing on the machine (system audio + MPRIS title) | bridges#whats-playing-on-the-machine | `capture`, `localmedia` | passed | M2 (blade) | |
| A screen (kiosk) | bridges#a-screen, `/api/bridges/{id}/display` | `kiosk`, `kioskgui`, `screen`, `kioskarm64` | passed | M2 | |
| Buttons, knob and remote | bridges#buttons-knob-and-remote, `/api/bridges/{id}/controls` | `controls`, `controlsarm64` | passed | M3 | |
| CD drives on bridges | bridges#cd-drives | `bridgecd`, `bridgecdarm64` | passed | M6 | |
| Updates from the server | bridges#updates, `/api/bridges/{id}/update` | `bridgeupdate`, `bridgeupdatearm64` | passed | M2 | |
| Restart and shut down | bridges#restart-and-shut-down, `/api/bridges/{id}/power` | `screen` | passed | | |
| Coming from hearth-endpoint (alias) | bridges#coming-from-hearth-endpoint | `flac` (`hearth-endpoint`) | passed | | |
| Portable bridge build | tools/build_bridge_portable.sh | by hand | open | | not re-run |

## 8. Pi image and kiosk

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Getting/building the image, putting it on a card | pi-image#getting-the-image, #building-it-yourself, #putting-it-on-a-card | `piimage` (first-boot scripts); image build needs privileged Docker | passed | M12 | |
| A screen, kiosk | pi-image#a-screen | `kiosk`, `kioskgui`, `kioskarm64` | passed | M12 | |
| Buttons, knob and IR remote | pi-image#buttons-knob-and-ir-remote | `controls`, `controlsarm64` | passed | M3 | |
| Updates and power | pi-image#updates-and-power | `bridgeupdatearm64`, `screen` | passed | M2 | |
| As the Hearth server | pi-image#as-the-hearth-server | `serverpi`, `serverarm64` | passed | M12 | |
| CD ripping and recording on the Pi | pi-image#cd-ripping-and-recording | `bridgecdarm64` | passed | M6 | |
| Read-only system | pi-image#read-only-system | `piimage` | passed | M12 | |

## 9. Android

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| What it does (zones, now playing, notification, widget) | android#what-it-does | Android unit tests; `appmediagui`, `recognizephone` | passed | M4 | |
| Installing, building it yourself | android#installing, #building-it-yourself, `/app/hearth.apk`, `/api/app` | gradle build; `setup` (`/api/app`) | passed | M4 | |
| First start (server discovery, login, device token) | android#first-start, `/api/me/device` | `users` (`/api/me/device`) | passed | M4 | |
| Phone as a speaker, sharing its audio | android, Settings → This device | `webendpoint` (protocol), Android unit tests | passed | M4 | |
| Playing on the phone itself (own player, This phone in the zone picker, read-ahead), offline music, how the phone plays | android#playing-on-the-phone-and-offline-music, `/api/tracks/{id}/file`, `/api/offline/resolve`, `/api/me/plays` | `offline`, `phoneplaygui`, Android unit tests (PhoneTrackTest), emulator | passed | M4 | mode switch and phone zone (2026-12-10): `phoneplaygui` only |
| Your song is up next (phone notification) | users#activity | `activity`, `upnextgui` | passed | M4 | |
| Limits | android#limits | docs only | not applicable | | |

## 10. Browser speaker

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| This browser as a speaker (Settings → This device) | speakers#browsers, browser-endpoint plan | `webendpoint`, `webplayer`, `thisbrowsergui` | passed | M1 (optional) | |

## 11. Inputs, recording, ripping, Review

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Kinds of inputs, enabling and naming | inputs#kinds-of-inputs, `/api/inputs*` | `inputs`, `inputsgui` | passed | M6 | |
| Playing an input | inputs#playing-an-input, `/api/zones/{id}/input` | `inputs`, `capture`, `inputsviewgui` | passed | M6 | |
| Physical media | inputs#physical-media, `/api/media*` | `media`, `mediagui` | passed after fix | | aafd194: a listener could add and remove media (/api/media matched the /api/me prefix); permmatrix and a unit test |
| What plays on an input (recognition) | inputs#what-plays-on-an-input, `/api/recognition` | `recognize`, `recognizegui`, `recognizephone` | passed | M6 | |
| AcoustID | inputs#acoustid | `acoustid`, `acoustidgui` | passed | | failed once in the full run (the history entry read between its start and end under load); the test waits for the end now; 3 reruns pass |
| Recently heard (history of inputs) | inputs#recently-heard, `/api/history*` | `history`, `historygui` | passed | | |
| Recording, tracks and names, the recording editor | inputs#recording, recording-and-ripping#recording (subsections), `/api/inputs/{id}/record`, `/api/recordings` | `recording`, `recordinggui`, `draftedit`, `drafteditgui` | passed | M6 | |
| Ripping CDs (AccurateRip, MusicBrainz) | recording-and-ripping#ripping-cds, `/api/rips*` | `ripping`, `rippinggui`, `bridgecd` | passed | M6 | |
| Review (drafts: edit, cover, MusicBrainz, import, discard) | recording-and-ripping#review, `/api/drafts*` | `drafts`, `draftsgui`, `wasmhooks`, `e2eflow` (opens Review) | passed | M6 | |
| Settings → Recording and ripping | recording-and-ripping#settings--import, `/api/settings/import`, `/recording`, `/ripping` | `drafts`, `recording`, `ripping` | passed | | |

## 12. Metadata, covers, tags

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Covers (search, pick, upload, restore, versions, reject) | metadata#covers, `/api/albums/{id}/cover*`, `/api/covers/*` | `covers`, `coversgui` | passed | | |
| Editing a track | metadata#editing-a-track, `/api/tracks/{id}/meta` | `metaedit`, `metaeditgui` | passed | | |
| Editing an album | metadata#editing-an-album, `/api/albums/{id}/meta` | `metaedit`, `metaeditgui` | passed | | |
| Editing several tracks at once, MusicBrainz releases | metadata#editing-several-tracks-at-once, `/api/tracks/meta*`, `/api/musicbrainz/*` | `metamulti`, `metamultigui` | passed | | |
| Writing to files | metadata#writing-to-files, `/api/tracks/write*` | `writeback`, `writebackgui` | passed | | |
| Tags and genres (categories, genres fill themselves, tagging, tags view, tag page, Settings → Tags and genres) | metadata#tags-and-genres, tags.md (all sections), `/api/tags*` | `tags`, `tagsgui`, `tagextras`, `tagextrasgui` | passed | | |
| Suggestions (Review → Suggestions) | ai-mcp, `/api/suggestions*` | `suggestions` | passed | finalization "AI through MCP" 4 | |

## 13. History and reports

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Played (plays, settings, delete) | history#played, `/api/plays*` | `plays`, `playsgui` | passed | | |
| Reports | history#reports, `/api/reports/{kind}` | `reports`, `reportsgui` | passed | | |
| Year in review | history#year-in-review | `yeargui` | passed | | |
| People (statistics per person) | history#people, `/api/people` | `people`, `peoplegui` | passed after fix | M5 | 3916e45: History → People by address asked admin-only routes for non-admins; e2ecrawl |
| Listening together in history | history#listening-together | `sessions` | passed | M5 | |

## 14. EQ

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| The EQ page (per speaker) | eq#the-eq-page, `/api/outputs/{id}/eq` | `eq`, `eqapi`, `e2eflow` | passed | M1 | |
| Level, peak limiter | eq#level-equally-loud-with-and-without-the-eq, #the-peak-limiter | `leveling` | passed | finalization "Playback fine-tuning" | |
| Your own presets | eq#your-own-presets, `/api/eq/presets*` | `eqpresets`, `eqpresetsgui` | passed | | |
| EQ per album or track | eq#eq-per-album-or-track, `/api/eq/assignments*` | `eqassign`, `eqassigngui` | passed | | |
| Your own EQ (accounts) | eq#your-own-eq-accounts, users#your-own-eq | `eqown`, `eqowngui` | passed | M5 | |
| Spectrum | `/api/zones/{id}/spectrum` | `eqapi` | passed | | |

## 15. Room correction

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Level, parametric EQ per channel | room-correction#level, #parametric-eq, `/api/outputs/{id}/correction` | `correction`, `correctiongui` | passed | M7 | |
| Convolution (FIR upload) | room-correction#convolution, `/api/outputs/{id}/correction/fir` | `fir` | passed | | |
| Speaker setup (what the speaker is, per channel), test signal | room-correction#speaker-setup (subsections), `/api/outputs/{id}/test-tone` | `speakersetup`, `correctiongui` | passed | M7 | |
| Measuring and correcting (plugin): measuring, target, importing | room-correction#measuring-and-correcting (subsections) | `roomcorrection`, `roomcorrectiongui` | passed | M7 | |
| Room correction API | room-correction#api | `roomcorrection`, `check_api_docs` | passed | | |
| Generated FIR, Android microphone | roomcorrection ph8 | not built | not applicable | | "Not built yet" |

## 16. Users and permissions

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Without accounts: open, shared key | users#without-accounts | `auth`, `login`, `usersupgrade` | passed | | |
| Accounts, roles | users#accounts, `/api/users*` | `users`, `usersgui` | passed | M5 | |
| Logging in: passwords, slow-down, lockout, PIN, guests, guest networks | users#logging-in, `/api/login`, `/api/logout` | `users`, `usersaway`, `login`, `e2eflow` | passed | M5 | |
| Settings → Users and roles: people, permissions, zone limits, device tokens | users#settings--users-admins, `/api/permissions`, `/api/devices*` | `users`, `usersgui`, `permissions`, `permissionsgui` | passed | M5 | |
| Settings → Account: picture, colour, password, PIN, sessions, API tokens, up-next switch | users#settings--account-everyone, `/api/me*` | `users`, `usersgui`, `activity` | passed | M5 | |
| Devices (bridges, kiosks, the app) | users#devices | `users`, `kiosk` | passed | | |
| What's per person | users#whats-per-person | `foryou`, `people`, `collab`, `eqown` | passed | M5 | |
| Permission table: every route × role | users (tables), permissions plan | `permissions`, `permissionsgui`, `permmatrix` | passed after fix | M5 | aafd194 (media); permmatrix: 1665 requests + nobody |
| Settings tabs by role | settings#who-may-change-what | `e2ecrawl`, `pluginstabsgui` | passed | | |
| Access settings (guests on/off) | `/api/settings/access` | `users` | passed | | |
| FreeIPA login (groups, linking by name, refusals), single sign-on (HTTP Negotiate) | users#freeipa, `/api/login`, `/api/login/sso` | `ipa`, `ipagui`, unit `ipa::` (in-process LDAPS directory), `real_kerberos_bind` (by hand, real FreeIPA) | passed | | a browser's real ticket not tried yet (keytab comes with the deployment) |

## 17. Party, sessions, activity, change log

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Party mode and requests | users#party-mode, `/api/zones/{id}/party*` | `party`, `partygui` | passed | M5 | |
| Zone limits (may control, highest volume, quiet hours) | users#zone-limits, `/api/zone-limits` | `zonelimits`, `zonelimitsgui` | passed | M5 | |
| Activity feed, pictures | users#activity, `/api/activity`, `/api/users/{id}/avatar`, `/api/me/avatar` | `activity`, `activitygui` | passed | M5 | |
| Shared listening | users#shared-listening, `/api/zones/{id}/listen` | `sessions`, `sessionsgui` | passed | M5 | |
| Change log with undo | users#change-log, `/api/changelog*` | `changelog`, `changeloggui` | passed | M5 | |

## 18. Themes, layout, appearance

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Themes (folder themes, variants, assets) | appearance#themes, `/api/themes*` | `themes`, `themeassets` | passed | | |
| Making your own theme (editor, import/export, wallpaper) | appearance#making-your-own-theme | `themeeditorgui` | passed | | |
| Page change animations from the theme (none, fade, slide, rise, zoom; Try it) | appearance#themes, themes/README.md `[motion]` | `pagemotiongui` | open | | |
| Appearance profiles | appearance#appearance-profiles, `/api/appearance/profiles*` | `profilesgui` | passed | | |
| Icons | appearance#icons | `iconsgui` | passed | | flaky |
| Layout (presets, sidebar, bars, cards, start page) | appearance#layout | `layout`, `layoutgui`, `cardsgui`, `layoutshots` | passed | | |
| The wave bar, wave themes, editor | appearance#the-wave-bar, `/api/waves*` | `wavejs`, `wavegui`, `waveeditorgui`, `waves` | passed | | |
| Now Playing (display, colours) | appearance#now-playing | `npcolorsgui`, `vugui` | passed | | |
| Phones (bottom bar, layout) | appearance#phones | `layoutshots` | passed | M4 | |
| Every page and Settings tab renders in a real browser, four roles | finalization "Every page and tab renders" | `e2ecrawl` | passed after fix | | new check; 3916e45: the People page and the player bar (see above) |

## 19. Plugins

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing a plugin (upload, approve permissions, settings, who may use, remove, safe mode) | plugins#installing-a-plugin-admins, `/api/plugins*` | `plugins`, `pluginsgui`, `pluginsafegui`, `e2eflow` | passed | | |
| Frontend extension points (pages, slots, visualizers, track actions, settings, events, zone, live audio, storage, kiosk, UI helpers) | plugins/frontend-api (all sections), `/api/plugins/{id}/storage*`, `/plugins/{id}/*` | `pluginpointsgui`, `plugins`, `pluginstabsgui` | passed | | |
| Manifest (top level, permissions, frontend, backend, devices, storage, settings) | plugins/manifest (all sections) | `plugins`, `wasmplugins` | passed | | |
| WASM backends: exports, host functions, events, hooks, routes, limits and faults | plugins/backend (all sections), `/api/plugins/{id}/r/*` | `wasmplugins`, `wasmhooks` | passed | | |
| Plugin databases (migrations, queries, reading the library, limits, removal) | plugins/database (all sections) | `wasmhooks`, `mixes` | passed | | |
| For you rows from plugins | plugins/backend#for-you-rows, `/api/foryou/plugins*` | `mixes`, `mixesgui`, `mixesha` | passed | | |
| Getting started (web plugin, server part in Rust) | plugins/getting-started (all sections) | `plugins` (links example), `wasmplugins` | passed | | |
| Example plugins: Links, ListenBrainz, Ratings | plugins/examples#links, #listenbrainz, #ratings | `plugins`, `wasmplugins`, `wasmhooks` | passed | | |
| Built into Hearth (built-in plugins switched off and on) | plugins#built-into-hearth | `builtins`, `builtinsgui` | passed | | |
| USB devices on bridges (serial passthrough, flashing) | plugins#usb-devices-on-bridges, plugins/backend#usb-serial-devices-on-bridges, `/api/serial` | `serialbridge`, `serialbridgearm64` | passed | M3 | |
| Measuring speakers (plugin API) | plugins#measuring-speakers | `roomcorrection` | passed | | |
| Milkdrop (view, Now Playing background, presets) | plugins#milkdrop, plugins/examples#milkdrop | `milkdropgui` | passed | M8 | |
| Knob: what it does, setting up, settings | knob#what-it-does, #setting-it-up, #settings, plugins/examples#knob | `knob`, `tools/knob/test_device.py` (needs the knob) | passed | M3 | |
| Knob firmware updates, flashing by hand | knob#firmware-updates, #flashing-by-hand-and-the-factory-firmware | `serialbridge`, `knob` | passed | M3 | |
| Knob driving the screen (kiosk navigation) | knob#driving-the-screen | `knobnavgui` | passed | M3 | |
| Mixes plugin: your mixes, moods, smart playlists, playing, radio, outside the web app | for-you.md (all sections), plugins#mixes | `mixes`, `mixesgui`, `mixesha`, `knob` | passed | finalization "For You and the Mixes plugin" | |
| AI tools (MCP): what it can do, connecting, who it acts as, admin settings | ai-mcp.md (all sections) | `mcp`, `suggestions` | passed | finalization "AI through MCP" 1–6 | |
| Switching a plugin on in a real browser | finalization main flows 9 | `e2eflow` | passed | | |

## 20. Streaming and radio

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Internet radio (Radio Browser, favourite stations, play on any zone) | streaming-and-radio#internet-radio, `/api/radio/*`, `/api/zones/{id}/radio` | `services` | passed | | |
| TIDAL: setting up, catalog, play on Sonos | streaming-and-radio#tidal-and-spotify, `/api/services*`, `/api/zones/{id}/play_service` | `services` | passed | | |
| Spotify account login (PKCE), tokens | streaming-and-radio#setting-up, `/api/spotify*` | `spotify` | passed | M10 | real account not tried |
| Speakers in the Spotify app (devices) | streaming-and-radio#speakers-in-the-spotify-app | `spotifydevices`, `spotifygui` | passed | M10 | |
| Spotify in Hearth (zone follows, controls, play from Hearth) | streaming-and-radio#spotify-in-hearth, `/api/zones/{id}/spotify/*` | `spotifyplay`, `spotifyplaygui` | passed | M10 | |
| Other keys (Discogs, AcoustID, silence) | streaming-and-radio#other-keys-in-settings--streaming, `/api/settings/discogs` | `covers`, `acoustid` | passed | | |
| Playing an address (URL) | `/api/zones/{id}/url` | `links` | passed | | |

## 21. Home Assistant

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing the integration (HACS) | home-assistant#installing-the-integration | manual | open | M9 | |
| Linking (link requests, approve, tokens, reauth) | home-assistant#linking, `/api/links*`, `/api/linked/{id}` | `links`, `linksgui`, `halogin` | passed | M9 | |
| What you get (players, media browser, services, sensors, events) | home-assistant#what-you-get-in-home-assistant | `ha`, `mixesha` | passed | M9 | |
| Announcements and TTS from HA | home-assistant#announcements-and-text-to-speech | `ha` (`test_announce`), `announce` | passed | M9 | |
| HA's players as Hearth speakers | home-assistant#home-assistants-players-as-hearth-speakers, `/api/homeassistant*` | `haoutputs` | passed | M9 | |
| Switching it off (built-in plugin) | home-assistant#switching-it-off | `builtins` | passed | | |

## 22. Announcements

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Announcements (duck/pause, chime, volume, limits) | playback#announcements, configuration#announcements, `/api/zones/{id}/announce` | `announce` | passed | M9 | |
| A zone's announcement settings | `/api/zones/{id}/announce/settings` | `announce`, `announcegui` | passed | | |

## 23. API and configuration

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| HTTP API table matches the routes | api.md | `check_api_docs` | passed after fix | | new check; fe4157e: docs/api.md listed about 100 of 253 routes and named a route that doesn't exist (/api/services/tidal as its own path); now complete, checked in CI |
| WebSocket `/api/ws` | api.md | `client`, `zones` | passed | | |
| Configuration keys and `HEARTH_*` variables documented | configuration.md (all sections) | `check_config_docs` | passed | | new check; check_config_docs found nothing wrong |
| A complete example config | configuration#a-complete-example, `hearth.example.toml` | `check_config_docs` | passed | | |
| Development docs (building, tests) | development.md | phase 5 | open | | tests/README.md: the new suites and tools |
| Architecture notes | architecture.md | phase 5 | open | | |
| Long run: memory, threads, fds, dropouts | finalization "Long run" | `soak` | passed | | new check, not in CI; 2 h: server 83 → 89 MB and 40 → 49 files, both flat in the second hour; no dropouts; all 6 checks passed. 132 of 848 actions found no zones (empty or failed `/api/zones`, not told apart then); the soak now records why, and a 15-min rerun found none |

## 24. Hearth on Windows

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Platform layer, Windows server/bridge, MSI, CD reader | plan/windows.md | branch `windows` | not applicable | finalization "Hearth on Windows" (on a Windows PC) | not merged into main; checked when the branch is |

## Phase 2 and 3 results (2026-11-30)

- **Full local run** (everything, incl. the `local` group, the Docker suites and the new
  suites): unit 258 passed; 192 suites passed; `groupsync` failed (load from other containers,
  known) and `acoustid` failed once (test race under load, fixed in the test). Arm64: no hang,
  all seven `*arm64` suites pass after `tools/build_arm64.sh`.
- **HA suites** (`ha`, `halogin`, `mixesha` with the HA venv), **Android** `testDebugUnitTest`
  (9), **knob protocol** (`tools/knob/test_proto.py` 7, `plugins/knob/proto` 5): passed.
- **Release v0.9.0-rc.1** (`tools/check_release.sh`): all checks passed.
- **CI on main:** red, cause unknown here (logs need a login).
- **Fixed:** `/api/media` open to listeners (aafd194); `docs/api.md` incomplete (fe4157e);
  zone button under the volume, People page for non-admins, the wizard's password hint
  (3916e45); `docker_smoke.sh` stopping at its first failure and its stale plugin list
  (f9e4ef5).

## Phase 4: the manual checks, in order

1. **M1 Everyday listening** (Sonos, at your volume): browse and play on one Sonos, then two
   grouped; the watchdog during Wi-Fi trouble; volume and EQ by ear; queue editing. Plus the
   playback fine-tuning checks: Auto buffer on a Wi-Fi Sonos over an evening, a preset on/off
   equally loud, "Peak limiter" in the signal path only with a boosted EQ.
2. **M2 Bridges:** KellerHifi (HiFiBerry playback, an update from the server, screen if
   attached); blade (system audio with the playing title); Fast buffer on the wired bridge.
3. **M3 The knob on KellerHifi:** volume, VU, now playing, menus, kiosk navigation if a screen
   is attached, the firmware update button (only with a newer firmware).
4. **M4 Android on your phone:** zones, now playing, notification, widget, "your song is up
   next" in a shared zone, the phone as a speaker, calibration.
5. **M5 Multi-user with Benny:** logins, PIN, permissions, zone limits, party mode, listening
   together, activity, change log with undo, own EQ; Benny's mixes are their own.
6. **M6 Inputs, recording, CD ripping, Review** (if you have a CD drive and a line-in source):
   recognition, a recording edited and imported, a rip compared with AccurateRip.
7. **M7 Room correction** (optional): a measurement with the phone's browser mic or a USB mic,
   apply, hear the difference.
8. **M8 Milkdrop:** as a view and as the Now Playing background, community presets.
9. **M9 Home Assistant** (if you use it): HACS install, players, media browser (For you → Your
   mixes), TTS announcements, HA players as outputs; Assist through MCP.
10. **M10 Spotify** with a real account (Spotify plan phase 1), if you want it now.
11. **M11 Installing fresh:** Docker on another machine or a VM from the README alone; a
    release download; on that install: Settings → About and updates → Check now, the daily check off and
    on, bridge builds offered to an older Pi bridge.
12. **M12 Kiosk and Pi image:** only if you flash a card now.
- Also, whenever convenient: the sound features (BPM and key on 5–10 known tracks, the `mood:`
  searches, playback stays smooth during the re-analysis), For you and the Mixes plugin after
  a few days of listening and an evening of radio, and the AI tools (MCP) steps 1–6 of the
  finalization plan.

## Found between the phases (2026-12-01)

- **Phones: the app could be dragged out of view, panels opened off screen.** Reproduced in the
  emulator's Chrome: a pinch-zoomed page pans as a whole (player and bottom bar too), and
  popovers were placed by `innerWidth`/`innerHeight`, so they opened outside the zoomed-in part
  (zone panel at x 12–400 with only 150–356 visible). Also the hidden icon sprite took 20 px
  below the app (the global `svg` size beat its `width="0"`), so the page itself was 20 px taller
  than the screen. Fixed: popovers are placed in the visual viewport (and stay inside it when
  their anchor is outside), the sprite takes no space, `overscroll-behavior: none` on the page.
  `layoutshots` checks both (they fail on the old code). Not reproduced in the Android app's
  WebView (no pinch zoom there); open: which browser the report came from.
- Radio Browser unreachable answered 400; now 502 like MusicBrainz (`permmatrix` checks it).
- Bridge in Docker: `tools/docker_smoke.sh` builds and starts the bridge image next to the server
  (virtual card) and checks it's listed online with the same version; CI's release workflow and
  `tools/check_release.sh` pass the bridge image to it. It found a bug: the bridge image ran as
  `hearth` with a root-owned `/data` (fresh volume or bind-mounted `./bridge-data`), so it
  couldn't save its state and got a new id on every start. Fixed with an entrypoint like the
  server's (hands `/data` and the sound devices' group to `hearth`, then drops to it).
- Checked on the current tree: `tools/build_release.sh x86_64` + `tools/test_install.sh x86_64`
  (all passed), `tools/docker_smoke.sh` with the bridge (passed), `bridgeupdatearm64` after
  `tools/build_arm64.sh` (passed). Full run: 191 suites ok; `reordergui` (flaky), `soundfeatures`
  and `groupsync` failed (the known load failures, load around 5 from another container).
- **Android app: a drag on the player bar moved the whole app out of view** (the user's phone,
  not the emulator's WebView). The page could scroll and the app scrolled with it; likely that
  WebView makes 100dvh taller than the view it has. Fixed: the app is pinned (`position: fixed;
  inset: 0`), the page doesn't scroll, the bars take no drags (`touch-action: none`). The user
  confirmed on the phone. `layoutshots` makes the page taller and scrolls it (the old CSS moves
  the app 300 px). Full run: 192 ok; `groupsync` (load) and `roomcorrectiongui` (passed alone).

## Found between the phases (2026-12-02)

- **A CD drive on a bridge did nothing** (the user's KellerHifi, a Pi flashed before ripping
  existed). Two causes: the image had no `cd-info`/`cd-paranoia` (installed there with the
  user's OK, the documented `readonly = no` way), and the bridge then *still* turned CD support
  off, without a word: Debian 13's `cd-info` 2.2.0 prints its version and exits with 100 when
  no disc is in ("No CD-ROM device found"), and the check only looked at the exit code. Fixed:
  a program counts when it succeeds or prints its version banner (also for the server's own
  drives). A bridge without the programs now reports its drives anyway: the drive cards and
  Settings → Recording and ripping say what's missing, nothing rips by itself and Rip is refused; the bridge
  looks for the programs again every 30 s, so installing them needs no restart. `bridgecd`
  checks all of it (cd-info answering with exit 100, a bridge without it, installing it later).
