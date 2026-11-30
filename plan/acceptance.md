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
| Zero-config start (no hearth.toml, `HEARTH_*` only), data folder | getting-started#first-start, configuration#environment-variables, release ph2 | `setup` | open | | |
| First-run wizard (admin, name, music folders, folder browser) | getting-started#first-start, configuration#first-run-setup, `/api/setup/*`, `/api/library/folders`, `/api/library/browse` | `setup`, `setupgui`, `e2eflow` | open | M11 | |
| Accounts on first start | getting-started#accounts | `users`, `setupgui` | open | | |
| Play something / add speakers (getting started path) | getting-started#play-something, #add-more-speakers | `e2eflow`, `zones` | open | M11 | |
| HTTPS (self-signed, own cert, bad cert) | getting-started#https-optional | `https`, `httpsbad`, `thisbrowsergui` | open | | |
| Building from source, user service (systemd units) | getting-started#building-from-source, #as-a-user-service | CI build; `contrib/systemd` by hand | open | M11 | |
| Updating (per install type) | getting-started#updating, install#updating | `updates` (steps per type) | open | M11 | |
| Docker image, compose file, options, limits | install#docker (all subsections) | `tools/docker_smoke.sh` | open | M11 | |
| Sound cards and CD drives in Docker | install#sound-cards-cd-drives | manual | open | M11 | needs devices passed in |
| Bridge in Docker | install#a-bridge-in-docker | `tools/docker_smoke.sh` | open | | |
| Building the image yourself | install#building-the-image-yourself | `tools/docker_smoke.sh` (builds it) | open | | |
| Release archives (Linux), installer | install#release-archives-linux, releases#release-archives | `tools/test_install.sh`, `check_release` | open | M11 | |
| Versions, release vs development builds | releases#what-the-numbers-mean | `unit` (`version`), CI `tools/check_versions.sh` | open | | |
| Compatibility (protocol, plugin API) | releases#compatibility | `bridgeprog`, `plugins`, Settings → About in `setupgui` | open | | |
| Changelog (git-cliff) | releases#the-changelog | phase 5 (docs pass) | open | | |
| Making a release, release candidates, dry run, contents | releases#making-a-release (subsections) | `check_release` (v0.9.0-rc.1 assets) | open | | release workflow itself ran for rc.1 |
| Verifying a download (SHA256SUMS, attestations) | releases#verifying-a-download | `check_release` | open | | |
| Android release key, Docker images' visibility | releases#the-android-release-key, #the-docker-images-visibility | `check_release` (image pull) | open | | |
| Update notice (Settings → About, check now, daily check off) | releases#update-notice, release ph7, `/api/updates*` | `updates`, `setupgui` | open | M11 (3 checks in finalization "Release plan phase 7") | |
| Bridge builds from the server's release, SHA256SUMS checked | releases#bridge-updates, release ph7, `/api/bridge-builds`, `/bridge/{arch}/hearth-bridge` | `updates`, `bridgeupdate`, `bridgeupdatearm64` | open | M2 | |
| Upgrade from 0.9.0-rc.1 (migrations, nothing lost, settings apply) | finalization "Upgrade path" | `upgrade` | open | | new check |
| CI green on main | release ph5 | GitHub Actions | open | | |

## 2. Library

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Scanning, rescans, watched folders, `rescan_minutes` | library#rescanning, `/api/library/scan`, `/api/library/stats` | `library`, `persist` | open | M1 | |
| Albums grid, sort, filter | library#albums, `/api/albums` | `librarygui`, `client`, `e2ecrawl` | open | M1 | |
| For you (start page) | library#for-you, `/api/foryou` | `foryou`, `foryougui` | open | | |
| An album page, track list | library#an-album, `/api/albums/{id}`, `/details`, `/info` | `librarygui`, `albumheadgui`, `details` (ONLINE) | open | | |
| Selecting several tracks | library#selecting-several-tracks | `librarygui`, `metamultigui` | open | | |
| Compilations and featured artists | library#compilations-and-featured-artists, `/api/artists/{id}/appearances` | `library` | open | | |
| Artists, artist page, info and news | library#artists, `/api/artists*` | `library`, `librarygui`, `reorder` (pictures) | open | | |
| Artwork (embedded, folder, online) | library#artwork, `/api/albums/{id}/art` | `covers`, `coversgui` | open | | |
| Playlists (make, edit, reorder, owners, private/shared/collaborative, save queue) | library#playlists, `/api/playlists*` | `library`, `reorder`, `reordergui`, `collab`, `collabgui`, `e2eflow` | open | M1 | |
| Favourites | library#favourites, `/api/favorites*` | `foryou`, `foryougui` | open | | |
| How music came into the library (provenance) | library#how-music-came-into-the-library | `drafts`, `ripping` | open | | |
| Linked streaming items in the collection | streaming-and-radio, `/api/library/linked*` | `services` | open | | |

