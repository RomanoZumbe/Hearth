# EQ

Every speaker can have its own parametric EQ, and albums and tracks can bring their own on top.
Changing EQ needs the *settings* permission (admins by default).

## The EQ page

![The EQ page](images/eq.png)

**EQ** in the sidebar shows the curve over the live spectrum of what's playing, and the
spectrum after the EQ.

- **Pick the zone and speaker** at the top. **Copy to all** puts the curve on every speaker of
  the zone.
- **Speaker / This album / This track** choose which EQ you're editing (see
  [below](#eq-per-album-or-track)).
- **Drag a band's point** to change its frequency and gain; **scroll** over it to make it
  narrower or wider; **double-click** to add a band.
- With a band selected: `↑`/`↓` change the gain by 0.5 dB, `←`/`→` move the frequency, `Delete`
  removes it, `Tab` selects the next band.
- **Bypass** (`B`) compares with and without.
- **Level meters** at the side warn when the signal clips.
- **Presets** along the bottom: Flat, Bass boost, Warm, Vocal, Bright, Loudness, Late night,
  and your own.

Up to 10 bands per curve: peak, low and high shelf, low and high cut. EQ is applied after the
volume, in high precision.

An active EQ makes the stream no longer bit-perfect, and the signal path says so. On network
speakers (Sonos, MPD, Cast), EQ changes are heard after the speaker's buffer (8 s by default;
see [buffer per speaker](speakers.md#buffer-per-speaker)). EQ isn't applied when Sonos plays
TIDAL itself.

## Level: equally loud with and without the EQ

A boost makes music louder, so "with EQ" always sounded better than "without" — or, with the
old automatic headroom, a bass boost made everything quieter by the whole boost. The **Level**
choice under the preamp decides:

| Level | What it does |
|---|---|
| **Equally loud (with peak limiter)** | The default. The EQ is compensated for how much louder or quieter it makes typical music, measured like hearing (the K-weighting of loudness meters, LUFS, on an average music spectrum). A +6 dB bass shelf costs about 1–2 dB instead of 6; a cut makes up what it takes away. Switching the EQ on and off sounds equally loud. The rare peaks that end up over full scale are caught by the peak limiter. |
| **Safe** | Lowers the level by the curve's largest boost. Never over full scale, no limiter, but boosts make music quieter. |
| **Preamp only** | Just the preamp you set. Peaks that would clip are caught by the peak limiter. |

The preamp value shows the compensation in brackets; hovering it says, for example,
"−1.4 dB to stay equally loud". EQs saved before levels existed keep working: those with the
automatic preamp became **Equally loud**, those with a fixed preamp **Preamp only**.

### The peak limiter

At the end of every speaker's chain (after the EQs, announcements and the
[correction](room-correction.md)) sits a true-peak limiter with a −1 dBTP ceiling: it looks
2 ms ahead, also between samples, and turns the level down just enough, then back up over
about 80 ms. It only works when something before it can go over full scale; otherwise it is
idle and the audio passes **bit-exact** (bit-perfect stays bit-perfect). While it works, the
signal path shows a **Peak limiter** step with how often and how deep it caught peaks.

Its 2 ms lookahead is the same on every speaker, so grouped speakers stay in step.

## Your own presets

**Save as preset…** keeps the current curve. **Settings → EQ presets** lists your presets, with
the same curve editor: rename, change, delete, or start a new one from a built-in preset.
Built-in presets can't be changed.

## EQ per album or track

Some albums need their own treatment: a thin 1960s mastering, a bass-heavy remaster. **EQ for
this album…** (the EQ button on the album page) and **EQ for this track…** (on a track row)
set an EQ for chosen speakers:

![EQ for an album](images/eq-album.png)

- Pick a **speaker**, and a **preset** or your own curve.
- **Add to the speaker's own EQ** (for example on top of a room correction curve) or use it
  **instead of the speaker's own EQ**.
- A track's own EQ wins over its album's.

Tracks with their own EQ get a small EQ mark. Now Playing and the player bar show an EQ chip
when one applies; the signal path says which ("EQ · album · Warm · added to the speaker's
EQ"). The switch happens exactly at the track boundary, without clicks.


## Your own EQ (accounts)

With accounts, people can have their own album and track EQ. Whose item is playing decides which
EQ applies, and in a shared listening session the host's does. See
[Users → Your own EQ](users.md#your-own-eq).
