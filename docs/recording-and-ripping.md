# Recording and ripping

Hearth can bring new music into your library: it **records** live inputs (a turntable, a tape
deck, the system audio of the server or of any computer running a [bridge](bridges.md), a phone's
sound through the [Android app](android.md)) and **rips** audio CDs. Both end up in **Review**, an inbox where you
check names and cover before the files go into your music folder.

## Review

![Review](images/review.png)

**Review** in the sidebar lists the drafts waiting, with a count in the menu. Each card shows
the album, its source, the number of tracks and the length. Free space for drafts shows below.

Open a draft to check it:

![A ripped CD in Review](images/review-rip.png)

- **Album fields:** album, album artist, year, genre, and whether it's a compilation. They're
  saved as you type.
- **Tracks:** number, disc, title and artist, each editable; untick a track to leave it out.
  The play button listens to it in the browser.
- **Fill from MusicBrainz:** search for the release, pick it, and the album and track names are
  filled in (with the cover, year and genres).
- **The cover:** the pencil uploads one or searches for it, like for albums
  ([covers](metadata.md#covers)).
- **Goes to** shows the folder the files will be written to.
- **Import** writes tagged FLAC files into your music folder and adds them to the library. If
  the album folder exists already, Hearth asks whether to add to it or make a new folder
  ("… (2)").
- **Discard** throws the draft away.

The files are written next to their final place and renamed when complete, so a scan never
sees half a file. Every file is decoded and checked against its checksum first.

Reviewing needs the *import* permission (admins; users when allowed, see [users](users.md)).

## Recording

The **record button** is next to each input on the Inputs page, in the player bar and on Now
Playing while an input plays. Recording works even when no zone plays the input.
Spotify's inputs have it only when **Allow recording Spotify** is on, in
Settings → Streaming and radio → Spotify (see [streaming](streaming-and-radio.md#speakers-in-the-spotify-app)).

While it records, a **REC** badge shows the running time and the tracks found so far; click it
to stop. A recording also stops by itself:

- after a long silence (10 minutes by default; the side of a record has ended and nobody
  turned it over);
- at the longest length (4 hours by default);
- when the disk is getting full.

Both limits are in Settings → Recording and ripping → Recording.

### Tracks and names

Hearth cuts a recording into tracks and names them by what it knows:

1. **What the source reports:** a computer's media player or a phone tells Hearth when a track
   changes. The cut is moved onto the nearest silence.
2. **Silences** in the audio, for turntables and tape.
3. **AcoustID**, when it's set up ([inputs](inputs.md#acoustid)), names the parts it recognises.

Tracks of different albums become separate drafts. A recording nobody could name is called
"Recording 26 Nov". The first and last track are often cut off; they're marked *incomplete*
and left out unless you tick them.

If the cut fails (for example, the disk is too full for the track files), the draft shows
**Needs a look** with the reason. The recording itself is kept whole. Make room and press
**Cut again**: it is cut the same way, with the source's reports, or edit it by hand in the
editor. The tracks need about as much room as the part of the recording they cover.

### The recording editor

A recording's draft has an editor with the whole recording's waveform and the tracks on it:

![The recording editor](images/recording-editor.png)

- One **marker** (a part's start, end, or the cut between two parts) is always selected,
  shown in orange with its time above the waveform; the playhead is on it, so **Listen**
  plays from there. ⏮ and ⏭ select the previous and next marker; clicking or dragging one
  selects it.
- **Correct the marker** with −1 s, −0.1 s, +0.1 s and +1 s, or the arrow keys when it has the
  focus (0.1 s, 1 s with Shift). After each change you hear it at once: a start's first
  second, an end's last second before the marker, a cut between two parts the second before
  and after it. **Hear** plays that again. Dragging a marker plays it when you let go.
- **Click the waveform** to move the playhead, also while it plays.
- **Split at playhead**, **Merge with next**, **Delete** a part.
- **Trim silence** proposes trimmed edges for every part.
- **Undo**, and **Save cuts** when it's right.
- **Zoom** in around the playhead.
- **Listen** from the playhead in the browser, or **Play in the zone**.

Only the parts you changed are cut again.

## Ripping CDs

Put an audio CD into a drive on the server or on a [bridge](bridges.md) and Hearth rips it by
itself. A disc that's already in when Hearth starts waits for you to press **Rip**.

1. **Names:** the disc ID is looked up at MusicBrainz. One match gives the names, year,
   cover and genres. Several matches (different editions) are offered in Review to choose
   from. No match: CD-Text if the disc has it, otherwise "Unknown artist / Audio CD".
2. **Reading:** `cd-paranoia` reads the disc, in secure mode (retries damaged parts) or fast
   mode.
3. **Checking:** every track is compared with AccurateRip, which says whether other people's
   rips of the same disc came out the same.
4. **Encoding:** to FLAC (16-bit), checked by decoding.
5. **Filing:** straight into your music folder when Hearth is sure, or into Review.

Drive cards in Review and on the Inputs page show the progress, with **Rip**, **Cancel** and
**Eject**. Each track in Review gets an AccurateRip chip, and read problems are noted.

**Settings → Recording and ripping → Ripping:**

| Setting | Choices |
|---|---|
| **Drives** | Each drive on or off |
| **Review rips** | Always · When unsure (several releases, unknown disc, read problems, existing folder) · Never |
| **Eject the disc when done** | On or off |
| **Secure reading** | On (slower, retries damaged parts) or off (fast) |
| **Drive read offset** | Your drive's offset in samples, for exact AccurateRip matches (0 when unset) |

On Linux the server needs libcdio's tools: `cd-info` and `cd-paranoia` (Debian `libcdio-utils`
and `cd-paranoia`; Gentoo `dev-libs/libcdio` and `dev-libs/libcdio-paranoia`, which names the
program `libcdio-paranoia`: Hearth finds it under either name). A bridge needs them too, but no internet access: it only reads the disc and sends the audio.

**On Windows** nothing extra is needed: Hearth reads through Windows' own CD interface. Secure
reading reads every block twice and keeps it when both agree; otherwise it reads again, up to
eight times, emptying the drive's cache in between. A block that never settles is kept and the
track goes to Review, as on Linux. The read offset, AccurateRip and Review work the same.

## Settings → Recording and ripping

![Settings → Recording and ripping](images/settings-import.png)

- **Music folder:** which of your `music_dirs` imports go to.
- **Files:** the naming pattern, `{albumartist}/{album}/{track} {title}` by default. Available:
  `{albumartist}` `{album}` `{year}` `{genre}` `{disc}` `{track}` `{title}` `{artist}`. Sets of
  several discs get "Disc N" folders unless the pattern has `{disc}`.
- **Also put the cover in the album folder** as `cover.jpg` (it's always embedded in the
  files).
- **Recording** and **Ripping** as above.

Drafts wait in `staging_dir` (by default `staging` next to the database) until they're
imported or discarded.

Imported albums remember where they came from: "Recorded from Turntable", "Ripped from a CD"
([origins](library.md#how-music-came-into-the-library)).