## 3. Search

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Search box, fields, comparisons, ranges, combining | search#fields, #comparisons-and-ranges, #combining, #examples, `/api/search`, `/api/query` | `query`, `searchgui`, `serverarm64` | open | | |
| The filter builder | search#the-filter-builder | `searchgui` | open | | |
| Plugin search results | `/api/search?plugins_only` | `pluginsearchgui` | open | | |
| Sound features: tempo, key, energy, moods (`mood:`, `energy:`) | autoplaylists ph1 | `soundfeatures`, `analysis`, `analysisgui`, `unit` (`features`, `moods`, `library::query`) | open | finalization "Sound features" (BPM/key on 5–10 tracks, mood searches, speed, Pi) | |

## 4. Playback

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Player bar | playback#the-player-bar | `client`, `zonectlgui`, `e2ecrawl` | open | M1 | |
| Keyboard shortcuts | playback#keyboard-shortcuts | `client` | open | | |
| Now Playing (colours, VU, art) | playback#now-playing, appearance#now-playing | `npcolorsgui`, `vugui`, `vujs` | open | M1 | |
| The queue (add, next, replace, remove, move, clear, by item id) | playback#the-queue, `/api/zones/{id}/queue*` | `zones`, `reorder`, `reordergui`, `collab`, `e2eflow` | open | M1 | |
| Signal path | playback#signal-path, `/api/zones/{id}/sync` | `signalpath`, `signalpathgui` | open | M1 | |
| ReplayGain (track/album, preamp) | playback#replaygain, `/api/settings/playback` | `library`, `client` | open | | |
| Sleep timer | playback#sleep-timer, `/api/zones/{id}/sleep` | `timers`, `timersgui` | open | | |
| Alarms (fade-in, test) | playback#alarms, `/api/alarms*` | `timers`, `timersgui` | open | | |
| Recording from the player | playback#recording | `recording`, `recordinggui` | open | M6 | |
| Persisted state across restarts and crashes | (zones, queues) | `persist`, `rangeapi` | open | | |
| Streams (`/stream/{file}`), formats incl. FLAC | speakers | `flac`, `netbuffer` | open | | |
| Up next / your song is up next | users#activity | `upnextgui`, `activity` | open | M4, M5 | |
| Playback fine-tuning: buffer per speaker, Auto | playback-tuning ph1–2, speakers#buffer-per-speaker, `/api/outputs/{id}/buffer` | `buffering`, `netbuffer`, `unit` (`buffering`) | open | finalization "Playback fine-tuning" (Auto on Wi-Fi Sonos, Fast on wired bridge) | |
| Peak limiter, loudness-matched EQ and correction | playback-tuning ph3–4, eq#level | `leveling`, `unit` (`correction::limiter`, `loudness`) | open | finalization "Playback fine-tuning" (equally loud by ear, signal path limiter) | |

