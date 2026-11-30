# Mixes, smart playlists and radio

**For you** on the start page ([library](library.md#for-you)) shows Hearth's own rows: recently
played, played a lot but not lately, more like your favourites, new from artists you like.
The **Mixes** plugin adds more rows:

- mixes made from your listening;
- mood mixes;
- smart playlists;
- a radio that keeps going.

The Mixes plugin comes with Hearth, switched off. An admin switches it on in
**Settings → Plugins** and approves what it asks for:

- reading the library and the listening history;
- its own storage;
- controlling zones, to keep a radio's queue filled;
- events.

## Your mixes

Each person gets their own, made from what they played. Guests, Home Assistant and the knob
get the household's, from everyone's listening. They are made again every night at 04:00, or
when they are older than 20 hours. **New mixes** on For you makes yours again straight away.

| Mix | What's in it |
|---|---|
| **On repeat** | what you played most in the last 30 days |
| **Forgotten favourites** | tracks you played a lot, or marked as favourites, but haven't heard for 90 days |
| **Discover in your library** | tracks you've rarely or never played, in the styles you play most |
| **Daily mix 1–3** | your three biggest styles: favourites mixed with tracks you haven't played much, different every day |

Every mix follows the same rules:

- no track twice;
- no artist more than twice in a row (unless only that artist is left);
- tracks you mostly skip are left out.

The size is set in the plugin's settings (50 tracks to start with).

## Moods

**Calm**, **Focus**, **Energetic** and **Party**, drawn from the whole library, with your own
artists first:

- Once Hearth has analysed the sound of your music (tempo, energy, danceability), the moods
  come from that. They are relative to your library, so even quiet jazz has an energetic end.
  The same moods work in [search](search.md) (`mood:calm`).
- Before that, the genres decide: ambient and classical are calm, jazz and soundtracks help
  you focus, rock and metal are energetic, and dance, house and hip hop are for a party.

You can switch mood mixes off in the plugin's settings.

## Smart playlists

A smart playlist is a saved [search](search.md), such as `genre:jazz year:1950-1969` or
`is:fav -artist:"Miles Davis"`. You can add:

- **an order:** random, title, artist, recently added, newest first, most played, least played,
  or tempo;
- **a limit:** at most so many tracks, or so many minutes.

It is worked out again each time you open or play it, so it's always up to date. `is:fav` means
the favourites of whoever made it.

- **Make one:** **Smart playlist** under the rows on For you. While you type, the editor shows
  how many tracks the search finds, and the first few.
- **Change or delete them:** **Manage**. Only the person who made a smart playlist changes it.
- **Who sees it:** only you, unless you tick **Everyone in the household sees it**.

## Playing a mix

Every card on For you has three actions:

- **Play** (the button on the cover) replaces what plays in the current zone.
- **Shuffle** plays the same tracks in a random order.
- **Keep as playlist** saves today's tracks as an ordinary playlist of yours, which doesn't
  change any more.

Mixes play with your own rights. A zone you may only view, a zone's limits and party mode
apply as they do everywhere else. In party mode, a mix someone adds becomes a request.

## Radio

**Start radio** plays tracks like a track, an album or an artist, and keeps adding more while it
plays. Start one from:

- a track's actions (**Start radio**);
- **Radio** on an album or artist page;
- **Radio: …** on For you (more like what you played last).

**What "like" means:**

- the same artists;
- the same genres;
- a similar era;
- a similar sound, when Hearth has analysed it;
- tracks people played in the same sessions.

The radio drifts slowly away from where it started instead of repeating it, and never plays a
track twice.

**When it adds more:** when fewer than five tracks are left in the queue, it adds the next ten.
The number is in the plugin's settings.

**Steering:** while a radio plays, Now Playing shows **More like this** and **Less like this**.
Skipping a track in its first 30 seconds counts as "less like this".

**When it stops:**

- when you play something else in the zone;
- when the zone refuses what it adds (its limits);
- when party mode turns what it adds into requests: then the guests decide.

**Who:** listeners can play what a radio starts with, but only users and admins keep a radio
going or steer it.

## Outside the web app

- **Home Assistant:** the media browser's **For you** lists the plugin's rows (Your mixes, Moods,
  Smart playlists, Radio); each item plays whole ([Home Assistant](home-assistant.md)).
- **The knob:** **For you** in its menu lists the same items; one plays in the knob's zone
  ([knob](knob.md)). From the knob, a radio plays its first batch but doesn't keep going.
- **AI tools:** an AI tool connected over MCP can start a radio (`start_radio`) while this
  plugin is on ([AI tools](ai-mcp.md)).
