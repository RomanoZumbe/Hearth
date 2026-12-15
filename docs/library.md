# Library

Hearth builds its library from the music folders in `hearth.toml` (`music_dirs`). It reads the
tags in your files and never changes them unless you ask it to
([metadata](metadata.md#writing-to-files)).

## Albums

**Albums** is the start page (you can choose another in Settings → Layout).

![Albums](images/albums.png)

- **Cover size:** Auto, S, M or L at the top right. Each browser remembers its own.
- **Sort** by artist, title, year or recently added.
- Hover over a cover and press the **play button** to play the album in the current zone.
- Streaming albums you added to your library ([streaming](streaming-and-radio.md)) appear
  here too, with a small badge. So do the albums you saved in **Spotify**, once your Spotify
  account is connected ([Spotify in your library](streaming-and-radio.md#spotify-in-your-library)).
- **Source:** All · Mine · Spotify at the top right shows everything, only your own music or
  only Spotify's. Albums, Artists and Playlists each remember their choice. It's there as soon as
  a service is connected.
- **One album, several sources:** an album you have and also saved on Spotify (or linked from
  TIDAL) shows once, as your own copy, with a small mark for the other sources. Editions count
  as the same album ("Remastered", "Deluxe Edition"). On its page, **Source** (Mine · Spotify)
  switches to the other version; the browser remembers your choice for that album, and its card
  shows that version from then on. The Spotify filter always shows the Spotify version, Mine
  your own.

### For you

People who are logged in get **For you** rows above the albums:

![For you](images/for-you.png)

- **Recently played.**
- **Played a lot, not lately:** albums with at least three plays but none in the last 30 days.
- **More like your favourites:** albums by artists you don't know yet that share genres and
  tags with your favourites and most played artists (at most two per artist).
- **New from artists you like:** albums added in the last 30 days by artists you play.

With the **Mixes** plugin on, For you also has your mixes, mood mixes, smart playlists and radio:
see [mixes, smart playlists and radio](for-you.md).

## An album

![An album page](images/album.png)

The top shows the cover, title, artist, year, track count, length and quality, how the album
came into the library ("Added as files", "Ripped from a CD", "Recorded from Turntable", see
[origins](#how-music-came-into-the-library)), and its genres and tags.

| Button | What it does |
|---|---|
| **Play** | Plays the album now in the current zone. |
| **Play next** | Puts it after the current track. |
| **Add to queue** | Adds it to the end of the queue. |
| **Add to playlist** | Adds every track to a playlist. |
| **Favourite** | Marks the album as a favourite (yours, when you're logged in). |
| **Details** | The detail panel: large cover, folder, files, formats, bit rate, ReplayGain, where the cover came from, and information from MusicBrainz and Wikipedia. |
| **Edit** | Edit the album's information ([metadata](metadata.md)). |
| **EQ** | An EQ for this album on chosen speakers ([EQ](eq.md#eq-per-album-or-track)). |

The pencil on the cover changes it ([covers](metadata.md#covers)).

**Track rows:** click a track to play the album from there. The icons at the end of a row
are: favourite, tags, add to playlist, track details, edit info, EQ for this track, select,
play next and add to queue. **Track details** shows the file, its audio properties, the
loudness analysis and all tags:

![Track details](images/track-details.png)

### Selecting several tracks

Check boxes on track rows (album, tag, playlist and search pages) select tracks;
Shift-click selects a range, and **Select all** takes them all. The selection bar then offers
**Edit**, **Add to queue** and **Tag** for all of them.

### Compilations and featured artists

- Tracks with several artists (`;`, ` / `, `feat.`) count for each of them. Each artist's page
  has **Appears on** for albums they are only featured on.
- Artists who appear only on compilations still get a page with their songs.
- Compilations without album-artist tags are merged into one album.

## Artists

**Artists** lists everyone in the library, alphabetically, with their pictures, and the artists
you follow on Spotify, marked. An artist you have and follow is one entry: it counts for both
Mine and Spotify in the source filter, and its page shows your saved Spotify albums of theirs
under **On Spotify**, with a link to all their releases.

![An artist page](images/artist.png)

An artist page shows their albums, **Play latest album**, **Favourite**, and **About & news**:
a panel with the Wikipedia summary, members and links (**Info**), and their latest releases
and news headlines (**News**). Click the picture to enlarge it.

Online information is fetched only when you open the panel, and is cached. Switch it off with
`online_info` and `artist_news` in [configuration](configuration.md#online-lookups).

## Artwork

- **Covers from your files win:** a picture in the album folder (cover.jpg, folder.jpg …) or
  embedded in the files.
- **Missing covers** are downloaded from the Cover Art Archive, and artist pictures from
  Wikimedia Commons, both found through MusicBrainz and Wikidata (`online_artwork`). Only
  exact matches are used.
- **A wrong download** can be removed. Hearth won't fetch it again.
- **Your own cover:** see [covers](metadata.md#covers).

## Playlists

![Playlists](images/playlists.png)

**Playlists** lists your playlists and your **favourite tracks** (the heart on a track row).
Playlists and favourites can hold Spotify tracks too, mixed with your own.
Your Spotify playlists (your own and those you follow) and your Spotify **Liked Songs** appear
next to them, marked; the source filter shows either kind alone. Playing them puts their tracks
into Hearth's queue ([Spotify in Hearth's queue](streaming-and-radio.md#spotify-in-hearths-queue)).

- **New playlist** at the top right, or **Add to playlist** on any album, track or
  selection.
- **Save as playlist** in the queue and in the zone panel saves what's queued. Radio and
  inputs in the queue are left out.
- On a playlist's page, drag tracks to reorder them and remove what you don't want.
- Playlists are stored by file path, so they survive rescans and a moved library folder that
  keeps its layout. Missing files are skipped and come back when the file does.

With [accounts](users.md), a playlist has an owner and is:

| Visibility | Who sees it | Who changes it |
|---|---|---|
| **Private** | Only the owner. | The owner. |
| **Shared** (default) | Everyone. | The owner and admins. |
| **Collaborative** | Everyone. | Anyone may add; people who may make playlists may reorder; everyone may move and remove what they added. |

## Favourites

The heart marks albums, artists and tracks as favourites. With accounts, everyone has their
own. `is:fav` in [search](search.md) finds yours, and **For you** uses them.

## How music came into the library

Hearth remembers how each album arrived:

| Origin | Shown as | Search |
|---|---|---|
| Files in your music folders | "Added as files" | `origin:files` |
| A recording of a live input | "Recorded from Turntable (Living room Pi)" | `origin:recording` |
| A ripped CD | "Ripped from a CD in …" | `origin:rip` |
| Imported in Review | "Imported in Review" | `origin:import` |

It shows on the album page and in track details ("Came into the library"). Files imported from
Review also carry a `HEARTH_ORIGIN` tag, so the origin survives a fresh database.

## Rescanning

- Local folders are watched: new, changed and removed files show up after about five seconds.
- Network shares are rescanned every `rescan_minutes` (default 60).
- **Rescan library** at the bottom of the sidebar scans now (admins).
- A changed file keeps its playlists, tags and history.
