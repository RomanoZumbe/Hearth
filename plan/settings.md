# Plan: Settings that are easy to find their way around

Status: **done** (2026-12-06): phases 1–5 (screenshots of the new Settings are retaken with the finalization docs pass; Milkdrop into Appearance moves with phase 4; Alarms keeps its name: there are no timer settings)

## Context
Settings has grown to up to 24 tabs in one flat bar: 16 of Hearth's own (Appearance, Layout,
Zones, Playback, Alarms, Tags, EQ presets, Devices, Correction, This Browser, Sonos, Streaming,
Home Assistant, Import, Library, About), App inside the Android app, Account, Users, Change log,
Plugins, and one per plugin (Room correction, Rotary knob, Milkdrop, AI tools). On a phone the
bar scrolls sideways; nothing says what belongs together. The user finds it hard to navigate.

What makes it worse than the count:
- **One speaker's settings are in five tabs:** shown/hidden, buffer and sync offset (Devices),
  its name, icon and announcements (Zones), correction and speaker setup (Correction), the pair's
  speaker levels (Sonos), calibration with the phone (App), measuring (Room correction).
- **Things in surprising places:** Discogs and AcoustID (metadata, recognition) under
  Streaming; Milkdrop beside Appearance as its own tab; EQ presets and Alarms a whole tab each
  for one list; Playback holds only ReplayGain.
- **No search:** you have to know which of 24 words hides a setting.

## The new shape
Six groups instead of a flat bar. A sidebar on wide screens (group headings, pages under them);
on phones a list of the groups and their pages, each page opening on its own with a back
arrow. A **search box** at the top finds settings by their labels and section titles across all
pages (also ones a plugin adds) and jumps there.

| Group | Pages (what's on them) | From today's tabs |
|---|---|---|
| **You** | **Account** (password, PIN, sessions, API tokens, notifications) · **Appearance** (themes, icon set, Milkdrop's presets as a section) · **Layout** · **This device** (this browser as a speaker; in the app: the phone as a speaker, the server) | Account, Appearance, Milkdrop, Layout, This Browser, App |
| **Speakers** | **Speakers** (every speaker in one list, grouped by kind; each opens its **speaker page**) · **Bridges and Snapcast** · **Sonos** (households, stereo pairs) | Devices, Zones, Correction, Sonos, App's calibration, Room correction's start |
| **Listening** | **Playback** (ReplayGain, EQ presets as a section) · **Alarms and timers** · **Streaming and radio** (TIDAL, Spotify, radio) | Playback, EQ presets, Alarms, Streaming (services only) |
| **Library** | **Music folders** (folders, scan, sound analysis) · **Tags and genres** · **Metadata and recognition** (Discogs, AcoustID) · **Recording and ripping** (import, recording, CD ripping) | Library, Tags, Streaming (Discogs, AcoustID), Import |
| **Home and add-ons** | **Home Assistant** · **Plugins** (the list, and each plugin's own page under it unless it says where it belongs) · **AI tools** | Home Assistant, Plugins, plugin tabs |
| **Household** | **Users and roles** · **Change log** · **About and updates** | Users, Change log, About |

That's 6 groups and 17 pages, and the page you want is under a word that says what it's for.

### The speaker page
Every speaker gets one page (Speakers → a speaker) with everything about it, in sections:
name and icon, shown or hidden, announcements; buffer, sync offset and calibration (the phone
calibrates from here inside the app); correction and speaker setup (today's Correction tab for
that speaker), with **Measure…** from the Room correction plugin; for a Sonos stereo pair its
speaker levels and **Match by measuring…**; which zone it's in and its EQ. The zone list's
"Edit" and the zone panel link here. Groups keep their own name and icon in Zones as today
(they're not one speaker).

### Plugins
`hearth.settings.tab()` gets an optional `group` ("you", "speakers", "listening", "library",
"home", "household") and `page` (a section of one of Hearth's own pages; done instead of a
speaker-page `section`: per-speaker plugins already add buttons there through `correction.actions`).
Without them a plugin's page goes under Home and add-ons → Plugins, as now under its own name.
Room correction moves into the speaker page (Measure…) and keeps its own page for
measurements, targets and imports; Milkdrop's tab becomes a section of Appearance; the knob's
page goes under Speakers.

### Addresses
Every old address keeps working: `#/settings/devices` → Speakers, `#/settings/correction` →
the speaker page of the speaker last picked, `#/settings/streaming` → Streaming and radio, and
so on (a table in the code, tested). Links in the docs move to the new names; a check fails when
a doc names a Settings page that doesn't exist.

## Phases
1. **Navigation:** the grouped sidebar, the phone list with back, the search over labels and
   section titles, old addresses forwarded. Pages keep today's content, just regrouped (plugin
   tabs placed by `group`, else under Plugins). Permissions and built-ins switched off hide
   pages as today.
2. **Moving content:** Discogs and AcoustID to Metadata and recognition; EQ presets into
   Playback; Milkdrop into Appearance; Alarms and timers together; This Browser and App become
   This device; Import becomes Recording and ripping.
3. **The speaker page:** one page per speaker from the Speakers list; Correction, Zones'
   per-speaker parts, Sonos pair levels, calibration and Measure… move there; the zone list and
   zone panel link to it.
4. **Plugins:** `group` and `section` in the plugin API (documented, old plugins still work);
   the four plugins placed.
5. **Docs and tests:** every "Settings → …" in the docs and the website renamed; screenshots of
   the new Settings; the doc check for page names; GUI tests for the navigation, search, the
   forwarded addresses and the speaker page (the existing settings tests follow the moves).

## Not in this plan
- Changing what any setting does, or the server's API (only the web app's layout).
- Merging Users with Account (different people use them).
