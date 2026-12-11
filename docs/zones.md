# Zones and grouping

A **zone** is a queue playing to one or more speakers. Every speaker Hearth finds starts as a
zone of its own. Group speakers and they play the same music in sync; split them and each gets
its own queue again.

## The Zones page

![Zones](images/zones.png)

Every zone with what it plays, its speakers and their volumes:

- **Select** makes it the zone the player bar controls (each browser remembers its own).
- **Group** adds other zones or speakers to it.
- **Ungroup** splits a group back into single speakers.
- **Transfer** moves the queue and the position to another zone: music follows you from the
  kitchen to the living room.
- The pencil renames the zone and picks its icon.

## The zone panel

The zone button in the player bar opens the zone panel, without leaving the page you're on:

![The zone panel](images/zone-panel.png)

- every zone with what it plays, its volume and mute;
- the speakers in a group with their own volumes;
- **actions:** group, transfer, ungroup, sleep timer, EQ and save the queue;
- **All zones** opens the Zones page.

## Grouping

- **Group** on a zone (Zones page or panel) and pick zones or speakers to add. The zone you
  start from leads: its queue and position continue.
- **Split** a speaker off a group from the group editor, or **Ungroup** all of them.
- Grouping works across kinds of speakers: a sound card on the server, a bridge in the
  kitchen, a Sonos speaker and a phone can play together.
- Zones, queues and groups are saved and come back after a restart. A speaker that drops off
  the network and comes back within ten minutes gets its volume, mute and group back.

## Names and icons

A zone is named after its speakers ("Kitchen + Living Room") until you give it a name. Names
and icons (20 to choose from: sofa, kitchen, bed, desk, garden, …) are kept per set of
speakers, so a group you make again gets its name back. Groups take a speaker's icon unless
they have their own. Settings → Zones lists them all.

Speakers themselves can be renamed in Settings → Speakers; that name is used everywhere.

## Staying in sync

How tightly speakers play together depends on what they are:

| Speakers | Sync |
|---|---|
| Hearth's own: sound cards on the server, [bridges](bridges.md), the [Android app](android.md), [browsers](speakers.md#browsers), [Snapcast clients](speakers.md#snapcast-clients) | Sample-accurate. Every chunk of audio carries the time it must be heard; each speaker corrects its own drift. |
| MPD players and Sonos | Measured: Hearth reads where the device really is while it plays, and lines everyone up ([group sync](speakers.md#mixed-groups)). |
| Google Cast and other UPnP renderers | Not measured. Calibrate them with the phone to group them with others. |

### Calibrating with a phone

The [Android app](android.md) measures a speaker's delay: hold the phone near the speaker and
press **Measure** (Settings → This device → Speaker calibration). The server plays five chirps and the phone
times them. Hearth then delays its own speakers to match slow ones (Sonos, Cast, MPD), and
plays early on speakers with Bluetooth-like delays. A calibrated group counts as in sync.

### Fine-tuning by ear

The clock button next to a speaker (in Settings → Speakers, and in the zone panel for grouped
zones) shifts it from −500 to +2000 ms. Positive means it sounded late. The change applies while
it plays, and a speaker tuned by ear counts as lined up.

## Volume

- The player bar's volume is the zone's. In a group, the speakers' volumes move together; the
  panel sets each one.
- Speakers with their own volume control (many sound cards, the system volume, Sonos, MPD,
  Cast, Snapcast clients) use it, so the audio reaches them unchanged. Others use software
  volume.
- **Volume ranges** (Settings → Speakers → **Full range**): limit a speaker to part of its range.
  Sliders stay 0–100 everywhere; 1–100 map onto the range you set, and 0 is always silent.
