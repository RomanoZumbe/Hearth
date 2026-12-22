# Plugins

Plugins add to Hearth: pages, buttons, Now Playing views and Settings pages in the **web app**,
and a **server part** in WebAssembly that can react to events, keep data, control zones, read
the library, step into actions and use USB devices on bridges. Each thing a plugin may do is a
permission an admin approves. Writing one: [the plugin guides](plugins/README.md).

## Installing a plugin (admins)

![Settings → Plugins](images/settings-plugins.png)


1. Put the plugin's folder into the plugins folder (`plugins_dir` in `hearth.toml`, `plugins/`
   by default). The folder must be named like the plugin's id. Or open **Settings → Plugins**
   and **Upload .zip**.
2. In **Settings → Plugins**, switch it on. Hearth asks you to approve what it asks for (for
   example "keep its own data").
3. Choose **who may use it**: admins always, users by default, listeners if you tick them. The
   same choice is in **Settings → Users and roles → Permissions**.

A plugin's **Settings** (in its row) are a form built from what the plugin declares. **Remove**
deletes its files, and its stored values unless you keep them.

An update that asks for more permissions stays switched off until you approve them again.

**Safe mode:** if a plugin breaks the app, open Hearth with `#/?noplugins` at the end of the
address. Plugins stay off in that browser tab, so you can switch the broken one off.

Plugins run in everyone's browser with the same rights as Hearth's own page. Install only
plugins you trust.

A plugin's **server part** (if it has one) runs while the plugin is on. Its row shows whether
it runs and how many events it handled, its log, and its last error. A server part that fails
three times within ten minutes (it crashes, takes longer than 5 seconds for one thing, or uses
more than 64 MB) is switched off; switch it on again once the problem is fixed.

## Built into Hearth

Settings → Plugins also lists **Built into Hearth**: parts of Hearth you can switch off when you
don't use them. They are always there, but not plugins you install:
- party mode, alarms, listening reports, For you;
- recognition, online metadata;
- internet radio, TIDAL, Spotify;
- recording, CD ripping and Review;
- Sonos/UPnP, Google Cast, MPD, Snapcast and Home Assistant players;
- the VU meter.

Switched off, a part's pages, tabs and buttons disappear for everyone, its API answers "switched
off", and its background work stops. What it saved (alarms, drafts, stations, settings) stays,
and everything is back when you switch it on again. Parts that start together with Hearth say
so: speaker discovery, the CD ripper, Spotify devices, AcoustID and the genre lookup only stop
or start fully after Hearth restarts. Everything is on unless you switch it off.

## USB devices on bridges

A plugin can use USB serial devices plugged into a bridge, such as the [rotary knob](knob.md).
It names their USB ids, and asks for "Use the USB devices it names on bridges". Once it's on,
its row in Settings → Plugins lists the matching devices it found (product, bridge, port), and
shows the progress when their firmware is updated. The bridges' Pi image already allows Hearth
to use such devices.

## Writing plugins

The guides for plugin authors are in [`docs/plugins/`](plugins/README.md):
[getting started](plugins/getting-started.md), [the manifest](plugins/manifest.md),
[the web part](plugins/frontend-api.md), [the server part](plugins/backend.md),
[its database](plugins/database.md) and [examples](plugins/examples.md).

### Measuring speakers

Three permissions let a plugin measure and correct speakers; Hearth's core keeps the limits,
whatever the plugin asks:

| SDK (Rust) | host function | permission | does |
|---|---|---|---|
| `test_signal::play(output, channel, level_db, confirm, samples)` | `hearth_test_signal` | `outputs.test_signal` | play the plugin's signal (mono, 48 kHz) on one speaker: only confirmed, scaled to at most −20 dBFS RMS, faded, at most 30 s, on a speaker alone in an idle zone |
| `test_signal::stop(output)` | `hearth_test_signal_stop` | `outputs.test_signal` | stop it |
| `capture::start(input, seconds)`, `capture::take(handle)` | `hearth_capture`, `hearth_capture_take` | `audio.capture` | record a live input (at most 40 s, mono, one at a time, never a protected input) |
| `correction::get/put/fir(output, …)` | `hearth_correction` | `outputs.correction` | read or replace a speaker's correction, install an impulse response |

