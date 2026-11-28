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
- **Spotify plays through Hearth.** Hearth is becoming a Spotify Connect speaker: your zones
  appear as devices ("Hearth – Kitchen") in the Spotify app and play on every kind of speaker,
  Sonos included, in sync. This is being built
  ([plan](../plan/spotify-connect.md)): the account login and the devices exist, but they
  haven't been tried with a real Spotify account yet. Showing what they play in Now Playing,
  their controls, and starting Spotify from Hearth's own pages follow. Spotify no
  longer plays through the Sonos app's account.

### Setting up

Settings → Streaming. Each service needs an app of your own in its developer dashboard:

![Settings → Streaming](images/settings-streaming.png)

- **TIDAL:** create an app at [developer.tidal.com](https://developer.tidal.com) and copy its
  Client ID and Client Secret. Pick the **country** of the catalogue and press **Connect**.
  Hearth checks the credentials; the secret is never shown again.
- **Spotify:** you need Spotify Premium and a free app of your own (up to 5 Spotify users):
  1. Create an app in the [Spotify developer dashboard](https://developer.spotify.com/dashboard),
     with the Web API and the Web Playback SDK.
  2. Add the **Redirect URI** that Settings → Streaming → Spotify shows (it ends in
     `/api/spotify/callback`). Spotify only accepts https addresses there, or
     `http://127.0.0.1`, so open Hearth over https (`https_listen` in `hearth.toml`) to do this.
  3. Copy the app's **Client ID** into Hearth. No secret is needed.
  4. Press **Connect your Spotify account** and log in on Spotify's own page. Hearth never sees
     your password; it keeps a login token in its database, never in `hearth.toml` or logs.

  The catalogue region is your account's own. **Disconnect** logs Hearth out of Spotify.

### Speakers in the Spotify app

Under **Speakers in the Spotify app** (Settings → Streaming → Spotify), switch on the zones
that should appear in the Spotify app and give each a name. Each one runs Spotify's own player
in a hidden browser on the server (150–250 MB of memory each; on a Raspberry Pi 3, pick one).

- The server needs **Chromium** (with Widevine, which Spotify's player needs) and
  **PipeWire or PulseAudio**. Without them, see `spotify_browser` and `spotify_audio` in the
  [configuration](configuration.md#spotify-devices).
- What a device plays arrives as a live input, "Spotify (name)", that any zone can play.
  Until a later update switches the zone by itself, pick that input on the zone.
- Spotify's terms allow listening only, so this input can't be recorded.
- The card shows each device's state: starting, in the Spotify app, or what went wrong (for
  example "Premium is needed"). A browser that stops is started again.

## Other keys in Settings → Streaming

| Key | What for |
|---|---|
| **Discogs** personal access token | Adds Discogs to the [cover search](metadata.md#covers). Make one at discogs.com → Settings → Developers. |
| **AcoustID** API key | Recognising music on line inputs ([inputs](inputs.md#acoustid)). Get one at acoustid.org. |

Keys are stored on the server and never shown again after saving.