## 5. Zones, grouping, sync, volume

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| The Zones page | zones#the-zones-page | `zones`, `e2ecrawl` | open | M1 | |
| The zone panel | zones#the-zone-panel | `zonectlgui` | open | | |
| Grouping, ungroup, split, transfer | zones#grouping, `/api/zones/{id}/group` etc. | `zones`, `groupsync`, `e2eflow` | open | M1 | |
| Names and icons | zones#names-and-icons | `zones`, `announcegui` | open | | |
| Staying in sync (measured clocks, drift) | zones#staying-in-sync | `groupsync`, `groupsyncgui`, `snapcast` | open | M1 | `groupsync` is load-sensitive |
| Calibrating with a phone | zones#calibrating-with-a-phone, `/api/outputs/{id}/calibration*` | `calibrate` | open | M4 | |
| Fine-tuning by ear (sync offset) | zones#fine-tuning-by-ear, `/api/outputs/{id}/sync-offset` | `calibrate`, `groupsyncgui` | open | | |
| Volume, volume range, mute, device volume | zones#volume, `/api/outputs/{id}/volume`, `/range` | `range`, `rangeapi`, `volume` | open | M1 | |
| Zone snapshot and restore | `/api/zones/{id}/snapshot`, `/restore` | `links` | open | | |

## 6. Speakers by kind

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Sound cards on the server | speakers#sound-cards-on-the-server | `inputs`, `volume`, `bridgesgui` (fake devices) | open | | |
| Sonos (discovery, grouping, pairs, watchdog) | speakers#sonos, `/api/sonos/*` | `services`, `pair`, `signalpath`, `groupsync` | open | M1 | real Sonos only by you |
| Other UPnP/DLNA renderers | speakers#other-upnpdlna-renderers | `netbuffer`, `health`, `buffering` | open | | |
| MPD players | speakers#mpd-players | `mpd`, `range` | open | | |
| Google Cast | speakers#google-cast | `cast` | open | | local group |
| Snapcast clients | speakers#snapcast-clients, `/api/settings/snapcast` | `snapcast`, `snapcastgui` | open | | |
| Home Assistant players | speakers#home-assistant-players | `haoutputs` | open | M9 | |
| Browsers as speakers | speakers#browsers, `/api/endpoint` | `webendpoint`, `webplayer`, `thisbrowsergui` | open | | |
| Mixed groups | speakers#mixed-groups | `groupsync` | open | M1 | |
| Correction and speaker setup | speakers#correction-and-speaker-setup | see §15 | open | | |
| Virtual outputs | speakers#virtual-outputs | every suite (`null_outputs`) | open | | |
| Device health (dropouts, reconnects) | (health) | `health` | open | | |

## 7. Bridges

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing and running, options | bridges#installing, #running, #options | `bridgeprog`, `bridgearm64` | open | M2 | |
| Setting it up in Hearth (cards, inputs, names, formats) | bridges#setting-it-up-in-hearth, `/api/bridges*` | `bridge`, `bridgesgui`, `parity` | open | M2 | |
| What's playing on the machine (system audio + MPRIS title) | bridges#whats-playing-on-the-machine | `capture`, `localmedia` | open | M2 (blade) | |
| A screen (kiosk) | bridges#a-screen, `/api/bridges/{id}/display` | `kiosk`, `kioskgui`, `screen`, `kioskarm64` | open | M2 | |
| Buttons, knob and remote | bridges#buttons-knob-and-remote, `/api/bridges/{id}/controls` | `controls`, `controlsarm64` | open | M3 | |
| CD drives on bridges | bridges#cd-drives | `bridgecd`, `bridgecdarm64` | open | M6 | |
| Updates from the server | bridges#updates, `/api/bridges/{id}/update` | `bridgeupdate`, `bridgeupdatearm64` | open | M2 | |
| Restart and shut down | bridges#restart-and-shut-down, `/api/bridges/{id}/power` | `screen` | open | | |
| Coming from hearth-endpoint (alias) | bridges#coming-from-hearth-endpoint | `flac` (`hearth-endpoint`) | open | | |
| Portable bridge build | tools/build_bridge_portable.sh | by hand | open | | not re-run |

## 8. Pi image and kiosk

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Getting/building the image, putting it on a card | pi-image#getting-the-image, #building-it-yourself, #putting-it-on-a-card | `piimage` (first-boot scripts); image build needs privileged Docker | open | M12 | |
| A screen, kiosk | pi-image#a-screen | `kiosk`, `kioskgui`, `kioskarm64` | open | M12 | |
| Buttons, knob and IR remote | pi-image#buttons-knob-and-ir-remote | `controls`, `controlsarm64` | open | M3 | |
| Updates and power | pi-image#updates-and-power | `bridgeupdatearm64`, `screen` | open | M2 | |
| As the Hearth server | pi-image#as-the-hearth-server | `serverpi`, `serverarm64` | open | M12 | |
| CD ripping and recording on the Pi | pi-image#cd-ripping-and-recording | `bridgecdarm64` | open | M6 | |
| Read-only system | pi-image#read-only-system | `piimage` | open | M12 | |

