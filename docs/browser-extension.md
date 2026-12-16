# Browser extension

The Hearth extension for **Chromium** (Chrome, Edge, Brave, Opera, Vivaldi) and **Firefox**
plays what a tab plays in a Hearth zone you pick: a YouTube video, a podcast in the browser,
a livestream on Twitch, a talk on Vimeo. The tab appears in Hearth as a
[live input](inputs.md), named after the browser ("Firefox on Linux"). You can play it in
any zone or group, record it, and see it in the [history](history.md).

## Installing

Every [release](releases.md) has both builds:

| Browser | File | How |
|---|---|---|
| Chromium-based | `hearth-browser-chromium-<version>.zip` | Unzip it. Open `chrome://extensions` (Vivaldi: `vivaldi://extensions`, Edge: `edge://extensions`), switch on **Developer mode**, press **Load unpacked** and choose the unzipped folder. |
| Firefox | `hearth-browser-firefox-<version>.xpi` | Firefox installs only add-ons signed by Mozilla. Until Hearth's is signed: in **Firefox Developer Edition** or **Nightly**, set `xpinstall.signatures.required` to `false` in `about:config`, then open the file. In normal Firefox, `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on…** and pick the .xpi (or `manifest.json` of the unpacked build) loads it until Firefox restarts; link it again after that. |

## Linking it with Hearth

1. Open the extension's settings (the gear in its popup, or the browser's extension
   settings).
2. Enter Hearth's address, e.g. `http://hearth.local:8080`, and press **Link with Hearth**.
3. The page shows a six-digit code. An admin approves the request in Hearth: a note appears,
   and it's also listed under **Settings → Users and roles → Linked apps**. Check that both places show
   the same code.

The extension then plays as the person it was approved for, with their rights and limits, and
its plays count for them. You can unlink it there at any time. A server without users needs no
approval.

**This browser's name in Hearth** is set on the same page. It changes from the next time the
tab is sent. Vivaldi and some other Chromium browsers report themselves as Chrome, so give
them a name of your own (e.g. "Vivaldi (Workstation)").

If the request doesn't show up in Hearth, look under Users and roles, not your account. A
request expires after 10 minutes; press **Link with Hearth** again for a new one.

## Playing a tab

There are three ways:

- **The toolbar button:** pick a zone and press **Play in …**. On Chromium this sends the
  **whole tab**: everything it plays, including players without a visible video or audio
  element. On Firefox it sends the page's player.
- **The button on the video:** move the pointer over a video and a **Play in Hearth** chip
  shows in its corner. On YouTube the flame sits in the player's own control bar. Both
  browsers send that player. Each site can be switched off in the settings, or all of them.
- **The right-click menu:** **Play in Hearth ▸ zone**, on any page. On Firefox, it's also on
  the tab itself (right-click the tab). On Chromium (Chrome, Vivaldi, Edge, Brave) it's also on
  the toolbar button. Chromium doesn't let extensions add entries to a tab's own menu.

While a tab plays in Hearth:

- **The browser stays silent.** The sound comes back when you stop.
- **The video keeps running** in the browser, so pause, seek and skip work as usual.
- **The site's own volume** sets how loud it is in Hearth; the zone's volume is in the popup.
- **Now Playing shows the page.** In Hearth you see the video's title, the channel or artist
  and its picture, taken from what the page tells the browser's media controls.
- **Only one tab per browser plays at a time.** Starting another tab moves the input there.
- **The tab's icon becomes the Hearth flame**: lit while it plays, grey while paused. The
  page's own icon comes back when you stop.
- **The toolbar button pauses** the video on that tab, and a second click lets it go on. A
  click on the tab's icon itself can't reach an extension, so this is the next best place. The
  popup is under **Hearth: zone ▸ Hearth controls…** in the right-click menu, or on any other
  tab.
- **Another zone:** in the right-click menu, **Hearth: zone** ticks the zone the tab plays in.
  Pick another one and the sound moves there without starting over. The first zone carries on
  with what the tab interrupted. The menu also has **Pause** / **Go on** and **Stop**.

**The zone's queue stays.** The tab goes in before the track that was playing, and **Stop**
takes it out again, so the music carries on where it was (see [live inputs](inputs.md#playing-an-input)).

It stops when:

- you press **Stop** (popup, the chip's menu, or the right-click menu);
- the tab is closed;
- the page leaves the video (the button on the video only);
- Hearth plays something else in that zone for more than 15 seconds (then the tab gets its
  sound back).

## Good to know

**The sound arrives after the picture.** The zone's speakers play with a delay: about a
second on Hearth's own speakers and bridges, 2–3 seconds on Sonos. That suits music videos,
podcasts, talks and livestreams, but not watching people speak. An extension can't hold back
the picture. The popup shows the chosen zone's delay.

**Copy-protected video can't be sent.** Netflix, Disney+, Prime Video, Spotify's web player and
bought YouTube films are protected (DRM). For those, browsers hand out only silence. The
extension says so instead of sending silence.

**Firefox sends a page's player, not the whole tab.** Firefox has no way for extensions to
capture a tab. Players that make their sound another way stay silent there: some games, and
some music sites that play without a media element. A page whose player streams from another
site without allowing it is also refused. On Chromium, the toolbar button sends those too.

**Only you start it.** Pages can't press the button themselves: only real clicks count.

**A short gap when the next video loads.** While a page is busy, YouTube loading the next video
for example, the browser holds back the sound the button taps. The extension sends that moment
as silence, so you hear a brief gap and then the music goes on. Before 0.9.0-rc.14 that moment
stuttered, and the zone took minutes to settle. The toolbar button on Chromium sends the whole
tab from outside the page and has no gap.

## How it works

The extension is a capture-only [endpoint](architecture.md) that speaks Hearth's endpoint
protocol over the WebSocket `/api/endpoint`, with Hello `kind: "browser-tab"`.

1. When a zone plays its input, Hearth asks for 48 kHz stereo (`CaptureStart`).
2. The extension resamples the tab's sound to that.
3. It sends the sound in 20 ms blocks of 16-bit samples (`CaptureData`), along with what plays
   (`InputMeta`).

On Chromium, an offscreen document holds the connection and the tab's stream. On Firefox, the
background page does. In both, the button on a video taps that element through Web Audio in the
page. See [the HTTP API](api.md#browser-extension).

That tap runs on the page's main thread. After a busy spell, Chromium fires the held-back
blocks all at once, all with the same `playbackTime` and stale data. The extension sends them
as silence of the same length, so the stream stays as long as the time that passed. Hearth
keeps up to 5 s of a browser input's sound waiting, so a burst like that isn't dropped. If any
live input still comes up short by more than 0.1 s, Hearth fills the gap with silence at
once. It doesn't wait for drift correction, which adds only one frame per 20 ms.
