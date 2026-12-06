# Correction and speaker setup

Every speaker can have a **correction chain** that works on everything it plays: room
correction filters, a subwoofer crossover, levels, polarity and distances. It comes after the
[EQ](eq.md) (album, track and speaker EQ, which is about taste). The correction is about the
room and the speakers.

It's on each speaker's own page: **Settings → Speakers**, then the speaker's name, section
**Correction and speaker setup**. The **Correction** button next to each speaker leads there too.

```
album/track/speaker EQ → headroom → parametric EQ → convolution
                       → crossover → swap/mono → level and polarity → distances → speaker
```

**Correction on** switches the whole chain off and on, so you can compare. Switching it off
keeps every setting. Changes, the switch included, fade over 10 ms, so they don't click.
**Remove all** deletes the speaker's correction.

The status line under the switch shows:
- the level the chain applies (see [below](#level));
- how much delay it adds;
- how often the speaker clipped since Hearth started (the signal went over full scale after
  the whole chain).

The signal path shows a **Room correction** step and a **Speaker setup** step while they are
on.

![A speaker's correction](images/settings-correction.png)

## Level

The level before the chain, so switching the correction on and off is a fair comparison:

- **Equally loud (with peak limiter)**, the default: the parametric EQ and the convolution
  filter are compensated for how much louder or quieter they make typical music, measured like
  hearing (K-weighted, like a loudness meter), averaged over both channels. Level trims in the
  speaker setup are deliberate and stay as set. The rare peaks over full scale are caught by
  the peak limiter at the end of the chain (see [EQ → the peak limiter](eq.md#the-peak-limiter)).
- **Safe**: lowers the level by the chain's largest boost (the highest point of the
  parametric EQ, the convolution filter's peak and the highest level trim). Never over full
  scale, but quieter.
- **Manual**: a fixed value between −24 and 0 dB.

Corrections saved before this choice existed: automatic headroom became **Equally loud**,
manual stayed **Manual**. The API keeps `headroom.auto` and adds `headroom.mode`
(`matched`, `safe`, `manual`).

## Parametric EQ

Up to 20 bands per channel: peak, low and high shelf, low and high pass. Each band is on both
channels or on one, and the curve shows left and right separately. Cuts are the safest
correction: most room problems are peaks in the bass.

A mono recording can't tell left from right before the speaker gets it, so only the bands for
both channels apply to it.

## Convolution

Upload an **impulse response** made by a room correction tool, as a WAV or FLAC file:
- a mono file applies to both channels;
- a stereo file applies to left and right;
- up to 262,144 taps (about 5.5 s at 48 kHz);
- a filter made for another sample rate is converted, keeping its gain;
- Hearth refuses a filter that would take more than a quarter of a CPU core on the server.

The convolution adds about 5 ms of delay, and group sync counts it. You can switch the filter
off on its own, replace it, or remove it.

Measuring a room, target curves and importing filters from other tools come with the **Room
correction** plugin, see [Measuring and correcting](#measuring-and-correcting-the-room-correction-plugin).

## Speaker setup

### What the speaker is

- **Full range:** no crossover.
- **Main speakers (with a sub):** they get a high-pass at the crossover frequency.
- **Subwoofer:** a speaker output of its own (for example a bridge's sound card in the same
  room) that gets the mono sum of both channels, low-passed at the crossover frequency.

Set the main speakers and the sub to the same crossover (40–200 Hz, 80 Hz by default) and
group them in one zone. The slope is Linkwitz-Riley:
- LR2 (12 dB/octave): invert the sub's polarity for a flat sum;
- LR4 (24 dB/octave);
- LR8 (48 dB/octave).

A sub on a third channel of the same sound card isn't supported.

### Per channel

- **Level:** −20 … +6 dB.
- **Distance:** from your seat, in cm. Nearer speakers are delayed so the sound of every speaker
  arrives together, to a fraction of a sample. The farthest speaker's travel time is counted by
  group sync. So in a group, speakers far from the seat start a little earlier than a sub next to
  it.
- **Inverted:** flips the polarity.

**Swap left and right** and **Mono** are for speakers wired the wrong way round or a single
speaker.

### Test signal

**Test signal** plays pink noise on the left, right or both channels, for setting levels with
an SPL meter. Its limits:
- Hearth asks before every start;
- at most −20 dBFS (−30 by default), fading in over a second;
- at most 30 seconds;
- only on a speaker that is alone in its zone and not playing anything.

It goes through the whole chain, so the levels you set are what you measure. Turn your
amplifier down before the first start.

## Measuring and correcting (the Room correction plugin)

The **Room correction** plugin comes with Hearth, off: switch it on in **Settings → Plugins**
and approve its permissions. It plays a measuring sweep (under Hearth's own limits), records
a microphone, keeps its measurements in its own database, and writes what it finds into the
speaker's correction above. Switching the plugin off keeps the corrections it made.

Open it with **Measure…** on the Correction page (it opens on that speaker) or in **Settings →
Room correction**.

![The Room correction plugin](images/rc-wizard.png)

### Measuring

1. Pick the **speaker**, the **channel** (left, right, or both together) and the
   **microphone**:
   - **this browser's microphone:** a phone or laptop in the listening seat. It records with
     echo cancellation, noise suppression and automatic gain switched off, which needs HTTPS
     (or localhost) and a browser that records at 48 kHz. Phone microphones aren't flat; a
     calibration file helps;
   - **in the Android app:** *this phone's microphone (the Hearth app)*. The app records
     itself (Android's unprocessed source, 48 kHz), so it works over plain HTTP; it asks for
     the microphone permission the first time;
   - **a live input of Hearth:** a USB measurement microphone (a UMIK-1 and the like) on the
     server or on a bridge, switched on under Inputs. Hearth records it itself; the most
     accurate.
2. Set the **level** (dBFS RMS of the sweep). Hearth never plays a test signal above −20 dBFS,
   whatever you ask for. Turn the amplifier down first, tick the confirmation, and press
   **Measure**. A sweep from 20 Hz to 20 kHz plays (8 s by default) on that speaker alone: it
   must not be grouped or playing anything else.
3. The result says when the direct sound arrived and how far above the noise the measurement
   is; it warns when the recording clipped or was too quiet.
4. Move the microphone a little and measure again: 3 to 9 positions around the seat, each with
   its own number. Measurements are listed per speaker; tick the ones to use.

**Calibration:** load the microphone's calibration file (the usual text format, lines of
frequency and dB, an optional `Sens Factor` line). It's used for every measurement after that.

How it's measured: the recording is deconvolved with the sweep's inverse filter into an
impulse response; its frequency response uses a window that is long in the bass (the room's
modes count there) and short in the treble (reflections don't); then smoothing (1/12 octave by
default, a setting) and the calibration. Several positions are averaged by power.

### Correcting towards a target

- **Targets:** flat; a room curve (a gentle fall, in dB per decade); a Harman-like in-room
  curve (approximate: a bass shelf and a gentle treble fall); or your own points. A bass lift
  and a treble cut can go on top.
- **Calculate correction** fits up to 10 parametric bands (a setting, up to 20) to the
  difference, from 20 to 500 Hz by default (the room's modes; widen it if you like). Cuts go
  to −15 dB; boosts stay small (+3 dB by default, at most +6) and never go into a deep, narrow
  dip: that's a cancellation in the room, which a boost can't fill.
- The chart shows the measurement, the target and the predicted result, with the error before
  and after. Remove bands you don't want.
- **Apply** puts the bands into the speaker's correction for that channel (replacing that
  channel's bands; "both" replaces all), marked as measured. Measure again to check it.

### Matching a stereo pair's sides

For a **Sonos stereo pair**, the plugin can set the pair's speaker levels (Settings → Sonos) so
both sides sound equally loud at your seat. Open it with **Match by measuring…** under the
pair's levels, or pick the pair on the Measure page: **Match left and right** appears there.

1. Confirm the level, hold the phone still at your seat and press **Match left and right**.
   Nothing else may play on the pair; keep the room quiet. It takes about a minute.
2. Hearth measures the left side, then the right, and compares how loud each sounds: the
   level between 200 Hz and 6 kHz, weighted like a loudness meter (the presence region counts
   a little more), so room modes in the bass and the phone's treble don't decide it. Both
   sides are measured with the same phone at the same spot, so the phone's own colouring
   cancels out.
3. The louder side is turned down; the quieter one keeps its level. Sonos' levels aren't in dB,
   so Hearth measures that side again and corrects, until the two are within 0.5 dB (at most
   three corrections). The steps are listed on the page.
4. It stops and keeps the closest result when the louder side would have to go below 50, or
   when changing the level changes nothing the microphone hears (the phone was moved,
   something else plays). **Back to before** restores the levels from before the match.

The levels are kept in the speakers, so they also apply to what the Sonos app plays.

### Importing filters

- **Parametric EQ** from REW, Equalizer APO or AutoEQ (`ParametricEQ.txt`): paste it or load the
  `.txt`. `Filter N: ON PK/LS/HS/LP/HP …` lines, `Channel: L/R` lines for left and right. Hearth
  sets its own headroom, so `Preamp` is shown but not needed.
- **Impulse responses** for convolution: a WAV, a zip with one WAV per sample rate (48 kHz is
  taken, else the closest), or a zip with a convolver `.cfg` matrix and the files it names
  (straight left→left and right→right only). It becomes the speaker's filter, as an upload
  above would.

Not in the plugin yet: generating a FIR correction (bands only), and matching the sides of
speakers other than Sonos stereo pairs.

A network speaker (Sonos, UPnP, Cast, Home Assistant) starts a few seconds after it's told to
play, so the recording is 5 s longer there.

## API

| Route | What it does |
|---|---|
| `GET /api/outputs/{id}/correction` | the speaker's correction, headroom, added delay, clip count, the stages |
| `PUT /api/outputs/{id}/correction` | set it (JSON) |
| `DELETE /api/outputs/{id}/correction` | remove it |
| `PUT /api/outputs/{id}/correction/fir` | upload a filter (the file as the body, its name in `x-filename`) |
| `DELETE /api/outputs/{id}/correction/fir` | remove the filter |
| `POST /api/outputs/{id}/test-tone` | the test signal: `{channel, level_db, seconds, confirm: true}` |
| `DELETE /api/outputs/{id}/test-tone` | stop it |

Changing these needs the *settings* ability (admins by default).

The plugin's own routes are under `/api/plugins/roomcorrection/r/` (admins only); they're
listed in `plugins/roomcorrection/src/lib.rs`.
