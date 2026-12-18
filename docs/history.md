# History and reports

Hearth keeps a history of what you listen to: library tracks, radio, live inputs and streaming
on Sonos. **History** in the sidebar shows it as a list, as charts, and as a year in review.

## Played

![History](images/history.png)

Every play, newest first, grouped by day, with where it played and on which speakers.

- **Filters:** source (library, radio, inputs, streaming), person, speakers, physical medium,
  and *counted plays only*.
- A play **counts** by the Last.fm rule: at least 30 seconds, and half the track or four
  minutes. Shorter plays are kept as *skipped*.
- Radio: one play per song when the station sends titles, otherwise one per listening session.
- Not recorded: addresses played with `history: false` (the API's
  [`/api/zones/{id}/url`](api.md#zones-and-playback)), e.g. the sound of a film that Haven
  plays on a zone.
- Delete a single play with its ×, or a whole day with **Remove day**.
- **Record** (top right) pauses and resumes the history. **Keep** sets how long plays are kept
  (forever by default).

## Reports

Every report tab has a period (this week, this month, this year, all time, or custom), the same
filters, and *plays* or *time* as the measure. Every chart can also be shown as a **table**.

| Tab | What it shows |
|---|---|
| **Overview** | Totals (plays, listening time, artists, albums, days with music, longest streak) and listening per day, with top artists and albums |
| **Top** | Artists, albums, tracks, genres and other tag categories as ranked bars; click to open |
| **Time** | When you listen: hour by weekday, the last year day by day, and plays per day, week or month |
| **Places** | Zones, speakers, sources, physical media (vinyl vs. digital) and quality |

![Overview](images/history-overview.png)

![Top artists](images/history-top.png)

![When you listen](images/history-time.png)

## Year in review

A page per year that reads like a story: how long you listened, your artist, albums, tracks and
genres of the year, artists new to you, the busiest month and day, the longest session, the
hour you listen most and your favourite zone.

![Year in review](images/history-year.png)

## People

With [accounts](users.md), plays belong to whoever started them, and everyone sees their own
history and reports. Admins can pick anyone (or everyone) in the person filter, and get a
**People** tab:

- who listens how much;
- top artists per person, side by side;
- favourites two or more people share;
- how alike two people's taste is (0–100, with the artists they share);
- who starts what, where.

Guests and devices count for the household. A live input counts for whoever started it in
Hearth. Spotify's devices are started from the Spotify app, so their plays count for the person
chosen under **Spotify plays count for** (Settings → Streaming and radio → Spotify;
[streaming](streaming-and-radio.md#speakers-in-the-spotify-app)), by default whoever connected
the account.


## Listening together

Plays from a [shared listening session](users.md#shared-listening) count for everyone who was
there. They count for whoever started the play, and as "listened along" for the others. Your
history marks those plays. Reports include both kinds; `how=started` or `how=along` in
`/api/reports/*` limits them to one. The People report shows how many plays each person
listened along to.
