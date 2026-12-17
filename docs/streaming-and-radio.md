# Streaming and radio

## Internet radio

**Radio** finds stations in the [Radio Browser](https://www.radio-browser.info) directory:

![Radio](images/radio.png)

- **Search** by name; popular stations show before you type.
- The heart keeps a station in your **favourites**.
- Stations play through Hearth, so they work on **every zone**, including synced groups of
  different speakers.
- Song titles the station sends (ICY metadata) show in the player and go into the
  [history](history.md).
- Plain HTTP streams (MP3, AAC, Ogg) work; HLS streams aren't supported.

## TIDAL and Spotify

Hearth can browse the TIDAL and Spotify catalogues next to your own library:

- **Search** finds albums and artists on the services together with your own music.
- **Artist and album pages** for streaming music, marked with the service.
- **Add to library** links a streaming album or artist into your collection; it then shows
  among your albums with a badge.
- **TIDAL plays on Sonos:** the speakers play TIDAL through the account linked in the Sonos
  app, and Hearth shows and controls what plays. The history records it. TIDAL offers no full
  streams to self-built apps, so Hearth's own speakers (sound cards, bridges, phones) can't
  play it.
- **Spotify plays through Hearth.** Hearth is a Spotify Connect speaker: your zones
  appear as devices ("Hearth – Kitchen") in the Spotify app and play on every kind of speaker,
  Sonos included, in sync. Built and tested against stand-ins, but not yet tried with a real
  Spotify account ([plan](../plan/spotify-connect.md)). Spotify no longer plays through the
  Sonos app's account.

### Setting up

Settings → Streaming and radio. Each service needs an app of your own in its developer dashboard:

![Settings → Streaming and radio](images/settings-streaming.png)

- **TIDAL:** create an app at [developer.tidal.com](https://developer.tidal.com) and copy its
  Client ID and Client Secret. Pick the **country** of the catalogue and press **Connect**.
  Hearth checks the credentials; the secret is never shown again.
- **Spotify:** you need Spotify Premium and a free app of your own (up to 5 Spotify users):
  1. Create an app in the [Spotify developer dashboard](https://developer.spotify.com/dashboard),
     with the Web API and the Web Playback SDK.
  2. Add the **Redirect URI** that Settings → Streaming and radio → Spotify shows (it ends in
     `/api/spotify/callback`). Spotify only accepts https addresses there, or
     `http://127.0.0.1`, so open Hearth over https (`https_listen` in `hearth.toml`) to do this.
  3. Copy the app's **Client ID** into Hearth. No secret is needed.
  4. Press **Connect your Spotify account** and log in on Spotify's own page. Hearth never sees
     your password; it keeps a login token in its database, never in `hearth.toml` or logs.

  The catalogue region is your account's own. **Disconnect** logs Hearth out of Spotify.
  **Check access** tries every Spotify call Hearth uses for your library, read-only, and shows
  what Spotify allows your developer app. When Hearth needs permissions your login doesn't have
  yet (after an update), the card says so: press **Log in again**.

### Speakers in the Spotify app

Under **Speakers in the Spotify app** (Settings → Streaming and radio → Spotify), switch on the zones
that should appear in the Spotify app and give each a name. Each one runs Spotify's own player
in a hidden browser on the server (150–250 MB of memory each; on a Raspberry Pi 3, pick one).

- The server needs **Chromium** (with Widevine, which Spotify's player needs) and
  **PipeWire or PulseAudio**. Without them, see `spotify_browser` and `spotify_audio` in the
  [configuration](configuration.md#spotify-devices). Hearth can't ship them: Widevine is
  Google's proprietary software. With Docker, build the small Spotify image yourself
  ([install](install.md#spotify-devices)); it downloads Google Chrome from Google.
- What a device plays arrives as a live input, "Spotify (name)". When Spotify starts playing
  on a device, the zone that holds its speaker switches to it by itself (it follows grouping).
  The zone's queue stays: Spotify goes in before the track that was playing, which carries on
  where it was afterwards ([live inputs](inputs.md#playing-an-input)). When that zone plays
  something else, or someone pauses or stops it, Spotify is paused, so two
  sources never play at once.
- Recording this input is off by default. **Allow recording Spotify** on the same card shows
  Record on the Spotify inputs ([recording](recording-and-ripping.md)). German law allows
  private copies (§ 53 UrhG), but Spotify's terms of use forbid recording: Spotify may close
  the account or block the app's Client ID. The choice is yours.
- With [accounts](users.md), **Spotify plays count for** picks whose history gets what the
  devices play ([history](history.md#people)). Whoever connects the account is set by
  default. Choosing someone also gives them the earlier Spotify plays that belonged to no one.
- The card shows each device's state: starting, in the Spotify app, or what went wrong (for
  example "Premium is needed"). A browser that stops is started again.

### Spotify in your library

Once your account is connected, Hearth shows your Spotify library in its own:

- your **saved albums** under Albums;
- the **artists you follow** under Artists;
- your **playlists** (your own and followed ones) under Playlists;
- your **Liked Songs** as a playlist of their own under Playlists.

Each of them carries the Spotify mark, and the **source filter** (All · Mine · Spotify) on each
page shows them alone or hides them. **Search** shows what of your Spotify library matches
("In your Spotify library") at once, before Spotify's catalogue answers, and has the source
filter too.

- **When Hearth looks:** right after you log in, every 30 minutes, and on **Sync now**
  (Settings → Streaming and radio → Spotify). The card shows how many it found and when it last
  looked.
- **Spotify decides what's in it.** Hearth only reads: what you save or follow in the Spotify
  app shows up with the next sync, and what you remove there disappears. Albums you linked by
  hand stay where they are.
- **Disconnecting** the account empties it.

### Spotify in Hearth's queue

**Play**, **Play next** and **Add to queue** on a Spotify album, playlist, track or your Liked
Songs put its tracks into the zone's queue, like your own music, marked with the Spotify mark.
They mix freely with your own tracks: shuffle, Play next, party mode, Mixes and alarms work on
them, and each counts in the history for whoever queued it.

- **How it plays:** when a Spotify track's turn comes, a Spotify device plays it and the zone
  plays that device's sound. The zone takes its own device if it has one, otherwise any ready
  one (a device's sound can play in any zone), so one device is enough for every zone. Without
  a ready Spotify device, Hearth says so instead of queuing.
- **A device Spotify forgot:** Spotify drops a device that sat idle for a while, without telling
  it. When Spotify answers "Device not found", Hearth connects the device again and starts the
  track once more: the first track after a long break may start a few seconds later. If the
  device doesn't come back within 15 s, Hearth says so; try again a moment later.
- **Gaps:** consecutive Spotify tracks follow each other without a gap (Hearth puts the next one
  into Spotify's own queue shortly before the end). Between Spotify and your own music there is
  a short gap.
- **Pause, seek, skip** work as on your own tracks. After a pause the track starts again where
  it was.
- **One place at a time:** a Spotify account plays in one place at once. A zone that starts a
  Spotify track stops the one another zone played (it pauses and says why), and when you start
  Spotify somewhere else (the phone) the zone pauses too. A group plays to all its speakers.
- **Delay:** like every live input, the sound reaches the speakers about a second after a
  command, about 4 s on Sonos and other network speakers (they get a head start of silence that
  keeps Wi-Fi hiccups away, see [live inputs](inputs.md#playing-an-input)).
- **Spotify tracks are handled like your own:** on album, playlist and Liked Songs pages, in
  search and in your playlists, each row has the heart (a favourite in Hearth; nothing is saved
  in Spotify), **Add to playlist** (Hearth's playlists take Spotify tracks next to your own),
  **Track details** (artist, album, length, with links), **Play next**, **Add to queue** and a
  check box to select several. On a phone they are in the row's ⋯ menu. Saving a queue as a
  playlist keeps its Spotify tracks. Tags and EQ stay for your own files (Hearth has no file
  for a Spotify track).
- Spotify started from the Spotify app on one of Hearth's devices still works as below: the zone
  plays it live and Spotify owns that queue, with Hearth's own queue kept behind it.

### Spotify started from the Spotify app

- **Now Playing and the player bar** show the Spotify track like a library one (title, artist,
  album, cover, position) with a green **Spotify** pill. The **queue** shows Spotify's upcoming
  tracks, read-only (change them in the Spotify app). The listening history counts the tracks.
- **Hearth's controls** work on Spotify: play/pause, next, previous, seeking, shuffle and repeat.
- **Volume:** with **Spotify controls the zone volume** (on by default), the Spotify app's volume
  slider moves the zone's volume and Hearth's volume moves the slider back, within each speaker's volume range.
  Switched off, the slider changes nothing. Either way the music reaches Hearth at full
  level. When Spotify takes over a zone, the zone's volume wins, so nothing starts loud.
- **Move here** (Playlists → Your Spotify) moves what Spotify plays elsewhere (your phone) to
  the current zone's device.

## Keys in Settings → Metadata and recognition

| Key | What for |
|---|---|
| **Discogs** personal access token | Adds Discogs to the [cover search](metadata.md#covers). Make one at discogs.com → Settings → Developers. |
| **AcoustID** API key | Recognising music on line inputs ([inputs](inputs.md#acoustid)). Get one at acoustid.org. |

Keys are stored on the server and never shown again after saving.
