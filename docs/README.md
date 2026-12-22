# Hearth documentation

## Setting up

- [Installing](install.md): Docker (the quickest way), the release archives, the Pi image, and
  the downloads on each release.
- [Versions and releases](releases.md): version numbers, release candidates, verifying downloads.
- [Getting started](getting-started.md): install with Docker, the first-run setup, accounts,
  first music, HTTPS, updating, building from source.
- [Configuration](configuration.md): environment variables, every option in `hearth.toml`
  (optional), the first-run setup.
- [Settings](settings.md): a map of the web app's settings: six groups, the search, a page per speaker.
- [Plugins](plugins.md): installing plugins, the parts built into Hearth you can switch off,
  Milkdrop, Parallax, safe mode.

## Listening

- [Library](library.md): albums, artists, For you, album and artist pages, artwork,
  playlists, favourites, how music came into the library.
- [Mixes, smart playlists and radio](for-you.md): the Mixes plugin's rows on For you, mood mixes,
  radio that keeps going.
- [Search](search.md): the query language and the filter builder.
- [Tags and genres](tags.md): categories, automatic genres, tag pages.
- [Playback](playback.md): the player bar, Now Playing (with visualizers as its background),
  VU meters, the queue, signal path, ReplayGain, sleep timer, alarms, announcements, keyboard
  shortcuts.
- [Zones and grouping](zones.md): zones, groups, transfer, names, sync and calibration,
  volume.
- [EQ](eq.md): parametric EQ per speaker, presets, EQ per album or track.
- [History and reports](history.md): what you played, charts, year in review.
- [Streaming and radio](streaming-and-radio.md): internet radio, TIDAL, and Spotify with your
  speakers as Spotify Connect devices.

## Speakers and devices

- [Speakers](speakers.md): sound cards, Sonos, UPnP, MPD, Google Cast, Snapcast clients,
  browsers, mixed groups.
- [Correction and speaker setup](room-correction.md): room correction filters (parametric
  EQ, convolution), subwoofer crossovers, levels, distances, the level test signal, and
  measuring a room with the Room correction plugin (targets, fitting, importing filters).
- [Bridges](bridges.md): `hearth-bridge` on other Linux machines.
- [Android app](android.md): media controls, the phone as a speaker, sharing phone audio,
  calibration.
- [Raspberry Pi image](pi-image.md): a flashable speaker or server, screens, buttons, knobs and
  remotes.
- [Rotary knob](knob.md): the CrowPanel 1.46" display as a remote on a bridge (a plugin).
- [AI tools (MCP)](ai-mcp.md): letting Claude Desktop, Claude Code, Home Assistant's Assist or
  another MCP client play, search, make playlists and suggest fixes you review (a plugin).
- [Home Assistant](home-assistant.md): the integration (speakers as media players, the media
  browser, announcements and TTS, automations) and Home Assistant's players as Hearth speakers.

## Bringing music in

- [Live inputs](inputs.md): turntables, line ins, a computer's or phone's sound; recognition
  with MPRIS and AcoustID; physical media.
- [Recording and ripping](recording-and-ripping.md): Review, recording and the recording
  editor, CD ripping, import settings.
- [Covers and metadata](metadata.md): covers, editing tracks and albums, writing to files.

## Look and people

- [Appearance](appearance.md): themes, the theme editor, profiles, icons, layout, wave bar.
- [Users and roles](users.md): accounts, roles, permissions, guests, PINs, FreeIPA login and
  single sign-on, tokens, linked apps, party mode, zone limits, activity and pictures, your own EQ, shared listening, the
  change log.

## Under the hood

- [How Hearth works](architecture.md): architecture and feature notes.
- [HTTP API](api.md): the main routes.
- [Development](development.md): building, tests, how features are made.
- [Writing plugins](plugins/README.md): web parts, WebAssembly server parts, hooks, routes,
  plugin databases, examples.

## Not built yet

- **Spotify with a real account:** Spotify Connect is built and tested against stand-ins, but
  hasn't been tried with a real Premium account yet; Spotify devices on bridges are optional
  and not built.
- **Room correction:** generated FIR correction filters, and measuring with the Android app's
  microphone (measuring in a phone's browser works over HTTPS).
- **Home Assistant players** that only take MP3 or AAC: Hearth has no such encoder yet.
- **AirPlay** and **Squeezebox** speakers.

## About the screenshots

The screenshots show a real Hearth library with the theme its owner uses (a Neon Tokyo
variant with a photo wallpaper), plus a few bundled themes. The album "Northern Lights" by The
Quiet Hours was made up for the screenshots, so that something could play. The newer
screenshots (correction, plugins, Home Assistant, activity, change log, Milkdrop) come from a
test server with only that album, made-up people (Alex and Sam), silent virtual speakers and a
stand-in Home Assistant.
