# Plan: CD ripping and recording, with a review inbox

Status: **done (2026-11-27)**: phases 0–6 built and tested. The Pi image itself still has to be rebuilt (privileged Docker) and checked with `tools/pi-image/check.py`.

## Context
You want two ways to bring new music into the library:

- **CD ripping:** a CD put into a drive is ripped automatically. The target folder and the
  other important settings are set in Hearth's UI.
- **Recording:** audio arriving on an input or as system audio is recorded, cut into tracks and
  given metadata automatically.

Recordings, and rips Hearth isn't sure about, first land in a **review** area of the UI. There
you correct metadata and pictures before they go into the music folder as `Artist/Album/`.

**Your decisions (2026-11-26):**
- **Ripper:** built into Hearth, not the separate Automatic Ripping Machine app. Audio CDs only.
- **Drives:** on the server and on Hearth bridges. A bridge sends the audio to the server,
  which encodes and files it.
- **Format:** FLAC, with tags and the cover embedded.
- **Recording:** started and stopped with a record button. Cutting and naming are automatic.

**Already in place:**
- **Live inputs:** the server's line-ins, its system audio, endpoints with `--capture`, and
  the Android app's shared audio (`src/capture.rs`, `src/inputs.rs`). Audio arrives in chunks
  stamped on the reference clock, at the source's own rate.
- **What plays on an input** (`src/recognize.rs`):
  - a PC's player (MPRIS) or a phone's media session reports title, artist, album, length,
    position and cover;
  - AcoustID recognises the rest (`src/acoustid.rs`), with silence detection for track starts.
- **Metadata:**
  - MusicBrainz search and release track lists (`src/mbfill.rs`, "Fill from MusicBrainz");
  - online cover search with upload (`src/covers.rs`, the "Change cover" window);
  - tag writing into files with lofty (`src/library/writeback.rs`).
- **Waveforms:** computed for tracks (`src/waves.rs`); the web app draws them (wave bar).
- **FLAC:** an encoder for FLAC frames exists in `hearth-core` (for streaming to endpoints).
- **Bridges:** they speak HEP with the server, are configured from it and update from it. The
  Pi image has a server variant.
- **Multi-user** (being built): roles will decide who may record, rip and import (see below).

## How it fits together

### The inbox: drafts waiting for review
- **Drafts:** a draft is an album-to-be: its tracks as FLAC files in a staging folder
  (`staging_dir`, default next to the database), plus album and track metadata and a cover.
  It is kept in the database (`drafts`, `draft_tracks`).
- **Where drafts come from:** a recording session, or a rip Hearth isn't sure about.
- **The Review page** (new nav entry, with a count badge):
  - a list of drafts, each with its source ("CD in Living room Pi", "Turntable, 26 Nov 20:14")
    and its state (recording, ripping, ready, problems);
  - **one draft:**
    - album fields: album artist, album, year, genre, disc number;
    - the track list: number, title, artist (each editable);
    - the cover, with the pencil to upload or search, like album covers;
    - "Fill from MusicBrainz", using the existing search, plus the disc ID for CDs;
    - listening: preview a track in the browser or in a zone;
    - **Import** or **Discard**.
  - **Recordings additionally:** the waveform with cut points (move, add, remove), split and
    merge tracks, trim silence at the start and end, delete a part (phase 3).
- **Import:**
  1. tags and the cover are written into the FLAC files;
  2. the files move to `music folder/Album artist/Album/NN Title.flac`;
  3. a library scan picks them up.
  - **Naming:** "Disc N" subfolders for multi-disc sets; compilations under "Various
    Artists". The naming pattern can be changed in settings.
  - **Unsafe characters** in names are replaced.
  - **An existing album folder:** you choose to add to it, or to use a new folder with
    " (2)".
- **Space:** staging checks the free space and refuses before the disk fills. Drafts stay
  until imported or discarded; a retention time is optional.

### FLAC files
- **The writer:** a full file writer on top of the existing frame encoder:
  - STREAMINFO with the MD5 of the audio, and a seek table;
  - Vorbis comments, including MusicBrainz ids;
  - an embedded PICTURE block.