## 9. Android

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| What it does (zones, now playing, notification, widget) | android#what-it-does | Android unit tests; `appmediagui`, `recognizephone` | open | M4 | |
| Installing, building it yourself | android#installing, #building-it-yourself, `/app/hearth.apk`, `/api/app` | gradle build; `setup` (`/api/app`) | open | M4 | |
| First start (server discovery, login, device token) | android#first-start, `/api/me/device` | `users` (`/api/me/device`) | open | M4 | |
| Phone as a speaker, sharing its audio | android, settings App tab | `webendpoint` (protocol), Android unit tests | open | M4 | |
| Your song is up next (phone notification) | users#activity | `activity`, `upnextgui` | open | M4 | |
| Limits | android#limits | docs only | not applicable | | |

## 10. Browser speaker

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| This browser as a speaker (Settings → This Browser) | speakers#browsers, browser-endpoint plan | `webendpoint`, `webplayer`, `thisbrowsergui` | open | M1 (optional) | |

## 11. Inputs, recording, ripping, Review

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Kinds of inputs, enabling and naming | inputs#kinds-of-inputs, `/api/inputs*` | `inputs`, `inputsgui` | open | M6 | |
| Playing an input | inputs#playing-an-input, `/api/zones/{id}/input` | `inputs`, `capture`, `inputsviewgui` | open | M6 | |
| Physical media | inputs#physical-media, `/api/media*` | `media`, `mediagui` | open | | |
| What plays on an input (recognition) | inputs#what-plays-on-an-input, `/api/recognition` | `recognize`, `recognizegui`, `recognizephone` | open | M6 | |
| AcoustID | inputs#acoustid | `acoustid`, `acoustidgui` | open | | |
| Recently heard (history of inputs) | inputs#recently-heard, `/api/history*` | `history`, `historygui` | open | | |
| Recording, tracks and names, the recording editor | inputs#recording, recording-and-ripping#recording (subsections), `/api/inputs/{id}/record`, `/api/recordings` | `recording`, `recordinggui`, `draftedit`, `drafteditgui` | open | M6 | |
| Ripping CDs (AccurateRip, MusicBrainz) | recording-and-ripping#ripping-cds, `/api/rips*` | `ripping`, `rippinggui`, `bridgecd` | open | M6 | |
| Review (drafts: edit, cover, MusicBrainz, import, discard) | recording-and-ripping#review, `/api/drafts*` | `drafts`, `draftsgui`, `wasmhooks`, `e2eflow` (opens Review) | open | M6 | |
| Settings → Import | recording-and-ripping#settings--import, `/api/settings/import`, `/recording`, `/ripping` | `drafts`, `recording`, `ripping` | open | | |

## 12. Metadata, covers, tags

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Covers (search, pick, upload, restore, versions, reject) | metadata#covers, `/api/albums/{id}/cover*`, `/api/covers/*` | `covers`, `coversgui` | open | | |
| Editing a track | metadata#editing-a-track, `/api/tracks/{id}/meta` | `metaedit`, `metaeditgui` | open | | |
| Editing an album | metadata#editing-an-album, `/api/albums/{id}/meta` | `metaedit`, `metaeditgui` | open | | |
| Editing several tracks at once, MusicBrainz releases | metadata#editing-several-tracks-at-once, `/api/tracks/meta*`, `/api/musicbrainz/*` | `metamulti`, `metamultigui` | open | | |
| Writing to files | metadata#writing-to-files, `/api/tracks/write*` | `writeback`, `writebackgui` | open | | |
| Tags and genres (categories, genres fill themselves, tagging, tags view, tag page, Settings → Tags) | metadata#tags-and-genres, tags.md (all sections), `/api/tags*` | `tags`, `tagsgui`, `tagextras`, `tagextrasgui` | open | | |
| Suggestions (Review → Suggestions) | ai-mcp, `/api/suggestions*` | `suggestions` | open | finalization "AI through MCP" 4 | |

