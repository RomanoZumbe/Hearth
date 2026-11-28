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
- **Playback happens on Sonos:** the speakers play TIDAL and Spotify through the accounts linked
  in the Sonos app, and Hearth shows and controls what plays. The history records it.

Neither service offers full streams to self-built apps, so Hearth's own speakers (sound cards,
bridges, phones) can't play them.

### Setting up

Settings → Streaming. Each service needs an app of your own in its developer dashboard:

![Settings → Streaming](images/settings-streaming.png)

- **TIDAL:** create an app at [developer.tidal.com](https://developer.tidal.com) and copy its
  Client ID and Client Secret.
- **Spotify:** create an app in the [Spotify developer dashboard](https://developer.spotify.com)
  (Web API) and copy its Client ID and Client Secret. The app owner needs Premium.
- Pick the **country** of the catalogue and press **Connect**. Hearth checks the credentials;
  the secret is never shown again.

## Other keys in Settings → Streaming

| Key | What for |
|---|---|
| **Discogs** personal access token | Adds Discogs to the [cover search](metadata.md#covers). Make one at discogs.com → Settings → Developers. |
| **AcoustID** API key | Recognising music on line inputs ([inputs](inputs.md#acoustid)). Get one at acoustid.org. |

Keys are stored on the server and never shown again after saving.