- **Bit depth:** 16-bit for CDs; the source's own depth for recordings.
- **Verification:** each file is decoded again (symphonia) and compared before the source
  audio is let go.
- **No extra tools:** this works the same on any server, Docker included.

### CD ripping
- **Seeing a disc:** each drive (`/dev/sr*`) is watched (the drive and disc status from the
  CD-ROM ioctl). An audio CD (or a mixed one, data track skipped) starts a rip, if ripping is
  on for that drive.
- **Reading:**
  - `cd-paranoia` (libcdio, run as a separate program) reads each track in secure mode and
    reports progress, retries and errors;
  - the TOC gives the **MusicBrainz disc ID**, computed in Hearth;
  - `cd-info` reads CD-Text where the disc has it.
- **Metadata:**
  - **Lookup:** the disc ID is looked up at MusicBrainz (`/ws/2/discid`), paced like every
    MusicBrainz lookup.
  - **One release:** its artist, album, tracks, year and MusicBrainz ids are used.
  - **Several releases:** the review offers them to choose from.
  - **None:** CD-Text, or "Unknown artist / Audio CD (date)" for you to fill in.
  - **Cover:** from the Cover Art Archive for the release.
- **Verification:** AccurateRip CRCs (v1 and v2) for each track are compared with the public
  AccurateRip database.
  - **The drive's read offset** is set from the AccurateRip drive list by model, or by hand
    in settings.
  - A track that doesn't match shows up as such in the review, with how many retries it
    took.
- **Afterwards:**
  - **Straight to the library:** one MusicBrainz release, every track verified (or not
    found in AccurateRip but read without errors), and "review rips" set to *when unsure*.
  - **Otherwise:** to the review.
  - **Eject:** the disc is ejected when done (switchable).
- **While ripping:**
  - a toast on start and finish;
  - a progress card in the Review page and on the Inputs page: track n of m, speed, retries;
  - **Cancel** and **Eject** buttons.
- **On a bridge:**
  - **Detection and reading:** the bridge watches its own drives and reads them with
    cd-paranoia itself.
  - **Sending:** it streams the PCM to the server over HEP, with a CRC for each chunk (new
    messages: disc inserted with the TOC, rip progress, audio, done, eject).
  - **The server's part:** it computes the disc ID and AccurateRip, encodes and files. A
    bridge needs no internet access.
- **Settings → Ripping:**
  - on/off per drive, on the server and on each bridge;
  - target folder (one of the music folders) and naming pattern;
  - review rips: *always*, *when unsure* (default), *never*;
  - eject when done;
  - read mode: *secure* (default) or *fast*;
  - drive read offset: automatic or a number;
  - FLAC compression level;
  - cover: embedded and/or `folder.jpg`.

### Recording
- **Record button:** on each live input (Inputs page; Now Playing and the player bar while an
  input plays). It starts recording that input's audio at the source's own rate and depth.
  - **Without a zone:** an input records even when no zone plays it. Recording keeps the
    input open.
  - **A recording indicator** (red dot and running time) shows wherever the input shows.
    **Stop** ends it.
  - **Safety stops:** after N minutes of silence (default 10), a maximum length (default
    4 h), or low disk space. Each says why it stopped.
- **Cutting into tracks, best source first:**
  1. **The source's own reports:** a PC's player or a phone saying a new track started. The
     report times are lined up with the audio on the reference clock.
  2. **Silence:** with the existing threshold and minimum length (good for vinyl and CDs on
     line in).
  3. **AcoustID** for each part: it recognises the track and confirms or corrects a cut where
     the recognised length says so.