## 13. History and reports

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Played (plays, settings, delete) | history#played, `/api/plays*` | `plays`, `playsgui` | open | | |
| Reports | history#reports, `/api/reports/{kind}` | `reports`, `reportsgui` | open | | |
| Year in review | history#year-in-review | `yeargui` | open | | |
| People (statistics per person) | history#people, `/api/people` | `people`, `peoplegui` | open | M5 | |
| Listening together in history | history#listening-together | `sessions` | open | M5 | |

## 14. EQ

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| The EQ page (per speaker) | eq#the-eq-page, `/api/outputs/{id}/eq` | `eq`, `eqapi`, `e2eflow` | open | M1 | |
| Level, peak limiter | eq#level-equally-loud-with-and-without-the-eq, #the-peak-limiter | `leveling` | open | finalization "Playback fine-tuning" | |
| Your own presets | eq#your-own-presets, `/api/eq/presets*` | `eqpresets`, `eqpresetsgui` | open | | |
| EQ per album or track | eq#eq-per-album-or-track, `/api/eq/assignments*` | `eqassign`, `eqassigngui` | open | | |
| Your own EQ (accounts) | eq#your-own-eq-accounts, users#your-own-eq | `eqown`, `eqowngui` | open | M5 | |
| Spectrum | `/api/zones/{id}/spectrum` | `eqapi` | open | | |

## 15. Room correction

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Level, parametric EQ per channel | room-correction#level, #parametric-eq, `/api/outputs/{id}/correction` | `correction`, `correctiongui` | open | M7 | |
| Convolution (FIR upload) | room-correction#convolution, `/api/outputs/{id}/correction/fir` | `fir` | open | | |
| Speaker setup (what the speaker is, per channel), test signal | room-correction#speaker-setup (subsections), `/api/outputs/{id}/test-tone` | `speakersetup`, `correctiongui` | open | M7 | |
| Measuring and correcting (plugin): measuring, target, importing | room-correction#measuring-and-correcting (subsections) | `roomcorrection`, `roomcorrectiongui` | open | M7 | |
| Room correction API | room-correction#api | `roomcorrection`, `check_api_docs` | open | | |
| Generated FIR, Android microphone | roomcorrection ph8 | not built | not applicable | | "Not built yet" |

## 16. Users and permissions

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Without accounts: open, shared key | users#without-accounts | `auth`, `login`, `usersupgrade` | open | | |
| Accounts, roles | users#accounts, `/api/users*` | `users`, `usersgui` | open | M5 | |
| Logging in: passwords, slow-down, lockout, PIN, guests, guest networks | users#logging-in, `/api/login`, `/api/logout` | `users`, `usersaway`, `login`, `e2eflow` | open | M5 | |
| Settings → Users: people, permissions, zone limits, device tokens | users#settings--users-admins, `/api/permissions`, `/api/devices*` | `users`, `usersgui`, `permissions`, `permissionsgui` | open | M5 | |
| Settings → Account: picture, colour, password, PIN, sessions, API tokens, up-next switch | users#settings--account-everyone, `/api/me*` | `users`, `usersgui`, `activity` | open | M5 | |
| Devices (bridges, kiosks, the app) | users#devices | `users`, `kiosk` | open | | |
| What's per person | users#whats-per-person | `foryou`, `people`, `collab`, `eqown` | open | M5 | |
| Permission table: every route × role | users (tables), permissions plan | `permissions`, `permissionsgui`, `permmatrix` | open | M5 | |
| Settings tabs by role | settings#who-may-change-what | `e2ecrawl`, `pluginstabsgui` | open | | |
| Access settings (guests on/off) | `/api/settings/access` | `users` | open | | |

