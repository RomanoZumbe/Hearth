# Home Assistant

Hearth and [Home Assistant](https://www.home-assistant.io/) work together in both directions:

- **Home Assistant controls Hearth.** The Hearth integration turns each speaker into a
  `media_player` in Home Assistant, puts your library in its media browser, plays
  announcements and text-to-speech on Hearth speakers, and gives you sensors, services and
  events for automations.
- **Hearth plays to Home Assistant's players.** Media players that only Home Assistant
  reaches become Hearth speakers.

## Installing the integration

The integration lives in this repository (`custom_components/hearth/`) and installs through
[HACS](https://hacs.xyz/):

1. In HACS, open the menu → **Custom repositories**, add
   `https://github.com/RomanoZumbe/Hearth` with the category **Integration**.
2. Install **Hearth** and restart Home Assistant.
3. Home Assistant finds Hearth by itself on the network (Hearth announces itself over mDNS,
   see `mdns_announce` in [configuration](configuration.md)): Settings → Speakers & services
   shows **Hearth discovered**. Otherwise add it by hand with **Add integration → Hearth** and
   Hearth's address (e.g. `http://192.168.1.10:9330`).

HACS installs from the integration's zip (`hearth-ha.zip`) on each GitHub release. Without
HACS, unpack `hearth-ha.zip` from the [releases page](https://github.com/RomanoZumbe/Hearth/releases)
(or copy `custom_components/hearth` from the repository) into Home Assistant's `config/custom_components/`
folder and restart. Tested with Home Assistant 2026.10.

## Linking

![A linked app waiting for approval (Settings → Users and roles)](images/settings-linked-apps.png)


How Home Assistant logs in depends on how Hearth is set up:

- **With user accounts:** choose **Link**. Home Assistant asks Hearth for access and shows a
  six-digit code. In Hearth, an admin gets a notice; open **Settings → Users and roles → Linked apps**,
  check that the code matches and choose who Home Assistant acts as. It then has that
  person's rights and zone limits. You can also paste an API token from Settings → Account
  instead.
- **With only an access key:** enter the key.
- **Open servers** need nothing.

If the link or token is removed in Hearth, Home Assistant asks you to log in again.

## What you get in Home Assistant

| Entity | What it does |
|---|---|
| `media_player.<speaker>` (one per Hearth speaker) | play, pause, stop, next/previous, seek, volume and mute, shuffle, repeat, source (live inputs and saved radio stations), grouping (`join`/`unjoin`), now playing with cover, the media browser, announcements |
| `sensor.…_library` | tracks in the library (albums and artists as attributes) |
| `sensor.…_drafts_in_review` | recordings and rips waiting in Review |
| `sensor.…_cd_drive_…` | a CD drive's state and rip progress (when there are drives) |
| `binary_sensor.…_scanning_library` | a library scan is running |
| `switch.…_party_mode` (per speaker) | party mode in that speaker's zone |

There is one media player per speaker rather than per zone, because zones come and go as
you group speakers. A grouped speaker shows its partners in `group_members`.

**Media browser:** Albums, Artists, Playlists, Tags, Radio, Live inputs, Favourites and For you
(with the [Mixes](for-you.md) plugin's mixes, smart playlists and radio when it is on),
plus Home Assistant's own media sources. Everything plays with Home Assistant's queue modes:
replace, play next, add to the end.

**Services:**

| Service | What it does |
|---|---|
| `hearth.play_search` | plays the best matches of a search in Hearth's [search syntax](search.md), e.g. `genre:jazz year:>1990` |
| `hearth.set_party_mode` | party mode on or off |
| `hearth.snapshot` / `hearth.restore` | save a zone's queue, position, shuffle, repeat and volumes, and put them back |

**Events** on Home Assistant's event bus, for automation triggers: `hearth_track_started`,
`hearth_track_ended`, `hearth_draft_added`, `hearth_rip_finished`.

## Announcements and text-to-speech

Hearth speakers work as Home Assistant's announcement speakers. `tts.speak` and any
`media_player.play_media` with `announce: true` play on top of the music: the music ducks
(by default −20 dB) or pauses, an optional chime plays, then the announcement, then the music
continues. Announcements to several speakers start together on Hearth's own speakers. The
volume is capped by `announce_max_volume` (default 60), and Hearth never turns a speaker up
beyond that. See [configuration](configuration.md#announcements).

```yaml
# The doorbell rings: say so in the kitchen and the living room
automation:
  - alias: Doorbell
    triggers:
      - trigger: state
        entity_id: binary_sensor.doorbell
        to: "on"
    actions:
      - action: tts.speak
        target:
          entity_id: tts.home_assistant_cloud
        data:
          media_player_entity_id:
            - media_player.kitchen
            - media_player.living_room
          message: "Someone is at the door."
```

```yaml
# Jazz in the kitchen on weekday mornings
automation:
  - alias: Morning jazz
    triggers:
      - trigger: time
        at: "07:00:00"
    conditions:
      - condition: time
        weekday: [mon, tue, wed, thu, fri]
    actions:
      - action: hearth.play_search
        target:
          entity_id: media_player.kitchen
        data:
          query: "genre:jazz -tag:christmas"
          enqueue: replace
```

## Home Assistant's players as Hearth speakers

![Settings → Home Assistant](images/settings-homeassistant.png)


Some players are only reachable through Home Assistant (for example smart speakers with their
own integration). Hearth can use them as speakers:

1. In Home Assistant, open your profile → **Security** → **Long-lived access tokens** and
   create a token for Hearth.
2. In Hearth, open **Settings → Home Assistant**, enter Home Assistant's address (e.g.
   `http://homeassistant.local:8123`) and the token, and press **Test connection**, then
   **Save**. The token stays on the Hearth server (in its database, never in `hearth.toml` or
   the log) and isn't shown again; **Remove token** disconnects.
3. Once connected, the page lists Home Assistant's media players. Tick the ones Hearth should
   use. None are on by default.

The list leaves out Hearth's own speakers in Home Assistant (the Hearth integration), so a
speaker can't play to itself. Players Hearth already plays to directly (Sonos, Google Cast,
DLNA, MPD) are marked: use those through Home Assistant only if Hearth doesn't find them
itself.

How they play:

- Hearth serves the zone as a live stream (16-bit WAV, up to 48 kHz) and asks Home Assistant
  to play it on the player (`media_player.play_media`). Volume and mute go through
  `volume_set` and `volume_mute`, and changes made in Home Assistant (another app, a remote)
  show up in Hearth.
- Like MPD and UPnP players, they buffer on their own, so they aren't sample-synced with
  Hearth's own speakers. Calibrate them with the phone (Settings → Speakers) to line them up in
  groups; where the player reports its position, Hearth measures the rest.
- When another app takes a player over (it starts playing something else, or is switched
  off), Hearth lets go: the speaker leaves its zone instead of a false "playing", and Hearth
  doesn't take it back by itself.
- If the connection to Home Assistant is lost for more than 30 seconds, its players leave
  Hearth until it's back.

Limits:

- Players that only take MP3 or AAC streams (some smart speakers and TVs) can't play Hearth's
  WAV stream yet. Hearth has no MP3/AAC encoder; adding one is an open question.
- Home Assistant must be reachable with a certificate a public authority signed when you use
  `https://`; self-signed certificates aren't accepted. Use `http://` on your home network
  instead.

## Switching it off

Home Assistant's players as Hearth speakers are a part of Hearth you can switch off: Settings →
Plugins → *Built into Hearth* → **Home Assistant players**. Off, its Settings page disappears
and, from the next start, Hearth doesn't connect to Home Assistant
([plugins](plugins.md#built-into-hearth)). The integration in Home Assistant and linked apps
keep working, since they only use Hearth's API.
