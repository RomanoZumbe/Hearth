# Live inputs

A **live input** is audio coming into Hearth as it happens: a turntable on a USB sound card,
a CD player on a line in, what a computer or phone is playing. Any zone can play it, including
grouped zones, and Hearth can recognise and record what it hears.

![Inputs](images/inputs.png)

## Kinds of inputs

| Input | Where it comes from | Switched on |
|---|---|---|
| **Audio inputs of the server** | Line in, microphones, USB ADCs (`inputs = true`) | In Settings → Speakers, one by one |
| **Audio inputs of a bridge** | The same, on a [bridge](bridges.md) machine | In Settings → Speakers, under the bridge |
| **System sound of the server** | What plays on the server's default output (`capture = true`; needs `pw-record` or `parec`) | Always offered |
| **System sound of a bridge** | What plays on that machine | On unless the bridge runs with `--no-system-sound` |
| **A phone's audio** | Music and video apps on a phone with the [Android app](android.md) | *Share this phone's audio* in the app |
| **A browser tab** | YouTube and other sites, with the [browser extension](browser-extension.md) | *Play in Hearth* in the browser |

- Audio inputs are captured at the device's own sample rate (up to 192 kHz) and bit depth, so a
  turntable through a good ADC stays hi-res.
- An input is captured **only while a zone plays it**; one capture serves every zone playing
  it. A red dot shows while it's being captured.
- A machine's system sound can't play on that same machine's speakers (it would feed back).
  Audio inputs can (a turntable on the server's ADC may play through its DAC).
- Inputs plugged in or removed while Hearth runs come and go within a few seconds.

## Playing an input

On the **Inputs** page, press play on an input to play it in the current zone. It works in the
zone panel and in alarms too.

**The queue stays.** The input goes into the queue just before the track that was playing, and
plays at once. The interrupted track remembers where it was: press **Next**, or take the input
out of the queue, and it carries on from there. Playing another input while one plays swaps
it, so inputs don't pile up. Spotify Connect taking over a zone works the same way.

Expect a delay of about a second on Hearth's own speakers (`lead_ms`). Network speakers (Sonos,
MPD, …) play a live input about 4 seconds late: a live source arrives as it happens, so Hearth
can't send it ahead like a file, and gives such a speaker a head start of silence instead,
which its buffer holds. That way Wi-Fi hiccups don't reach the speakers. The head start is the
speaker's buffer setting (Settings → Speakers), at most 4 s; a speaker set to Fast gets less.
Hearth corrects the source's clock drift by dropping or repeating a single sample now and then;
all other samples pass bit-exact.

## Physical media

Each input can say what's being played on it: Vinyl, Reel-to-reel, Cassette, CD, MiniDisc,
DAT, 8-track, Shellac (78s), Tuner, or media you add yourself. The **medium chip** next to an
input sets its default and which media it may have. When you play the input you can pick one,
and change it while it plays from the player bar or Now Playing.

The medium shows in the history ("Vinyl"), can be filtered on in the [history](history.md), and
helps AcoustID find the right release (a vinyl side ends at the long pause).

## What plays on an input

Hearth shows a live input's music like a library track (title, artist, album, cover) when it
knows what's playing:

| Source | How it knows |
|---|---|
| **A computer's system sound** (bridge) | The bridge asks the desktop's media player (MPRIS: Spotify, browsers, VLC, Rhythmbox and others) every 2 seconds. |
| **A phone's audio** | The Android app reads the phone's media session (once you allow notification access). |
| **A browser tab** | The extension reads the page's media session (title, artist, picture), YouTube's title and channel. |
| **Line inputs** (turntable, CD player, tape) | [AcoustID](#acoustid) recognises the music from its sound. |

### AcoustID

For line inputs Hearth can fingerprint the music and look it up at AcoustID and MusicBrainz:

1. Install `fpcalc` (Chromaprint's tool; Debian `libchromaprint-tools`, Gentoo
   `media-libs/chromaprint[tools]`; the Pi image has it).
2. Get a free API key at [acoustid.org](https://acoustid.org/new-application) and enter it in
   **Settings → Metadata and recognition**. The silence threshold and length that separate tracks are set
   there too.
3. On the Inputs page, the recognition button next to each line input switches it on or off
   for that input.

How it works:

- A silence between loud parts (by default below −50 dBFS for a second or more) marks a new
  track.
- The first track is looked up when it ends, because AcoustID needs the track's full length;
  meanwhile Now Playing shows "Listening…".
- Once a track is known, Hearth follows its release: after the next silence it expects the next
  track, shows it at once, and checks it 30 seconds in.
- Continuous mixes without silences get only end-of-track lookups.

Only the fingerprint is sent, never the audio.

## Recently heard

The Inputs page lists what each input played recently, with cover, time and source. **Keep**
sets how long it's kept (forever by default); **Clear** empties an input's list. The same plays
appear in the [history](history.md).

## Recording

The red record button next to an input records it into Review, where it is cut into tracks
and named. See [recording and ripping](recording-and-ripping.md).