## 17. Party, sessions, activity, change log

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Party mode and requests | users#party-mode, `/api/zones/{id}/party*` | `party`, `partygui` | open | M5 | |
| Zone limits (may control, highest volume, quiet hours) | users#zone-limits, `/api/zone-limits` | `zonelimits`, `zonelimitsgui` | open | M5 | |
| Activity feed, pictures | users#activity, `/api/activity`, `/api/users/{id}/avatar`, `/api/me/avatar` | `activity`, `activitygui` | open | M5 | |
| Shared listening | users#shared-listening, `/api/zones/{id}/listen` | `sessions`, `sessionsgui` | open | M5 | |
| Change log with undo | users#change-log, `/api/changelog*` | `changelog`, `changeloggui` | open | M5 | |

## 18. Themes, layout, appearance

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Themes (folder themes, variants, assets) | appearance#themes, `/api/themes*` | `themes`, `themeassets` | open | | |
| Making your own theme (editor, import/export, wallpaper) | appearance#making-your-own-theme | `themeeditorgui` | open | | |
| Appearance profiles | appearance#appearance-profiles, `/api/appearance/profiles*` | `profilesgui` | open | | |
| Icons | appearance#icons | `iconsgui` | open | | flaky |
| Layout (presets, sidebar, bars, cards, start page) | appearance#layout | `layout`, `layoutgui`, `cardsgui`, `layoutshots` | open | | |
| The wave bar, wave themes, editor | appearance#the-wave-bar, `/api/waves*` | `wavejs`, `wavegui`, `waveeditorgui`, `waves` | open | | |
| Now Playing (display, colours) | appearance#now-playing | `npcolorsgui`, `vugui` | open | | |
| Phones (bottom bar, layout) | appearance#phones | `layoutshots` | open | M4 | |
| Every page and Settings tab renders in a real browser, four roles | finalization "Every page and tab renders" | `e2ecrawl` | open | | new check |

## 19. Plugins

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing a plugin (upload, approve permissions, settings, who may use, remove, safe mode) | plugins#installing-a-plugin-admins, `/api/plugins*` | `plugins`, `pluginsgui`, `pluginsafegui`, `e2eflow` | open | | |
| Frontend extension points (pages, slots, visualizers, track actions, settings, events, zone, live audio, storage, kiosk, UI helpers) | plugins/frontend-api (all sections), `/api/plugins/{id}/storage*`, `/plugins/{id}/*` | `pluginpointsgui`, `plugins`, `pluginstabsgui` | open | | |
| Manifest (top level, permissions, frontend, backend, devices, storage, settings) | plugins/manifest (all sections) | `plugins`, `wasmplugins` | open | | |
| WASM backends: exports, host functions, events, hooks, routes, limits and faults | plugins/backend (all sections), `/api/plugins/{id}/r/*` | `wasmplugins`, `wasmhooks` | open | | |
| Plugin databases (migrations, queries, reading the library, limits, removal) | plugins/database (all sections) | `wasmhooks`, `mixes` | open | | |
| For you rows from plugins | plugins/backend#for-you-rows, `/api/foryou/plugins*` | `mixes`, `mixesgui`, `mixesha` | open | | |
| Getting started (web plugin, server part in Rust) | plugins/getting-started (all sections) | `plugins` (links example), `wasmplugins` | open | | |
| Example plugins: Links, ListenBrainz, Ratings | plugins/examples#links, #listenbrainz, #ratings | `plugins`, `wasmplugins`, `wasmhooks` | open | | |
| Built into Hearth (built-in plugins switched off and on) | plugins#built-into-hearth | `builtins`, `builtinsgui` | open | | |
| USB devices on bridges (serial passthrough, flashing) | plugins#usb-devices-on-bridges, plugins/backend#usb-serial-devices-on-bridges, `/api/serial` | `serialbridge`, `serialbridgearm64` | open | M3 | |
| Measuring speakers (plugin API) | plugins#measuring-speakers | `roomcorrection` | open | | |
| Milkdrop (view, Now Playing background, presets) | plugins#milkdrop, plugins/examples#milkdrop | `milkdropgui` | open | M8 | |
| Knob: what it does, setting up, settings | knob#what-it-does, #setting-it-up, #settings, plugins/examples#knob | `knob`, `tools/knob/test_device.py` (needs the knob) | open | M3 | |
| Knob firmware updates, flashing by hand | knob#firmware-updates, #flashing-by-hand-and-the-factory-firmware | `serialbridge`, `knob` | open | M3 | |
| Knob driving the screen (kiosk navigation) | knob#driving-the-screen | `knobnavgui` | open | M3 | |
| Mixes plugin: your mixes, moods, smart playlists, playing, radio, outside the web app | for-you.md (all sections), plugins#mixes | `mixes`, `mixesgui`, `mixesha`, `knob` | open | finalization "For You and the Mixes plugin" | |
| AI tools (MCP): what it can do, connecting, who it acts as, admin settings | ai-mcp.md (all sections) | `mcp`, `suggestions` | open | finalization "AI through MCP" 1–6 | |
| Switching a plugin on in a real browser | finalization main flows 9 | `e2eflow` | open | | |

