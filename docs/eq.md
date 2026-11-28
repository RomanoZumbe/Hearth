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

Up to 10 bands per curve: peak, low and high shelf, low and high cut. A preamp gives headroom
automatically, so boosts don't clip. EQ is applied after the volume, in high precision.

An active EQ makes the stream no longer bit-perfect, and the signal path says so. On network
speakers (Sonos, MPD, Cast), EQ changes are heard after their buffer (`network_buffer_ms`,
8 s). EQ isn't applied when Sonos plays TIDAL or Spotify itself.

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