A plugin can also add a button to the Correction page with the `correction.actions` slot (it
gets `{output}`). The Room correction plugin ([`plugins/roomcorrection`](../plugins/roomcorrection),
see [measuring](room-correction.md#measuring-and-correcting-the-room-correction-plugin)) uses
all of this; its signal processing is a plain Rust crate (`plugins/roomcorrection/dsp`).

## Mixes

Mixes adds mixes from your listening, mood mixes, smart playlists and a radio that keeps going to
**For you**. It comes with Hearth, in [`plugins/mixes`](../plugins/mixes), and starts switched
off. See [mixes, smart playlists and radio](for-you.md).

## Milkdrop

Milkdrop draws Winamp's Milkdrop presets in Now Playing. It comes with Hearth, in
[`plugins/milkdrop`](../plugins/milkdrop), and starts switched off.

**Switching it on.** In Settings → Plugins, switch Milkdrop on. That approves what it asks for:
the live waveform, and storage for presets and favourites. Then open Now Playing, press the
Display button and pick **Milkdrop** as the view. A screen with its own appearance profile
(a Pi kiosk, for example) can use it as its view too, and **F** shows it full window.

**Behind Now Playing.** Milkdrop can also be the *background* of the usual Now Playing view
(Display button → Background → Milkdrop): it runs full size behind the cover, titles and
controls, a little dimmed, instead of the blurred cover and the spectrum strip. Its control bar
is hidden there; `[`, `]` and `\` still change the preset. Light mode applies as in the view.

**What you see.** butterchurn, a WebGL 2 version of Milkdrop 2, draws the preset with the
zone's waveform. Because the waveform comes from the server timed to the speakers, the picture
follows what you hear, even when the browser isn't playing anything itself. When nothing plays,
the presets keep moving without music. A device without WebGL 2 shows a short note instead.

**Controls.** Over the picture, while Milkdrop is the view:

| | |
|---|---|
| ◀ / ▶, or `[` / `]` | previous / next preset |
| Shuffle, or `\` | a random preset |
| Heart | add the preset to your favourites (per person) |
| Shuffle (second) | presets change by themselves, or stay |
| List | only your favourites |
| Speaker | always start this zone with this preset (for everyone, so admins only); again to unpin |

**Settings** (Settings → Plugins → Milkdrop): change presets by themselves, seconds per preset,
blend time, random order, and light mode. Light mode draws at half the resolution and half the
frame rate. "Automatic" turns it on for devices with 1 GB of memory or less, such as a Pi 3.

**Presets.** Three presets made for Hearth come with it, plus the Milkdrop community packs
(butterchurn-presets: the base, Extra, Extra2 and MD1 packs), which load in the background
when Milkdrop starts. Switch the community packs off in the plugin's settings ("Include the
Milkdrop community presets"). Add more in the **Milkdrop** section of
Settings → Appearance: `.milk` files (Milkdrop 1 and 2), converted in the browser, or butterchurn `.json`
files. Files that can't be used are listed with the reason; the rest are added. Uploaded presets
are kept on the server for everyone, up to a few hundred (each at most 64 KB once converted).
More packs are around the web.

**Licences.** butterchurn 2.6.7, milkdrop-preset-converter 0.1.2 and butterchurn-presets 2.4.7
are MIT and come unchanged in `plugins/milkdrop/web/vendor/` with their licence files. The
community presets were written by many Milkdrop authors; the MIT licence covers the collection.
The three Hearth presets are Hearth's own (MIT).

## Parallax

Parallax turns Now Playing into a window into a 3D space behind the screen. It comes with
Hearth, in [`plugins/parallax`](../plugins/parallax), and starts switched off.

**Switching it on.**
1. In Settings → Plugins, switch Parallax on. That approves what it asks for: the live spectrum
   and waveform, and storage.
2. Open Now Playing, press the Display button and pick **Parallax** as the view.

It is never offered on a bridge's kiosk screen, because a Pi has neither the graphics power nor
a camera for it. It needs WebGL 2.

**What you see.** Two scenes; **S** or the scene button switches between them:
- *Record shelf:* a room behind the glass with the cover as a sleeve and its record turning.
  The next tracks stand on a shelf.
- *Floating planes:* the cover floats in space, with the next tracks as cards at increasing
  depth.

In front lies the whole track's waveform as the seek bar. Behind it, the live spectrum (or
oscilloscope) runs back into the depth as a waterfall. The colours follow the Now Playing colour
setting (**C**): from the cover or from the theme.

**Your head moves the view.** Without the camera, the view follows the mouse or drifts slowly.
With the camera on (**K**, or the camera button) the webcam follows your head, and the scene
stays fixed in space as if the screen were glass:
- The camera needs Hearth's https address.
- It runs only while the view is shown, and switches off with **K**.
- Frames are analysed in the browser and never stored or sent.
- The first time, a short calibration asks for the screen's diagonal and where the camera sits.
- **Shift+C** makes your current head position the centre.
- With several people in front of the camera, the first one tracked keeps control until they
  leave.

**Controls.**
- **Clicks:** click play/pause, previous and next, a sleeve or card of the next tracks, the cover
  (album details) or the waveform (seek).
- **Keys:** ←/→ seek by 10 s, ↑/↓ change the volume. Hearth's own keys keep working: Space,
  Shift+←/→, V, W, F, C.
- **Hand gestures** (with the camera on). First hold an open hand towards the camera for half a
  second; a ring shows that the hand is ready. Then:
  - swipe left or right for the previous or next track;
  - hold the open hand still for play/pause;
  - pinch to grab: a sleeve pulled towards you plays, and the waveform pinched and moved seeks;
  - pinch in empty space and move up or down for the volume.
  
  Admins switch each gesture off for everyone in the plugin's settings. Each device can switch
  them off for itself under Settings → Parallax.