## 20. Streaming and radio

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Internet radio (Radio Browser, favourite stations, play on any zone) | streaming-and-radio#internet-radio, `/api/radio/*`, `/api/zones/{id}/radio` | `services` | open | | |
| TIDAL: setting up, catalog, play on Sonos | streaming-and-radio#tidal-and-spotify, `/api/services*`, `/api/zones/{id}/play_service` | `services` | open | | |
| Spotify account login (PKCE), tokens | streaming-and-radio#setting-up, `/api/spotify*` | `spotify` | open | M10 | real account not tried |
| Speakers in the Spotify app (devices) | streaming-and-radio#speakers-in-the-spotify-app | `spotifydevices`, `spotifygui` | open | M10 | |
| Spotify in Hearth (zone follows, controls, play from Hearth) | streaming-and-radio#spotify-in-hearth, `/api/zones/{id}/spotify/*` | `spotifyplay`, `spotifyplaygui` | open | M10 | |
| Other keys (Discogs, AcoustID, silence) | streaming-and-radio#other-keys-in-settings--streaming, `/api/settings/discogs` | `covers`, `acoustid` | open | | |
| Playing an address (URL) | `/api/zones/{id}/url` | `links` | open | | |

## 21. Home Assistant

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Installing the integration (HACS) | home-assistant#installing-the-integration | manual | open | M9 | |
| Linking (link requests, approve, tokens, reauth) | home-assistant#linking, `/api/links*`, `/api/linked/{id}` | `links`, `linksgui`, `halogin` | open | M9 | |
| What you get (players, media browser, services, sensors, events) | home-assistant#what-you-get-in-home-assistant | `ha`, `mixesha` | open | M9 | |
| Announcements and TTS from HA | home-assistant#announcements-and-text-to-speech | `ha` (`test_announce`), `announce` | open | M9 | |
| HA's players as Hearth speakers | home-assistant#home-assistants-players-as-hearth-speakers, `/api/homeassistant*` | `haoutputs` | open | M9 | |
| Switching it off (built-in plugin) | home-assistant#switching-it-off | `builtins` | open | | |

## 22. Announcements

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Announcements (duck/pause, chime, volume, limits) | playback#announcements, configuration#announcements, `/api/zones/{id}/announce` | `announce` | open | M9 | |
| A zone's announcement settings | `/api/zones/{id}/announce/settings` | `announce`, `announcegui` | open | | |

## 23. API and configuration

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| HTTP API table matches the routes | api.md | `check_api_docs` | open | | new check |
| WebSocket `/api/ws` | api.md | `client`, `zones` | open | | |
| Configuration keys and `HEARTH_*` variables documented | configuration.md (all sections) | `check_config_docs` | open | | new check |
| A complete example config | configuration#a-complete-example, `hearth.example.toml` | `check_config_docs` | open | | |
| Development docs (building, tests) | development.md | phase 5 | open | | |
| Architecture notes | architecture.md | phase 5 | open | | |
| Long run: memory, threads, fds, dropouts | finalization "Long run" | `soak` | open | | new check, not in CI |

## 24. Hearth on Windows

| Feature | Source | Check | Status | Manual | Notes |
|---|---|---|---|---|---|
| Platform layer, Windows server/bridge, MSI, CD reader | plan/windows.md | branch `windows` | not applicable | finalization "Hearth on Windows" (on a Windows PC) | not merged into main; checked when the branch is |
