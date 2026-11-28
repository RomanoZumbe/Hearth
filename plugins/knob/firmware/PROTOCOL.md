# Hearth knob protocol, version 1

The knob (CrowPanel 1.46" ESP32-S3) talks over its USB-Serial/JTAG port (`/dev/ttyACM0` on
Linux; the baud rate is ignored). The host is whatever drives it: later the knob plugin through
a Hearth bridge, for now `tools/knob/knobctl.py`.

**The knob only displays and reports.** It never decides what a turn or a press does; the host
does, so behaviour changes without reflashing. The one local liberty is the volume preview (see
`turn`).

## Framing

```
packet  = version (1 byte, = 1) | type (1 byte) | payload | crc16 (2 bytes, little-endian)
on wire = COBS(packet) 0x00
```

- **CRC:** CRC-16/CCITT-FALSE (polynomial 0x1021, initial 0xFFFF, no reflection, no final
  XOR) over version, type and payload. The check value of `123456789` is 0x29B1.
- **COBS:** COBS removes every 0x00 from the packet, so 0x00 only ever marks a frame end. A
  receiver collects bytes up to each 0x00, COBS-decodes them, and checks the version and the
  CRC. It drops anything that fails and carries on with the next frame. Boot messages from the
  ESP32's ROM, a reset in the middle of a frame, or line noise therefore lose at most one frame.
- **Size limit:** the knob accepts packets of up to 8 KB.

| Type | Name | Payload |
|---|---|---|
| 0x01 | MSG | a UTF-8 JSON object with a `"t"` field (both directions) |
| 0x02 | BLOB | kind u8, id u16, offset u32, total u32 (little-endian, 11 bytes), then data |
| 0x03 | LOG | UTF-8 text: ESP-IDF log lines from the knob (knob → host only) |

**Blob kinds:**
- 1 = cover, host → knob;
- 2 = snapshot, knob → host.

The chunks of one blob share an id and a total. Each chunk carries its offset.

**Logs:** the knob wraps its ESP-IDF logs into LOG frames, so they never corrupt the data
stream. Panic and watchdog messages are the exception: they come from the ROM and arrive
unframed, and the host's parser skips them.

## Knob → host

| `t` | Fields | When |
|---|---|---|
| `hello` | `proto` (1), `fw` ("0.2.0"), `id` (MAC, 12 hex digits), `board` ("crowpanel-1.46"), `w`, `h` | at boot, every 3 s while no host talks, and in reply to a host `hello` |
| `turn` | `steps` (± detents), `speed` (detents/s), `seq` (counts up) | the knob was turned (not while a menu is open) |
| `press`, `long_press`, `double_press` | none | the button: long is ≥ 600 ms, double is a second press within 300 ms |
| `touch` | `g`: `"tap"` with `x`, `y`; or `"swipe"` with `dir` (`left`, `right`, `up`, `down`) | screen gestures (outside menus) |
| `menu_select` | `id`, `index` | in a menu: press, or a tap on the highlighted row |
| `menu_back` | none | in a menu: long press or any swipe |
| `pong` | `n` | reply to `ping` |
| `snapshot` | `id`, `w`, `h`, `fmt` (`"rgb565le"`), `total`; or `error` | reply to `snapshot`, followed by BLOB kind 2 chunks |
| `snapshot_end` | `id` | after the last chunk |

## Host → knob

| `t` | Fields | Effect |
|---|---|---|
| `hello` | none | the knob answers with its `hello` |
| `state` | any of: `zone`, `volume` (0–100), `muted`, `playing`, `title`, `artist`, `album`, `pos_ms`, `len_ms`, `mode` (`"normal"` or `"kiosk"`), `ack` | the zone's state. Fields left out keep their value. The position advances on the knob while `playing` |
| `levels` | `l`: [rms, peak], `r`: [rms, peak] in dBFS | the VU meter, about 30 per second. Levels older than 0.4 s fall to silence |
| `cover` | `id`, `w`, `h` (≤ 200), `fmt` `"rgb565le"`; or `none: true` | announces a cover. BLOB kind 1 chunks with the same id follow, and the cover shows once complete. It is drawn in a 150 px circle, so send 150×150 |
| `menu` | `title`, `items`: [{`id`, `label`, `icon`}], `sel`; or `close: true` | opens or replaces the menu, or closes it. Up to 64 items, labels up to 63 bytes |
| `settings` | any of: `brightness` (5–100), `idle_s` (0 = never), `rest` (`"vu"`, `"now"` or `"volume"`), `led` (`"off"`, `"accent"`, `"volume"` or `"vu"`), `accent` (`"#rrggbb"`) | display settings, not kept across a reboot (the host sends them on connect) |
| `ping` | `n` | answered with `pong` |
| `snapshot` | none | the knob sends the current screen |
| `inject` | `ev`: `turn` (`steps`), `press`, `long_press`, `double_press`, `tap` (`x`, `y`), `swipe` (`dir`) | acts as if the knob or the screen had been used (tests, demos) |

**Menu icons:** `play`, `pause`, `next`, `prev`, `zone`/`speaker`, `list`/`playlist`, `radio`,
`input`, `album`, `star`/`favourite`, `settings`, `back`, `home`, `screen`, `shuffle`,
`repeat`, `stop`, `mute`, `ok`, `close`.

## Behaviour

**Screens:** the knob picks the screen by itself, in this order:
1. **Waiting for Hearth**, if no host frame arrived for 5 s;
2. **menu**, while a menu is open;
3. **kiosk face**, while `mode` is `"kiosk"`;
4. **volume**, for 3 s after a turn;
5. otherwise the rest screen (`rest`: VU, now playing or volume).

**Volume preview:**
- The knob reports each turn with a `seq` and at once shows the volume plus the turns not yet
  acknowledged.
- The host answers with a `state` that holds the new `volume` and `ack` = the last `seq` it
  applied.
- The knob then drops the acknowledged turns from its preview, so the number never jumps back.
- A `state` with `volume` but without `ack` clears the preview, for hosts that don't
  acknowledge.

**Idle:**
- After `idle_s` without input, the backlight dims to a quarter.
- After twice that, the screen and the LEDs go off.
- Touch, a turn, a press, or a `state` with `playing` going from false to true wakes the screen.
- The input that wakes the screen from off does nothing else.

**LED ring (8 WS2812):**
- **`accent`:** all LEDs in the accent colour, dim.
- **`volume`:** a share of the ring in the accent colour.
- **`vu`:** a green → amber → red bar from the louder channel.
- **`off`:** dark.

## Versioning

**Version byte:** every packet carries the protocol version (1).

**Compatible changes stay at version 1:**
- new message types;
- new fields;
- new blob kinds.

Receivers ignore what they don't know.

**Incompatible changes:** a change that breaks this raises the version. The host reads `proto`
from `hello` and talks that version, or offers a firmware update.
