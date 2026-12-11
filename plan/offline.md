# Plan: playing on the phone itself, with read-ahead and offline music (offline)

Status: **done** (2026-12-09): phases 1–6; tests offline, phoneplaygui, the Android unit tests (PhoneTrackTest), checked in the emulator (read-ahead, playing on with the server gone, downloads, the offline view opening by itself, offline plays arriving later)

## Context
The Android app shows the server's web app. As a speaker, the phone plays the server's live,
timed stream (in sync with other rooms, at most 2 s of lead), which breaks off on a VPN or
mobile connection with bad reception. The user wants a cache that loads songs ahead to ride out
bad reception, and songs that are fully available offline.

Decided with the user (2026-12-09):
- **Where:** on the go (VPN, mobile data). The phone plays on its own, not in sync with rooms.
- **Offline UI:** online, the normal web app chooses what goes offline; without the server, the
  app shows a plain view of its own with the downloaded albums and playlists.
- **Quality:** always the original file (no transcoding).

## How it works
- **Phone playback** ("Play on this phone"): a player in the app (media3 ExoPlayer) with its own
  queue. It isn't a server zone: it fetches the tracks' original files over HTTP and plays them
  itself. Works for library tracks (local files); radio and streaming services stay with the
  zones.
- **Read-ahead:** files come through a cache on the phone (media3 `SimpleCache`, least recently
  used goes first, 1 GB by default, adjustable). While a track plays, the next tracks (3 by
  default) are loaded completely into the cache, so a dead spot of several minutes passes
  unheard. Network errors are retried; playback goes on from the cache.
- **Offline:** "Make available offline" on an album or a playlist downloads its files into the
  app's own storage (not the cache: never evicted). Playlists are brought up to date when the
  server can be reached. Downloads run in a foreground service, resume where they stopped, and
  by default only on Wi-Fi. The player takes the offline file when there is one.
- **Who:** the app gets a token for the logged-in person (`POST /api/me/tokens`, "Hearth app on
  <phone>"), so downloads and playback work without the web page's cookie and are that person's.
- **Offline view:** when the server can't be reached (or from Settings → This device), a native screen
  lists the offline albums and playlists with covers; a tap plays them, with a small player at
  the bottom. The notification, lock screen and headset buttons control the phone's player while
  it plays.
- **History:** what the phone plays goes into the person's history (as "on this phone");
  offline plays are kept and sent when the server is back.

## Phases
1. **Server:** `GET /api/tracks/{id}/file`: the original file with range requests, its
   content type, `ETag`/`Last-Modified`; a person must be logged in (not guests, not devices).
   `POST /api/offline/resolve` `{albums, playlists, tracks}` → the tracks with what the phone
   needs (title, artist, album, album id, number, duration, size, version, cover URL), only
   library tracks. `POST /api/history/phone` for plays on the phone (with their time, so offline
   plays keep it). Test `offline` (API).
2. **Phone player:** media3 ExoPlayer + OkHttp data source + `SimpleCache`; `PhonePlayer` with
   queue, read-ahead of the next tracks, retries; the token from the web app; the media
   session switches between the zone mirror and the phone player. JVM unit tests for the
   read-ahead choice.
3. **Downloads:** `OfflineStore` (files + an index of albums/playlists with their track data and
   covers), `DownloadService` (foreground, resumes, Wi-Fi only by default, progress); playlist
   refresh; removing.
4. **Web app (inside the app only):** album, playlist and track menus: "Play on this phone",
   "Play next on this phone", "Make available offline" / "Remove offline copy"; a mark on what
   is offline; "This phone" in the zone picker with the phone player in the player bar; the App
   page gets "Phone playback and offline" (cache size, tracks loaded ahead, Wi-Fi only, space
   used, offline items, remove all). Test `phoneplaygui` (UI, with a fake `HearthApp`).
5. **Offline view:** native screen (plain Android views) shown when the server can't be
   reached, and from Settings → This device; albums/playlists → tracks → play; mini player.
6. **History from the phone**, kept while offline. Then docs (android.md, api.md, README) and
   a check in the emulator (adb against the emulator only).

## Found in the emulator
- The player writing the cache held the part it was loading, so read-ahead never finished the
  playing track and never got to the next ones. Now only read-ahead writes the cache; the player
  reads a completely loaded track from the cache, anything else from the server, and opens the
  track again from the cache when the network breaks off.

## Changed afterwards (2026-12-10, asked by the user)
- No separate bar for the phone's player: **"This phone" is in the zone picker** like a room
  (first), and with it picked the normal player bar, the play buttons and the queue page work
  on the phone's player (the read-ahead state where a zone shows its format). "Play on phone"
  stays while a room is picked and picks the phone.
- **How the phone plays** (Settings → This device): as a speaker zone or with its own player, one or the other,
  never both. The app enforces it (no phone playback in speaker mode, no speaker connection in
  phone mode); the default is speaker mode where the speaker was switched on, else the own
  player. The offline view opens by itself only with the own player.

## Not in this plan
- Transcoding to smaller formats (decided: originals only).
- The phone in sync with rooms while reading ahead (it plays alone; as a speaker in a group it
  stays the synced endpoint as before).
- Streaming services and radio on the phone player; editing the phone's queue in the web app
  beyond "play" and "play next".

## Safety
- Tests are silent: the emulator only, no real speakers; nothing plays on the Sonos speakers.
- No credentials in files: the token lives in the app's private preferences.
