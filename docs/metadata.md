# Covers and metadata

Hearth lets you fix names, numbers and covers without touching your files. Edits are kept in
Hearth's database and applied on every scan. When you're happy with them, you can write them
into the files too. Editing needs the *metadata* permission (admins by default; see
[users](users.md)).

## Covers

The pencil on an album's cover (or **Change cover…**) opens the cover dialog:

- **Upload:** pick a file or drop one. Large pictures are scaled to 3000 px in the browser.
- **Search:** filled in with the artist and album. Sources are the Cover Art Archive, iTunes,
  Deezer and, with a personal token in Settings → Metadata and recognition, Discogs. Results show their size
  and source; click one to preview and **Use this cover** to take it.
- **Restore original** goes back to the cover from the files, the folder or the online
  lookup.

A cover you set stays when the library is rescanned.

## Editing a track

**Edit info…** on a track row (the pencil icon) opens all of its fields: title, artist,
album, album artist, track and disc number, year, genre. Edited fields are marked and each has
a reset button to go back to what the file says.

## Editing an album

**Edit** on the album page opens the album's fields (album, album artist, year, genre, which
apply to every track) and a grid of all its tracks below: number, title and artist, editable
in place. Tab and Enter move between cells like in a spreadsheet.

![Editing an album](images/album-edit.png)

Changing the album or album artist regroups the tracks, and the cover follows.

## Editing several tracks at once

Select tracks with their check boxes (Shift-click for a range, or **Select all**), then
**Edit** in the selection bar. Each field shows the value the tracks share, or "(several)".
What you change applies to all of them; untouched fields stay as they are.

The dialog has tools:

| Tool | What it does |
|---|---|
| **Find and replace** | In one field, with optional regular expressions and a live preview. |
| **Numbering** | Numbers the tracks in their current order, optionally per disc. |
| **Capitalisation** | Title Case or Sentence case. |
| **From the file name** | Reads fields from the file name with a pattern like `%n - %t`. |
| **Fill from MusicBrainz** | Search for the release, pick it, and its tracks are matched by number and length. A before/after table shows the changes before anything is applied. |

## Writing to files

**Write to files…** on the album page (and for a selection) puts your edits into the files:

1. Hearth shows which fields it will write to which files.
2. You choose whether a custom cover goes into the folder as `cover.jpg`, is embedded, or
   both.
3. You confirm. Only the edited fields are written; every other tag in the file stays.

Afterwards the edits that are now in the files are cleared from the database. Folders that
aren't writable are refused, and the result lists what failed per file. Nothing is ever
written unless you start it. FLAC, MP3, M4A and Ogg files are supported.

## Tags and genres

Genres and your own tags are separate from these fields; see [tags](tags.md).
