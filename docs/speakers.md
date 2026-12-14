# Speakers

Hearth plays to many kinds of devices at once, and any of them can be [grouped](zones.md).
This page covers each kind. Machines that run Hearth's own bridge program have a page of their
own: [bridges](bridges.md).

All of them are listed in **Settings → Speakers**:

![Settings → Speakers](images/settings-devices.png)

For each speaker you can:

- switch it on or off. Hidden devices get no zone, are never opened, and get no commands;
- rename it (the name is used everywhere);
- pick the **volume source**: the device's own control, or software volume;
- limit its **volume range** (**Full range**);
- fine-tune its **sync** (the clock button, see [zones](zones.md#fine-tuning-by-ear)).

## Sound cards on the server

With `local_outputs = true` the server offers:

- **the system output** (the desktop's default device, shared with other programs), and
- **each sound card directly** (`hw:` devices), opened exclusively.

A card opened directly plays **bit-perfect** when it can: at the file's sample rate and channel
count, untouched. When the card can't, Hearth converts with a high-quality resampler (a
windowed-sinc filter with more than 80 dB SNR). The signal path shows which happened.

**Hardware volume:** cards with a volume control (an ALSA mixer element such as "PCM") and the
system output (through `wpctl` or `pactl`) are turned up and down on the device, so the audio
reaches the DAC unchanged. Changes made on the machine (volume keys, the desktop mixer) show up
in Hearth within a second. Cards without a control (HDMI, many USB DACs) use software volume.

Cards plugged in or removed while Hearth runs appear and disappear within a few seconds.

**On Windows** every playback device is a card:
- **Shared** (the default): like any app, through Windows' mixer, which resamples to the
  device's mix format (the signal path says "Windows mixer").
- **Exclusive (bit-perfect)**, per card in Settings → Speakers: the card for Hearth alone. The
  file's rate and bit depth reach the DAC unchanged when it takes them, else the nearest format
  it does (Hearth converts). Other apps can't play on the card while Hearth does; Hearth lets
  go when the zone stops. The signal path says "bit-perfect (exclusive)". The same choice is
  there for a Windows bridge's cards.
- **Volume** moves the device's own Windows volume, and Windows' volume keys stay in step.

## Sonos

Sonos speakers are found automatically (`upnp = true`).

- Rooms appear with their Sonos names. Bonded speakers (stereo pairs, surrounds, subs) show as
  one room.
- **Grouping Sonos rooms** uses Sonos's own grouping: one stream to the group's coordinator, the
  others join it. Soundbars are avoided as coordinator.
- S2 speakers get 24-bit audio, S1 speakers 16-bit; both work. Sonos takes at most 48 kHz;
  higher rates are converted.
- **Settings → Sonos** (shown when there are Sonos speakers) creates and separates **stereo
  pairs** from two identical speakers. Several Sonos households work.
- **Speaker levels** of a stereo pair, in the same place: how loud the left and the right
  speaker play under the pair's volume (100 % = fully). Turn the nearer or louder one down
  when one sits closer to where you listen. The pair's volume in the player stays as it is;
  the levels are kept in the speakers (like the balance in the Sonos app). With the Room
  correction plugin on, **Match by measuring…** sets them from a measurement with your phone
  ([matching a stereo pair](room-correction.md#matching-a-stereo-pairs-sides)).
- **TIDAL** plays on Sonos through the speakers' own linked account
  ([streaming](streaming-and-radio.md)). Hearth shows and controls what plays, and records it
  in the history. Spotify plays through Hearth instead, like any other source.
- Sonos speakers buffer the stream themselves; Hearth sends them `network_buffer_ms` (8 s) of
  audio ahead so Wi-Fi stalls don't cause stutters. Pause and skip still react at once. Live
  sources (inputs, Spotify, radio) can't be sent ahead: they start with up to 4 s of silence
  instead, which the speaker's buffer holds ([live inputs](inputs.md#playing-an-input)).
- **If a speaker stops by itself** (it ran dry and gave up, which Sonos does without asking
  for the stream again), Hearth notices within a few seconds and starts it again, at most three
  times in five minutes; each restart counts as an interruption in the signal path. If another
  app took the speaker over, Hearth lets it go and the speaker leaves the zone, instead of the
  zone showing "playing" with nothing coming out. The same applies to other UPnP renderers.

## Other UPnP/DLNA renderers

Renderers found on the network (every 30 seconds; gone after 100 seconds without an answer)
play a live 16-bit WAV stream of their zone, with volume on the device. Use `upnp_allow` to
limit Hearth to some addresses, and `upnp_devices` to add a renderer on another subnet.

## MPD players

HiFiBerry OS, Volumio, moOde and other Music Player Daemon players are found over mDNS, or
listed in `mpd_hosts` (`"host"`, `"host:port"`, `"password@host:port"`).

- Hearth adds its live 24-bit stream to the player's queue, plays it, and later removes only
  its own entry.
- Volume goes through MPD.
- Players are checked every 30 seconds and removed after two missed checks.

## Google Cast

Chromecast, Nest speakers and Cast-enabled TVs and receivers, found over mDNS or listed in
`cast_devices`. They play Hearth's live stream (16-bit, up to 48 kHz) in the Default Media
Receiver, with volume and mute on the device. Cast is tested against a simulated device, not
yet against real hardware. Cast devices aren't measured while they play, so
[calibrate](zones.md#calibrating-with-a-phone) them to group them with other speakers.

## Snapcast clients

Hearth can act as a Snapcast server. Snapcast clients (`snapclient` on HiFiBerry OS, moOde,
Raspberry Pi players, phones) then become speakers that play in sync with Hearth's own.

- Switch it on in Settings → Speakers (or `snapcast = true`). The port (1704), the audio format
  and the mDNS announcement are set there too.
- Audio goes out as FLAC (24-bit, Hearth's own encoder) or as 16-bit PCM.
- Volume and mute work both ways and are remembered per client.
- Clients started without a server address find Hearth through the announcement
  (`_snapcast._tcp`).
- **Known issue:** in tests, the real `snapclient` 0.26 disconnects after about two seconds.
  Simulated clients play correctly.

## Home Assistant players

Media players that only Home Assistant reaches can be Hearth speakers too: enter Home
Assistant's address and an access token in Settings → Home Assistant and tick the players to
use. Hearth streams 16-bit WAV to them through Home Assistant; they buffer on their own, like
MPD players. Details in [Home Assistant](home-assistant.md#home-assistants-players-as-hearth-speakers).

## Browsers

Any browser with Hearth open can be a speaker: **Settings → This device → Use this browser as
a speaker**.

![Settings → This device](images/settings-browser.png)

- It shows up as a zone on every device and plays in sync with the other Hearth speakers. It
  has volume, EQ and a signal path like any other.
- Give it a name others will recognise ("Office laptop").
- Browsers only start audio after a click or key press on the page. After a reload, click
  anywhere. Other devices show "waiting for a click".
- One tab per browser plays; it keeps playing in a background tab.
- The operating system's media controls work.
- **Use HTTPS** ([how](getting-started.md#https-optional)): browsers allow the audio features
  this needs only on https pages. Over https the browser also gets FLAC, which halves the
  traffic.

## Mixed groups

Hearth's own speakers keep sample-accurate sync by themselves. In a group with MPD players or
Sonos, which buffer audio themselves, Hearth also:

1. starts the group on silence and measures where each device really is (MPD reports its
   position in milliseconds; Sonos is timed at the moment its position ticks);
2. pads the faster devices and starts the music together (MPD within about 1 ms, Sonos within a
   few ms in tests);
3. follows the slowest device's drift while playing, by repeating or dropping single samples;
4. catches up at once when a device rebuffers.

Hearth's own speakers get each chunk just in time, so volume and EQ still react at once. The
measured delay and drift show in the signal path. This hasn't been tried with real Sonos and
MPD devices yet.

## Buffer per speaker

Each speaker has a **Buffer** button in Settings → Speakers: how much audio it gets
ahead of time. More is steadier on weak Wi-Fi, less makes volume and EQ changes heard sooner.

| Speaker kind | Fast | Balanced (default) | Stable | Auto |
|---|---|---|---|---|
| Hearth's own (sound card, bridge, endpoint, Android) | 150 ms | `lead_ms` (400 ms) | 1 s | 150 ms – 2 s |
| Network speakers (Sonos/UPnP, MPD, Cast, Home Assistant) | 2 s | `network_buffer_ms` (8 s) | 15 s | 2 – 20 s |
| Browsers | 1 s | `browser_buffer_ms` (3 s) | 6 s | 1 – 8 s |

**Custom** sets an exact value. The popover says how long until changes are heard ("volume and
EQ changes are heard after about 0.9 s"), and the signal path's **Buffer** step repeats it.

- **Hearth's own speakers** share the zone's timing: a zone or group takes the largest buffer
  among them. A change applies from the next start (play after stop, a new queue), never
  cutting into what is playing.
- **Network speakers and browsers** each get their own amount; a change applies at once.
- **Auto** starts at the low end, grows ×1.5 when the speaker drops out (at most once a
  minute) and shrinks ÷1.25 after 30 quiet minutes of playing. The value is remembered across
  restarts, and the popover shows the last changes ("raised after 2 dropouts at 21:14").

Changing it needs the *settings* permission. API: `GET`/`PUT /api/outputs/{id}/buffer` with
`{"mode": "fast" | "balanced" | "stable" | "auto" | "custom", "ms": …}`.

## Correction and speaker setup

Each speaker can have room correction (parametric EQ, a convolution filter) and a speaker setup
(a subwoofer crossover, levels, polarity, distances), set on the speaker's page (**Settings → Speakers** → the speaker) or with
the speaker's **Correction** button in Settings → Speakers. The delay they add (about 5 ms for
convolution, the farthest speaker's travel time) is counted by group sync. See
[Correction and speaker setup](room-correction.md).

## Virtual outputs

`null_outputs = 3` adds three silent outputs that play in real time and discard the audio:
useful for trying zones and grouping without speakers.
