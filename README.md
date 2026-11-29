# Hearth

A local-first music server for your own library. Hearth plays your music in every room, on
many kinds of speakers at once, in sync, controlled from a web app on any phone, tablet or
computer. It runs on your own Linux machine, written in Rust, with no cloud account and no
subscription.

![Hearth's album view](docs/images/albums.png)

## Features

- **Your library, well presented:** albums, artists, covers and artist pictures (from your
  files, or looked up online), album and artist pages with background information, a *For you*
  start page, playlists, favourites.
- **Zones and grouping:** every speaker is a zone; group any of them and they play in
  sample-accurate sync; move the music from room to room.
- **Many kinds of speakers:** sound cards on the server (bit-perfect, with hardware volume),
  other Linux machines with the `hearth-bridge` program, Raspberry Pis, Sonos (with native
  grouping and stereo pairs), UPnP/DLNA renderers, MPD players, Google Cast, Snapcast clients,
  Android phones and any browser.
- **Mixed groups that stay together:** Hearth measures where Sonos and MPD players really are
  and lines them up with its own speakers; a phone calibrates the rest.
- **Search that understands you:** `genre:jazz year:1955..1965 is:hires -tag:christmas`, or
  a filter builder that writes the query for you.
- **Tags and genres:** one shared tag list in your own categories (mood, occasion…), genres
  filled from the files and MusicBrainz, tag pages with pictures and descriptions.
- **Now Playing:** a large cover with a glow that follows the bass, live spectrum, waveform
  seek bar, analog VU meters, a full-window mode for wall screens.
- **Sound quality you can see:** a signal path from file to speaker, ReplayGain (measured when
  the files have none), parametric EQ per speaker and per album or track.
- **Room correction and speaker setup:** measure a room with a microphone, fit a correction
  towards a target curve or import filters (REW, Equalizer APO, AutoEQ, impulse responses),
  set up subwoofers with crossovers, levels, distances and polarity per speaker.
- **Live inputs:** turntables, line ins, a computer's or phone's sound, playable in any zone,
  with the track recognised (media players, phones, AcoustID).
- **Recording and CD ripping:** record a record side and cut it into named tracks, or rip CDs
  checked against AccurateRip, then review and import into your library.
- **Metadata editing:** fix names, numbers and covers, several tracks at once, with an
  optional write-back to the files.
- **History and reports:** what you played, top lists, when you listen, a year in review.
- **People:** accounts with roles and permissions, guests, PIN login for shared screens,
  per-person favourites, history and EQ, party mode with fair requests and votes, limits per
  speaker (highest volume, quiet hours), listening together, an activity feed and a change log
  with undo.
- **Make it yours:** about 30 themes, a theme editor, layout presets, icon sets, wave themes,
  appearance profiles per device.
- **Radio and streaming:** internet radio on every zone; TIDAL and Spotify catalogues. TIDAL
  plays on Sonos; with Spotify Connect your speakers appear in the Spotify app (Premium and your
  own Spotify developer app; still to be tried with a real account).
- **Raspberry Pi image:** flash a card and a Pi becomes a speaker with a touch screen, buttons,
  a volume knob and an IR remote, or the Hearth server itself.
- **Home Assistant:** every speaker as a media player, your library in its media browser,
  announcements and text-to-speech on Hearth speakers, and Home Assistant's own players as
  Hearth speakers.
- **Plugins:** add pages, buttons, Now Playing visualizers (Milkdrop, with the community
  presets, also as the Now Playing background) and server parts in WebAssembly, with
  permissions an admin approves; parts of Hearth you don't use can be switched off
  ([plugins](docs/plugins.md), [writing plugins](docs/plugins/README.md)).
- **A rotary knob with a screen:** the CrowPanel 1.46" display on a bridge's USB port shows the
  volume, a VU meter and what plays, controls its zone, and can drive the bridge's screen
  (a plugin; see [the knob](docs/knob.md)).
- **AI tools of your choice (MCP):** Claude Desktop, Claude Code, Home Assistant's Assist or
  another MCP client can play, search, make playlists and suggest library fixes that wait in
  Review until you accept them; Hearth itself calls no AI service (a plugin; see
  [AI tools](docs/ai-mcp.md)).

| Now Playing | Zones |
|---|---|
| ![Now Playing](docs/images/now-playing.png) | ![Zones](docs/images/zones.png) |
| **An album** | **Signal path** |
| ![An album](docs/images/album.png) | ![Signal path](docs/images/signal-path.png) |
| **Recording editor** | **History** |
| ![Recording editor](docs/images/recording-editor.png) | ![History](docs/images/history-overview.png) |

## Getting started

You need a Linux machine, Rust 1.85 or newer and the ALSA development files
(`libasound2-dev` and `pkg-config` on Debian/Ubuntu).

```sh
git clone https://github.com/RomanoZumbe/Hearth.git
cd Hearth
cargo build --release

cp hearth.example.toml hearth.toml     # set music_dirs to your music folders
./target/release/hearth
```

Open **http://&lt;server&gt;:9330** in a browser. Hearth scans your music, finds the speakers on
your network and is ready to play. To set up accounts, create the first admin in
**Settings → Users**.

[Getting started](docs/getting-started.md) covers it step by step, including running Hearth as
a service and HTTPS. [Configuration](docs/configuration.md) explains every option.

### More speakers

- **Sonos, UPnP, MPD and Google Cast** speakers on your network appear by themselves.
- **Another Linux machine** with speakers: run the bridge there.

  ```sh
  ./target/release/hearth-bridge --name "Kitchen"     # finds the server by itself
  contrib/systemd/install.sh bridge "--name Kitchen"  # or as a service
  ```

  Then switch its sound cards on in Settings → Devices ([bridges](docs/bridges.md)).
- **A Raspberry Pi 3/4/5:** build the card image with `tools/pi-image/build.sh`, flash it, and
  set the name (and optionally the DAC, screen and buttons) in `hearth.txt` on the card
  ([Pi image](docs/pi-image.md)).
- **An Android phone:** install the app from `android/` for media controls, the phone as a
  speaker and sharing its audio ([Android app](docs/android.md)).
- **Any browser:** Settings → This Browser → *Use this browser as a speaker*.

## Using it

- **Play:** pick a zone with the zone button at the bottom right, open an album and press
  **Play**. *Play next* and *Add to queue* add to what's playing.
- **Group speakers:** open the zone panel (the zone button) or the Zones page, press **Group**
  and pick the speakers. **Transfer** moves the music to another zone.
- **Search:** press `/` and type. Try `artist:"miles davis" year:<1960` or
  `genre:rock is:hires` ([search](docs/search.md)).
- **Now Playing:** click the cover in the player bar. `F` fills the window, `V` shows VU
  meters.
- **Live inputs:** the Inputs page plays a turntable, a line in or a computer's sound in any
  zone; the red button records it into Review ([recording](docs/recording-and-ripping.md)).
- **EQ:** the EQ page shapes the sound of each speaker over the live spectrum
  ([EQ](docs/eq.md)).
- **Look:** Settings → Appearance for themes and the theme editor, Settings → Layout for what
  is shown where ([appearance](docs/appearance.md)).

## Documentation

The full documentation is in [`docs/`](docs/README.md):

| | |
|---|---|
| **Setting up** | [Getting started](docs/getting-started.md) · [Configuration](docs/configuration.md) · [Settings](docs/settings.md) · [Plugins](docs/plugins.md) |
| **Listening** | [Library](docs/library.md) · [Search](docs/search.md) · [Tags](docs/tags.md) · [Playback](docs/playback.md) · [Zones](docs/zones.md) · [EQ](docs/eq.md) · [History](docs/history.md) · [Streaming and radio](docs/streaming-and-radio.md) |
| **Devices** | [Speakers](docs/speakers.md) · [Correction and speaker setup](docs/room-correction.md) · [Bridges](docs/bridges.md) · [Android app](docs/android.md) · [Raspberry Pi image](docs/pi-image.md) · [Rotary knob](docs/knob.md) · [Home Assistant](docs/home-assistant.md) · [AI tools (MCP)](docs/ai-mcp.md) |
| **Bringing music in** | [Live inputs](docs/inputs.md) · [Recording and ripping](docs/recording-and-ripping.md) · [Covers and metadata](docs/metadata.md) |
| **Look and people** | [Appearance](docs/appearance.md) · [Users and roles](docs/users.md) |
| **Under the hood** | [How Hearth works](docs/architecture.md) · [HTTP API](docs/api.md) · [Development](docs/development.md) · [Writing plugins](docs/plugins/README.md) |

## Development

```sh
cargo test           # unit tests
tests/run.sh         # unit tests, then API and UI suites against real servers (silent, with fakes)
```

See [development](docs/development.md) and [`tests/README.md`](tests/README.md).

## License

Hearth is released under the [MIT License](LICENSE). Bundled third-party pieces keep their own
licenses: the Lucide icons (`web/icons/LICENSE-lucide`) and the Neon Tokyo theme's font
(`themes/neon-tokyo/LICENSE-font.txt`).
