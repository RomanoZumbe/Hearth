# Search

The search box at the top searches artists, albums, tracks, tags and playlists as you type.
Press `/` anywhere to jump to it.

![A search with fields, OR and a year range](images/search.png)

Plain words must all appear in a track's title, artist or album. For more, Hearth has a small
query language: fields, comparisons, `AND`/`OR`/`NOT` and parentheses. The result page offers
**Play all** and **Add to queue** for everything it found, plus matching playlists.

## Fields

| Field | Also written | Example | Matches |
|---|---|---|---|
| `title` | `t`, `name`, `song` | `title:intro` | Track title |
| `artist` | `a`, `by` | `artist:"miles davis"` | Track or album artist |
| `album` | `al` | `album:blue` | Album title |
| `tag` | `tags` | `tag:christmas` | A tag in any category |
| *category* | | `genre:jazz`, `occasion:dinner` | A tag in that [tag category](tags.md) |
| `year` | `y`, `date` | `year:1977`, `year:1970..1979`, `year:>=2000` | Album year |
| `format` | `codec`, `type` | `format:flac` | flac, mp3, aac/m4a/alac, ogg, opus, wav, aiff, wavpack, ape |
| `rate` | `samplerate`, `sr`, `khz` | `rate:>48k`, `rate:96khz` | Sample rate |
| `bits` | `bitdepth`, `depth` | `bits:24` | Bit depth |
| `duration` | `length`, `len`, `time` | `duration:>8m`, `duration:<90s`, `duration:3:30` | Track length |
| `playlist` | `pl` | `playlist:"road trip"` | Tracks in a playlist |
| `path` | `file`, `folder` | `path:bootlegs` | File path |
| `origin` | `from`, `source` | `origin:rip` | How it came in: `recording`, `rip` (or `cd`), `import`, `files` |
| `bpm` | `tempo` | `bpm:120..128`, `bpm:>140`, `bpm:90` | Tempo in beats per minute; a single number matches within 3 BPM |
| `energy` | | `energy:>0.7`, `energy:>70%` | How intense it sounds, 0–1 (or a percentage); a single number means at least that |
| `dance` | `danceability` | `dance:>60%` | A strong, regular beat at a danceable tempo, 0–1 |
| `key` | | `key:"A minor"`, `key:Am`, `key:C#`, `key:"Db major"` | Musical key (enharmonics match: C# = Db) |
| `camelot` | | `camelot:8A` | The key as a Camelot code (for smooth DJ-style transitions) |
| `mood` | `moods` | `mood:calm` | A mood from the sound: `calm`, `focus`, `energetic`, `party`, `melancholic`. If you also have a tag category called "Mood", its tags match too |
| `is` | `has` | `is:fav` | See below |

`is:` takes:

| Value | Matches |
|---|---|
| `is:fav` (`favorite`, `favourite`, `liked`) | Your favourite tracks |
| `is:hires` (`hi-res`) | More than 16 bit or more than 48 kHz |
| `is:lossless` / `is:lossy` | By format |
| `is:tagged` / `is:untagged` | Tracks (or their albums) with or without any tag |

Tempo, energy, danceability, key and moods come from Hearth's own audio analysis, which runs in
the background (Settings → Music folders shows how far it has got). Moods are relative to your
library: "energetic" is the energetic end of *your* music, so a library of quiet jazz has one
too. Tracks the analysis hasn't reached yet don't match these fields.

## Comparisons and ranges

- `year:1970..1979` is a range, both ends included.
- `>`, `>=`, `<`, `<=` compare: `rate:>48k`, `year:<1960`.
- Units: `k`/`khz` for rates (`96k` = 96000), `m`/`min` and `s` for lengths (`8m`, `90s`), or
  `m:ss` (`3:30`).

## Combining

- Conditions next to each other must all match (`AND` is implied).
- `OR` matches either: `genre:rock OR genre:metal`.
- `NOT` or a leading `-` excludes: `-tag:christmas`, `NOT (mood:sad OR mood:dark)`.
- Parentheses group: `(genre:jazz OR genre:soul) year:1960..1969`.
- Quotes keep spaces together: `artist:"the beatles"`.
- `*` is a wildcard in tag names and text: `tag:*jazz*`.

Conditions are checked per track. A track carries a tag when it has it, or when its album has a
tag you set by hand. Albums and artists in the results are those of the matching tracks.

A query with a mistake says what's wrong and where.

## Examples

```text
genre:"stoner rock" OR genre:"blues rock" year:2010..2019
is:hires format:flac -genre:classical
artist:davis year:<1970 duration:>10m
origin:recording
mood:calm NOT tag:christmas
is:untagged
```

## The filter builder

**Filters** at the top right of the search page builds the same queries from drop-downs: a
list of conditions joined with "all" or "any", each of which can be negated. It edits the
query in the search box, so you can switch between the two. A query with nested groups can
only be edited as text.