- **Naming the tracks:**
  - from the source's report, else AcoustID (title, artist, album, MusicBrainz recording),
    else "Track N";
  - parts of the same album become one draft;
  - a session with tracks from several albums becomes one draft per album (or one "Recording
    26 Nov" draft when nothing is known);
  - covers from the source's report or the Cover Art Archive.
- **The edges:** a part cut off mid-track at the start or the end of a recording is marked
  "incomplete" in the review (and left out of the import unless you keep it).
- **Live view:** the recording shows in the Review page as it happens (recording, n tracks so
  far) and becomes ready when stopped.
- **Other people's work:** recordings are for your own use. The plan doesn't make Hearth
  record anything by itself; you press the button.

### Roles (multi-user)
- **Record:** users and admins.
- **Import and discard drafts:** admins (and users if allowed, in the permissions matrix of
  multi-user phase 2).
- **Ripping settings:** admins.
- **A ripped CD** is a draft like any other; who may import it follows the same rule.

## Phases (each committed when you say so)

0. **Housekeeping.** Commit what is waiting (multi-user phase 1; the queue, drag and drop and
   artist picture fixes). Save this plan as `plan/ripping.md`.

1. **The inbox and FLAC files.**
   - **Server:**
     - the FLAC file writer (STREAMINFO with MD5, seek table, tags, picture) with decode
       verification;
     - `staging_dir`, drafts in the database;
     - the import: tags, cover, naming pattern, folder conflicts, scan.
   - **API:** list, get, edit, cover, MusicBrainz fill, import, discard.
   - **Web:** the Review page and a draft's editor (album, tracks, cover, preview, import).
   - **Tests:** drafts made from generated WAVs through a test-only route; files written and
     read back (tags, picture, MD5); the folder layout; conflicts; the UI.
   - **Done, as built:**
     - `hearth_core::flacfile` (fixed 4096-sample blocks, 8–24 bit; STREAMINFO with MD5, a
       seek table reserved up front and patched at the end, Vorbis comments, picture, padding)
       and `hearth_core::md5`; checked against symphonia, `flac -t` and ffmpeg.
     - `src/drafts.rs` (staging, `verify` by decoding and comparing the MD5, naming, import,
       free space), `src/library/drafts.rs` (tables), `src/draftsapi.rs` (routes).
     - A new ability **import** ("Review and import recordings and rips"): admins; users only
       when allowed in the matrix; `/api/drafts*` needs it for reading too.
     - `staging_dir` in hearth.toml (default: `staging` next to the database); naming pattern,
       music folder and folder cover in Settings → Recording and ripping (kv `import`).
     - Import tags the staging files (lofty), copies each to `….flac.part` next to its place
       and renames it, so a scan never sees half a file; on an error the placed files are taken
       back and the draft stays.
     - Preview in the browser only; preview in a zone comes with phase 3.
     - Suites `drafts` (API, 45 checks), `draftsgui` (jsdom), Review pages in `layoutshots`.

2. **Recording.**
   - **The record button** on inputs, Now Playing and the player bar: recording to staging,
     with the indicator and stop.
   - **Cutting and naming:** by source reports, silence and AcoustID; drafts per album; the
     safety stops.
   - **Tests:**
     - a test input playing generated tones with silences, with fake player reports and a
       fake AcoustID;
     - the cut points (exact to a few ms) and the names;
     - silence and length stops;
     - a recording without a zone playing the input.
   - All silent.
   - **Done, as built:**
     - `src/recorder.rs`: one `session.flac` per recording (the source's rate; 16 bit when the
       source says so, else 24), kept with the draft for phase 3; tracks are cut from it
       (`drafts::cut`) and remember their range (`start_sample`, `end_sample`).
     - Cuts: the source's reports (position lined up on the reference clock), moved onto a
       silence within 2 s; else silences (AcoustID's silence settings, 100 ms windows). Names:
       reports, else AcoustID per part (first two minutes), else none ("Track N" on import).
       Albums: one draft each, parts without an album join their neighbour; nothing known:
       "Recording 26 Nov".
     - Not built: AcoustID correcting a cut by the recognised length (cuts are moved by hand in
       phase 3).
     - A new ability **record** (users and admins by default). Saved permission matrices now
       remember which abilities they knew (`known`): ones added later get their defaults.
     - Safety stops in Settings → Recording and ripping (`recording`: `silence_stop_s`, `max_s`); the reason
       is in the draft (`extra.stopped`). A server stopped mid-recording leaves the draft as
       "needs a look".
     - The MPRIS reader now reads the player's name before its position, so the position is
       fresh when reported.
     - Web: record button and REC badge (running time, tracks so far; click to stop) on Inputs,
       the player bar and Now Playing; live state in Review.
     - Suites `recording` (API, 32 checks) and `recordinggui`.

3. **The review editor for recordings.**
   - the waveform per draft with cut points (drag, add, remove);
   - split and merge, trim silence, delete parts, incomplete edges;
   - preview from any point.
   - **Tests:** API (cuts applied to the files exactly) and UI; drag in the real browser
     (layout suite).
   - **Done, as built:**
     - Server: `drafts::levels` (peaks per 10 ms, kept as `levels.bin`), `waveform` (any range,
       any number of steps), `set_parts` (the whole list of parts at once: moved, split, merged,
       deleted or trimmed; names kept by track id; only changed parts cut again; unused files
       removed), `trimmed` (silence trimming, proposed only).
     - Routes: `GET …/waveform`, `PUT …/parts`, `GET …/trim`, `GET …/session/audio`,
       `POST …/play` (a draft's kept tracks in a zone, from a track and position; source
       "draft", not listening history).
     - Web: the waveform in SVG with the parts; cuts, labels and the playhead in HTML on top
       (drag with the mouse or touch, or focus and use the arrow keys: 0.1 s, with Shift 1 s);
       two parts that touch share one cut. Split at the playhead, merge with the next part,
       delete a part, trim silence, Undo, Save cuts; zoom in around the playhead. Listen from
       the playhead (the session file in the browser) or play in the zone.
     - "Incomplete edges" are the tracks marked by phase 2 (not kept by default); the editor
       shows them dimmed.
     - Test drafts can be made like recordings (`session: true`, gaps, tail).
     - Suites `draftedit` (API, 26 checks), `drafteditgui`, the waveform and a mouse drag in
       `layoutshots`.

4. **Ripping on the server.**
   - **The rip:** drive watch; TOC and the MusicBrainz disc ID; cd-paranoia with progress;
     AccurateRip with the drive offset; encoding; straight import or review; eject; cancel.
   - **Settings → Ripping**, and progress cards.
   - **Tests:**
     - a fake drive (`HEARTH_FAKE_CD`: a TOC and WAV tracks, standing in for `/dev/sr0` and
       for cd-paranoia);
     - fake MusicBrainz and AccurateRip servers;
     - disc IDs and AccurateRip CRCs checked against known values;
     - one release, several releases and an unknown disc; a damaged track;
     - straight import and review.
   - **Done, as built:**
     - `src/cdtoc.rs`: the TOC from `cd-info` (and CD-Text), the MusicBrainz disc ID (checked
       against MusicBrainz's documented example), AccurateRip's disc IDs, URL, file entries and
       CRCs v1/v2 (5 sectors left out at the disc's edges; an enhanced CD's audio ends 11400
       sectors before its data).
     - `src/ripper.rs`: drives `/dev/sr*` (`HEARTH_CD_DEVICES`), the drive-status ioctl every
       2 s; a disc put in rips by itself, one already in at startup waits for Rip. `cd-info`
       and `cd-paranoia -e` (fast: `-Z`; offset: `-O`) as programs (`HEARTH_CDINFO`,
       `HEARTH_CDPARANOIA`, `HEARTH_EJECT`); progress from the WAV's size, read problems from
       cd-paranoia's messages; WAV → FLAC 16 bit with the CRCs on the way, checked by decoding.
     - Names: the disc ID at MusicBrainz (`discid/…`); one release: names, year, recordings,
       cover; several: offered in Review (choosing one applies only that disc of a set); none:
       CD-Text, else "Unknown artist / Audio CD (date)".
     - Straight import when sure (or "never"); else Review with the reason in the draft. An
       existing album folder sends it to Review too. Each track's note keeps its AccurateRip
       result, CRCs and read problems.
     - The drive offset is a setting (0 when unset); looking it up in AccurateRip's drive list
       by model is left out (its file format isn't documented well enough to rely on).
     - FLAC compression level: not a setting (Hearth's encoder has one level).
     - `folder.jpg`: the import setting "cover in the album folder" (written as cover.jpg).
     - Tests never see this machine's drives: `run.sh` sets `HEARTH_CD_DEVICES=""`.
     - Web: drive cards (progress, Rip, Cancel, Eject) in Review and Inputs, toasts, AccurateRip
       chips per track, the release chooser, Settings → Recording and ripping → Ripping.
     - Suites `ripping` (API, 36 checks), `rippinggui`, the drive card in `layoutshots`.

5. **Ripping on bridges.**
   - **HEP:** disc inserted, progress, audio with CRCs, done, eject, cancel.
   - **The bridge:** watches its drives and reads them with cd-paranoia.
   - **The server:** files the rip as if the drive were its own. Settings show the drives per
     bridge.
   - **Tests:** a fake bridge with a fake drive; a dropped connection mid-rip (it resumes the
     track or fails clearly); arm64 under qemu as for the other bridge suites.
   - **Done, as built:**
     - HEP 29 CdDrives, 30 CdCommand (toc, read, cancel, eject), 31 CdEvent (toc with cd-info's
       output, progress, done, error), 32 CdAudio (drive index, track, byte offset, CRC-32, raw
       PCM in 64 KB pieces). Bridge feature `cd` when libcdio's tools are there.
     - `hearth_core::cdrom`: drives, disc status, names, the tools, shared by server and bridge.
     - `hearth-bridge/src/cd.rs`: reports drives every 2 s when they change; reads with
       `cd-paranoia -r N -` and streams; no internet access needed.
     - The server's ripper treats a bridge's drive as one of its own (`<bridge>-<drive>`,
       "CD drive … on <bridge>"): the server parses the TOC, checks every piece's CRC and
       offset, writes the WAV and runs the same pipeline. A bridge that goes away mid-track is
       waited for (`HEARTH_BRIDGE_CD_WAIT_S`, default 60 s) and the track read again once; if
       it doesn't come back the rip fails and the draft says why.
     - Suites `bridgecd` and `bridgecdarm64` (the arm64 bridge under qemu).

6. **The Pi image.**
   - **Packages:** cd-paranoia and cd-info (libcdio-utils) in both variants.
   - **Drive access:** the `hearth` user in the `cdrom` group.
   - **Staging on `/data`.**
   - `check.py` checks them; the image README explains ripping and recording.
   - **Done, as built:** packages `libcdio-utils` (cd-info) and `cd-paranoia` (trixie has them
     separately); `hearth` in `cdrom`; the server variant's config gets
     `staging_dir = /data/hearth/staging` and a second music folder `/data/hearth/music` for
     imports (USB drives and shares are mounted read-only). Imports without a chosen folder go
     to the first writable music folder. `check.py`, `tests/pi/test_setup.py` and the README
     follow. The image wasn't rebuilt here (pi-gen needs privileged Docker).

## Order
- Phase 1 comes first: recordings and rips both end up as drafts.
- Phases 2 and 3 (recording) and phases 4 and 5 (ripping) don't depend on each other. Either
  pair can come next.
- Phase 6 goes with phase 5.

## Verification
- **Every phase:** its suites, the full `tests/run.sh`, the server rebuilt and restarted.
- **No real hardware in tests:** fake drives, fake inputs and fake services only.
  - Recordings come from generated test tones, silent outputs only.
  - The real CD and the real recordings are yours to try.
- **Files are checked by reading them back:** tags, picture, MD5 against the source audio, and
  the folder layout.

## Afterwards (2026-11-27)
- **Year and genre** of recordings and rips come from MusicBrainz after cutting (the release
  AcoustID found, else the album by exact artist and title; genres fall back to the artist's).
  Drafts waiting from before are filled at startup. "Fill from MusicBrainz" sets the genre too.
- **How music came into the library** (`origins` table, `src/library/origins.rs`): an import
  notes each file's origin (recording with its input, device and kind; CD rip with its drive,
  disc ID and each track's AccurateRip result; who imported it, or Hearth by itself) and writes
  it into the file as `HEARTH_ORIGIN` ("rip; CD in …; 2026-11-27"). Files without a note were
  added outside Hearth ("added as files", dated by their album's first appearance). Shown on the
  album page and in track details; searchable as `origin:recording`, `origin:rip`, `origin:files`.
