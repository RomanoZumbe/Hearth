# Playback

## The player bar

The bar at the bottom controls the selected zone:

- **Cover and title:** click for [Now Playing](#now-playing).
- **Shuffle, previous, play/pause, next, repeat** (off, all, one).
- **The seek bar:** the track's waveform, a live picture of what's playing, or a plain line.
  Press `W` to switch (Settings → Appearance sets the default and the wave theme). Click or drag
  to seek.
- **The quality chip** ("48 kHz · Lossless"): opens the [signal path](#signal-path). An amber
  `!` means the speakers had dropouts recently.
- **The zone button:** pick the zone, change volumes, group speakers, transfer the queue, set
  the sleep timer ([zones](zones.md)).
- **Volume:** for the whole zone. The button next to it opens volume per speaker.

## Keyboard shortcuts

| Key | Where | What it does |
|---|---|---|
| `Space` | everywhere | Play / pause |
| `Shift` + `→` / `←` | everywhere | Next / previous track |
| `/` | everywhere | Search |
| `W` | everywhere | Switch the wave bar: waveform, live wave, plain (for the place you're looking at) |
| `F` | Now Playing | Expand to the whole window (`Esc` goes back) |
| `V` | Now Playing | Cover or VU meters |
| `C` | Now Playing | Colours from the cover or from the theme |
| `B` | EQ | Bypass the EQ |
| `Esc` | everywhere | Close a dialog or popover |

## Now Playing

![Now Playing](images/now-playing.png)

- A large cover with a glow that follows the bass, and the artist picture (or the cover)
  slowly drifting in the background.
- The accent colour comes from the cover, or from the theme (`C`, or the menu in the view).
- The live spectrum with the zone's EQ curve, the waveform, the quality chips and the zone.
- **Side panel** (wide screens): up next, the album's tracks, a clock or VU meters.
- **Buttons at the top right:** VU meters, wave source, expand, browser full screen.
- **Background** (the Display button): the blurred cover, or a visualizer from a plugin that
  can run behind the view, such as [Milkdrop](plugins.md#milkdrop). The visualizer fills the
  view behind the cover, titles and controls, a little dimmed so the text stays readable, and
  the spectrum strip is hidden meanwhile. Kept in the appearance profile.

![Now Playing with Milkdrop as its background](images/now-milkdrop.png)

**Expanded** (`F`) covers the whole window: no sidebar, no player bar. It fits very wide,
short screens too (such as 1920×480 bar displays) and is what a [kiosk screen](pi-image.md#a-screen)
shows.

![Now Playing expanded](images/now-playing-expanded.png)

**VU meters** (`V`) replace the cover with meters:

![VU meters](images/now-playing-vu.png)

| Style | Looks like |
|---|---|
| **Vintage** | Two analog dials (−20…+3 VU), cream face, needle with real VU ballistics |
| **Modern LED** | Segmented green/amber/red bars with peak hold and a clip marker |
| **Broadcast PPM** | A dBFS scale, fast attack and slow return, with a peak readout |
| **Neon** | Glowing arcs or bars in the theme's accent colours |

Options in Settings → Appearance: stereo or combined channels, the reference level (0 VU =
−18 dBFS by default, adjustable from −24 to −9) and peak hold.

## The queue

![The queue](images/queue.png)

Each zone has its own queue.

- **Drag** a track to reorder; the × removes it.
- **Play next** and **Add to queue** on albums, tracks, playlists, tags and search results add
  to it. **Play** replaces it.
- **Save as playlist** keeps it ([playlists](library.md#playlists)). **Clear** empties it.
- With accounts, each item shows who added it, and two people editing at once don't get in
  each other's way.
- **Party mode** turns additions into requests ([party mode](users.md#party-mode)).

Gapless playback: the next track starts writing to the speakers the moment the current one
ends, so live albums and DJ mixes play without gaps (not across a change of sample rate).

## Signal path

The quality chip opens the signal path: every step from the file to each speaker, with a
rating.

![The signal path](images/signal-path.png)

| Rating | Meaning |
|---|---|
| **Lossless** | The audio reaches the speaker unchanged. |
| **Enhanced** | Processing you chose (EQ, ReplayGain) on lossless audio. |
| **High quality** | A conversion the device needs (resampling, a lower bit depth). |
| **Low quality** | A lossy source (MP3, AAC, Ogg…). |

The path takes the worst step. The steps it shows: source (codec, rate, bits), ReplayGain,
fade, volume (software or on the device), EQ, channel mapping, resampling, bit depth, system
mixer or direct hardware, transport (the network format), sync delay, network buffer and the
output.

The **Buffer** step shows the speaker's [buffer setting](speakers.md#buffer-per-speaker) and
how long volume and EQ changes take to be heard; **Peak limiter** appears while the
[limiter](eq.md#the-peak-limiter) can work, with how often it caught peaks.

Each speaker also shows its **health**: latency, buffer, sync error, and dropouts since
playback started and in the last 30 seconds. Frequent dropouts get a warning with advice
(usually: a weak Wi-Fi link; set the speaker's buffer to *Stable* or *Auto*).

Dropouts in **the sound card itself** are counted too and shown separately ("3 in the sound card
itself"). They happen when the machine playing it is too busy to refill the card in time, for
example a Raspberry Pi 3 that also shows Now Playing on a kiosk screen. A larger buffer setting
doesn't help those, so the warning then says so; a lighter page or the screen off does. Sound
cards are opened with a 40 ms buffer of their own (two 20 ms periods), which rides out short
waits; the sync accounts for it, so it costs no accuracy.

Audio a **live input** (an input, a device's system sound, a Spotify device) loses before the
zone takes it counts as dropouts too, on every speaker of the zone; network speakers (Sonos,
UPnP) show them next to their stream restarts ("dropouts in what Hearth sent"), and the server
log says "a listener fell behind".

## ReplayGain

Settings → Playback evens out loudness between tracks and albums:

| Mode | What it does |
|---|---|
| **Off** | Files play as they are. |
| **Track** | Every track at the same loudness. |
| **Album** | Albums at the same loudness, quiet and loud songs within an album kept as they are. |
| **Auto** | Album gain when an album plays in order, track gain otherwise. |

- **Preamp:** ReplayGain aims fairly low; +3 to +6 dB is common.
- Peaks are respected, so nothing clips.
- Files without ReplayGain tags use the gain Hearth measured itself (−18 LUFS reference;
  `audio_analysis`). The signal path shows it as "(measured)".

## Sleep timer

In the zone panel: **Sleep** after 15, 30, 45, 60 or 90 minutes, or at the end of the current
track. The music fades out over 10 seconds, then pauses. On network speakers the fade follows
what you hear, not what was sent ahead.

## Alarms

Settings → Alarms starts music at a set time:

![Alarms](images/settings-alarms.png)

- **What:** an album, a playlist, a radio station or a live input.
- **Where:** one or more speakers. They are grouped first if needed.
- **When:** a time, on chosen weekdays (or every day).
- **How:** a volume, and a fade-in.

**Test** tries an alarm right away.

## Announcements

A zone can play an announcement (a doorbell chime, a text-to-speech message) on top of what
plays: the music ducks (−20 dB by default) or pauses, an optional chime plays, then the
announcement, then the music continues where it was. With nothing playing, the announcement
plays alone and the zone stays as it was. Several announcements queue up, and an announcement
to a group or to several zones starts together on Hearth's own speakers.

- **Volume:** capped by `announce_max_volume` (default 60); Hearth only ever turns a speaker
  down for an announcement, never up, and a muted speaker stays silent.
- **Where they come from:** [Home Assistant](home-assistant.md#announcements-and-text-to-speech)
  (`tts.speak`, automations with `announce: true`) or the [API](api.md)
  (`POST /api/zones/{id}/announce`). Only audio from this machine or the local network, at most
  10 MB or 5 minutes ([configuration](configuration.md#announcements)).
- **Per zone:** Settings → Zones → **Announcements** (admins): turn the music down or pause it,
  how much quieter (dB), a short chime first, and the announcement volume (or the speaker's
  current volume). Also through the API (`/api/zones/{id}/announce/settings`).
- Announcements are never recorded and don't count as plays.

## Recording

The record button on Now Playing, the player bar and the Inputs page records what a live input
plays. See [recording and ripping](recording-and-ripping.md).
