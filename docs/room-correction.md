# Correction and speaker setup

Every speaker can have a **correction chain** that works on everything it plays: room
correction filters, a subwoofer crossover, levels, polarity and distances. It comes after the
[EQ](eq.md) (album, track and speaker EQ, which is about taste). The correction is about the
room and the speakers.

Open it in **Settings → Correction** and pick the speaker. You can also use the
**Correction** button next to each speaker in Settings → Devices.

```
album/track/speaker EQ → headroom → parametric EQ → convolution
                       → crossover → swap/mono → level and polarity → distances → speaker
```

**Correction on** switches the whole chain off and on, so you can compare. Switching it off
keeps every setting. Changes, the switch included, fade over 10 ms, so they don't click.
**Remove all** deletes the speaker's correction.

The status line under the switch shows:
- the headroom the chain applies;
- how much delay it adds;
- how often the speaker clipped since Hearth started (the signal went over full scale after
  the whole chain).

The signal path shows a **Room correction** step and a **Speaker setup** step while they are
on.

## Headroom

Boosts can clip. **Automatic** headroom lowers the level before the chain by its largest
boost: the highest point of the parametric EQ, the convolution filter's peak, and the highest
level trim. **Manual** sets a fixed value between −24 and 0 dB.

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

Other import formats (REW and Equalizer APO filter text, AutoEQ, `.cfg` matrix files) and
measuring rooms are planned, see [`plan/roomcorrection.md`](../plan/roomcorrection.md).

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
