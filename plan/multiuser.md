# Plan: multi-user mode

Status: all phases done (0–6 on 2026-11-26, 7–11 on 2026-11-28).

## Context
You want people to log in with their own accounts. They can add to playlists and queues at the
same time. Roles decide what each person may do. Statistics are kept per user and about the
users together. Separately, the current queue can be saved as a playlist.

**Your decisions (2026-11-26):**
- **Accounts:** admins create them. The first start creates an admin.
  - People log in with a password.
  - On shared screens (a tablet, a Pi kiosk) they switch quickly with a 4–6 digit PIN.
- **Without logging in:** a guest is a listener, on the home network only. Admins can switch
  guests off.
  - Devices (Pi kiosks, bridges, phones as speakers, the Android app's speaker) keep working
    with device tokens.
- **Playlists** have an owner and are private, shared (others can play them) or collaborative
  (others can add to them and reorder them, as their role allows). Existing playlists become
  shared, owned by the admin.
- **Roles:**
  - **Admins** change everything: metadata, covers, settings, EQ, tags, users.
  - **Users** add to and reorder playlists and queues.
  - **Listeners** only add.
  - Once a playlist or queue plays, **only admins replace it** with something new; users and
    listeners can pause.
- **Extras (all four of my ideas):**
  - party mode with requests, including your **auto-approve** switch (everything goes in
    until it's switched off);
  - per-user favourites, profiles and "For you";
  - zone permissions and limits;
  - activity and avatars.
- **Added the same day:** per-user album and track EQ, shared listening sessions, and an
  admin change log with undo.

**Already in place:**
- **Access today:** an optional shared access key (`access_key`), remembered in an HttpOnly
  cookie; kiosk tokens for bridges; stream addresses stay open for renderers (Sonos can't log
  in).
- **Appearance profiles** are per device, not per person.
- **Queue and playlist edits** address items by position (`move from → to`, `remove index`),
  which goes wrong when two people edit at once.
- **Clients that can't log in:** the MPD protocol server, UPnP/DLNA control, Snapcast.
- **The listening plan** has an optional "per person" phase (5). Users replace it: plays are
  attributed to users.

## Roles and what they may do (defaults; admins can adjust the matrix)

| | Admin | User | Listener / guest |
|---|---|---|---|
| Play when the zone is idle | ✓ | ✓ | ✓ *(assumed; otherwise listeners could never start music)* |
| Replace what's playing (play an album/playlist now, clear the queue) | ✓ | – | – |
| Add to the queue (end, or next) | ✓ | ✓ | ✓ (in party mode: as a request) |
| Reorder or remove queue items | ✓ | ✓ (also others' items) | own items only |
| Pause and resume | ✓ | ✓ | ✓ |
| Skip, seek, volume | ✓ | ✓ | – (volume within their zone limits, if set) |
| Group zones, transfer playback | ✓ | ✓ | – |
| Own playlists: create, edit; save the queue as a playlist | ✓ | ✓ | – |
| Add to collaborative playlists | ✓ | ✓ | ✓ |
| Favourites, own appearance profile | ✓ | ✓ | ✓ (guests: per device) |
| Metadata, covers, tags, write to files | ✓ | – | – |
| EQ (speakers, albums/tracks), settings, devices, bridges, users | ✓ | – | – |
| Delete history, see others' statistics | ✓ | own only | own only |

## How it fits together
- **Users:**
  - **Data:** a `users` table with name, role, avatar, password hash (Argon2id), optional
    PIN hash, created and last seen; and a `sessions` table, revocable. Sessions use an
    HttpOnly cookie; scripts can use API tokens.
  - **Login:** wrong passwords are slowed down and limited per address.
  - **Transport:** HTTPS is recommended; the TLS listener exists and the login page points
    to it.
- **Upgrading an existing Hearth:**
  - Until the first admin is created, everything works as today (open, or with the shared
    key).
  - The setup page creates the admin. The old shared key becomes the device key for bridges
    and kiosks.
- **Devices:**
  - Bridges, Pi kiosks and endpoint speakers have device tokens, as the kiosk token works
    today. A kiosk shows a quick user switch (PIN); without it, it's a guest.
  - **The Android app** logs in like a browser (the WebView shares the cookie). Its speaker
    and phone sharing use a device token.
  - **Protocol clients:**
    - The MPD protocol and UPnP control are guests or a role chosen per protocol in Settings.
    - Stream addresses stay open (random, short-lived).
- **Guests** are allowed only from private addresses (home network ranges) and only while
  guests are on.
- **Checking permissions:** one check per API route, by role and the zone's limits, so
  nothing depends on the web app hiding buttons. The web app hides or disables what a role
  can't do, with a short hint ("only admins can change covers").
- **Collaboration:**
  - Queue items and playlist entries get stable ids, an "added by" and an "added at".
  - Edits address items by id ("move item X after item Y"), so two people editing at once
    don't clash.
  - Every change is announced to all clients, which update live.
- **Statistics:**
  - Plays (listening plan) get a `user_id`: whoever added or started the item. A live input
    or radio counts for whoever started it.
  - Reports can filter by user. There is also a "users" report comparing them.

## Phases (each committed when you say so)

0. **Save the queue as a playlist** (independent of users; small).
   - "Save as playlist…" in the queue view and the zone panel: a new playlist, or added to
     an existing one; radio and inputs in the queue are left out (with a note).
   - **Tests:** API and UI.

1. **Accounts and login.**
   - **Server:** `users` and `sessions`, Argon2id password hashing, the first-admin setup,
     login, logout, PIN quick switch, `/api/me`, device tokens for bridges, kiosks and
     endpoints, guests (private addresses, switchable), and the move from the shared key.
   - **Web:**
     - a login page and the setup page;
     - the user menu (avatar, switch user, log out);
     - **Settings → Users and roles** for admins: add, role, reset password or PIN, revoke sessions,
       disable a user.
   - **Android app:** login in the WebView; device tokens for the speaker and phone
     sharing.
   - **Tests:**
     - API: setup, login, wrong passwords slowed down, sessions, PINs, device tokens,
       guests on and off, guests from a public address refused;
     - an old install with a shared key upgrades;
     - UI suites.

   **Done (2026-11-26), as built:**
   - `src/users.rs` (store) and `src/auth.rs` (who is asking, login, admin routes). Tokens are
     256 random bits; only their SHA-256 is stored. Passwords need 6 characters.
   - Wrong logins wait 0.6 s; ten in 15 minutes (a wrong PIN counts double) lock that address
     for the rest of the window.
   - The PIN works only from the home network (`guest_networks`, default the private ranges
     and this machine; also where guests may come from).
   - Endpoints and bridges (HEP): with the shared key set they need it or a device token, as
     before; with users and no key, a device token or the home network.
   - Kiosk screens get their token also when there are users (so they work with guests off).
   - The Android app gets a device token of its own after a login in the app
     (`HearthApp.setDeviceToken`).
   - Until phase 2, everyone who is let in may do everything except managing people, devices
     and guests.

2. **Permissions everywhere.**
   - The role matrix on every API route.
   - **Playback rules:** replacing what plays is for admins; pausing is for everyone;
     adding goes in as allowed.
   - The web app hides or disables what a role can't do, with hints. **Settings → Users and roles →
     Permissions** lets admins adjust the matrix.
   - **Tests:** every route against every role (a table-driven API suite), the playback
     rules on silent outputs, and the UI per role.

   **Done (2026-11-26), as built:**
   - `src/permissions.rs`: 15 abilities (play in an idle zone, replace, add, reorder, pause,
     skip/seek/volume, zones, playlists, favourites, library, alarms, appearance, metadata,
     history, settings) plus people and devices (admins only). The matrix for users and
     listeners is in the settings table; Settings → Users and roles → Permissions edits it.
   - One check in the guard by the route's pattern; write routes not in the table need admin.
     The playback routes decide in their handlers (idle zone: play; busy: replace; adding;
     pause vs. skip; clearing a stopped queue is tidying).
   - Guests are listeners; devices act as users, never as admins.
   - The web app hides what a role lacks (`data-need`) and dims playback controls
     (`data-need-off`); Play on a busy zone adds to the queue for roles that may not replace.
   - Not needed after all: protocol roles. Hearth's MPD and UPnP code drives players as
     outputs; there is no MPD server or UPnP renderer that clients log into.
   - Listeners reordering or removing *their own* queue items needs "added by" (phase 3);
     until then they may not reorder at all.

3. **Collaborative queue and playlists.**
   - Item ids, "added by" and "added at" in queues and playlists; edits by id with conflict
     checks; live updates.
   - Playlist owners, and private, shared or collaborative playlists.
   - **Tests:** two clients editing the same queue or playlist at once (no lost or doubled
     items), ownership rules, live updates in two jsdom clients.

   **Done (2026-11-26), as built:**
   - Queue items have `uid` (time-seeded, unique across restarts), `added_by`,
     `added_by_name`, `added_at`. New routes move and remove by id
     (`/queue/move_item {uid, after}`, `/queue/item/{uid}`); the player looks the position up
     when it applies the change. An item that's gone answers 409. Listeners may move and
     remove what they queued.
   - Playlists have `owner` (NULL: the household's, for playlists from before accounts) and
     `visibility` (private, shared by default, collaborative). Entries have ids and who added
     them; edits by id (`/entries/{uid}`, `/move_entry`) run in one transaction. Owners and
     admins edit; admins don't see others' private playlists.
   - Collaborative: anyone let in may add; those who may make playlists may reorder; everyone
     may move and remove their own entries.
   - Live: zone events carry the queue; `playlist_changed` reloads an open playlist or list.
   - The old position-based routes stay for older clients (needing the reorder rights).

4. **Statistics per user and about the users** (after the listening plan's reports).
   - `user_id` on plays. Reports, Time patterns and the year in review can be filtered by
     user ("me" by default; admins can pick anyone).
   - A **Users** report:
     - who listens how much;
     - top artists per user side by side;
     - shared favourites;
     - a taste overlap between two users;
     - who adds what to shared queues.
   - The listening plan's phase 5 ("per person") is replaced by this.
   - **Tests:** the fixture with plays by several users; exact numbers per user and
     overall.

   **Done (2026-11-26), as built:**
   - Plays have `user_id` and `user_name` (the name then): who queued or started the item.
   - `user` on `/api/plays` and `/api/reports/*` ("me", "all", an id): a person sees their own
     (others' or everyone's refused), admins their own by default and anyone's or everyone's,
     guests and devices the household's (as before accounts).
   - History, the reports and the year in review: admins get a person filter; others always
     see their own. The Played list says whose play it was when showing more than one person.
   - `/api/reports/people` (admins) and History → People: who listens how much, top artists
     side by side, shared favourites (two or more people; guests don't count), how alike two
     people are (cosine of their artist play counts, 0–100, with the artists they share),
     who starts what where (plays per person and zone).
   - Not done here: "listened along" (phase 10, shared sessions).

5. **Party mode and requests.**
   - **Per zone:** additions by listeners (and users, if chosen) go into a **requests** lane
     after what's playing.
   - **Fairness:** requests take turns between people, so nobody fills the queue alone.
   - Everyone can vote a request up.
   - **Auto-approve** (your addition) puts every request straight into the queue until it's
     switched off. Without it, admins (and users, if allowed) approve or skip.
   - **Tests:** fairness order, votes, approving, auto-approve on and off, the roles.

   **Done (2026-11-26), as built:**
   - `src/party.rs`, per zone, in memory (a restart ends it). Settings: requests from
     listeners or everyone (but admins), auto-approve, approved by admins or admins and users;
     switched by those who may replace.
   - What a requester adds (any mode) becomes one request (an album is one request). Waiting
     ones need an approver unless auto-approve is on (switching it on lets in what waits).
   - Turns: each person's requests are numbered from how many of theirs already played this
     party; lower first, then more votes, then earlier. A person is their user id, a guest
     their address, a device its token (`voter` in /api/me). Voting again takes it back.
   - The first approved request waits as the next track after what plays (an idle zone starts
     it); when it starts, the next follows.
   - Requesters take back their own; approvers skip any. Switching off keeps approved
     requests at the end of the queue.
   - The queue page has the party panel (settings, waiting, in turn, votes); the player bar
     doesn't show party mode (yet).

6. **Per-user favourites and profiles.**
   - Favourites, appearance profile, default zone and recently played per user. A device
     follows whoever is logged in; guests keep the device's own.
   - **"For you"** on the start page: albums you played a lot but not lately, artists like
     your favourites by shared tags and genres, and new additions to the library by artists
     you like.
   - **Tests:** API and UI per user.

   **Done (2026-11-26), as built:**
   - Favourites have a person column (0: the household's: guests, devices, servers without
     accounts). The household's from before accounts are copied once to the first admin (at
     setup, or at startup for servers that had an admin already). "is:fav" searches mean your
     own.
   - `/api/me/prefs` (zone, appearance profile), shown in `/api/me`: a device follows whoever
     is logged in (not kiosk screens); choosing a zone or profile saves it for them.
   - Recently played per person comes from phase 4 (History "me") and the For you row.
   - `/api/foryou` and the start page (Albums, people logged in): recently played; played a lot
     (three plays) but not in 30 days; more like your favourites (albums of artists you don't
     know sharing genres and tags with your favourites and five most played artists, at most
     two per artist, with the artist they're like); new from artists you like (albums added
     after the library's first scan, in the last 30 days). Albums get `added_at` when the scan
     adds them.

7. **Zone permissions and limits.**
   - **Per user (or role):** which zones they may control (others are view-only), a maximum
     volume per zone, and quiet hours (e.g. the kids' room after 20:00: volume capped, no
     playing).
   - **Tests:** the limits on silent outputs; refusals with clear messages.

   **Done (2026-11-28), as built:**
   - `src/zonelimits.rs`: rules per speaker (output id, which stays when zones are grouped),
     for "Listeners and guests", "Users and devices" or one person; a person's own rule for a
     speaker wins over their role's. Admins are never limited. A zone of several speakers takes
     the strictest. Kept in the settings table (`zone_limits`); `GET/PUT /api/zone-limits`
     (admins).
   - **May control** off: every write route of that zone is refused in the guard ("you may
     only look at Kitchen, not control it"), and so is grouping it in or moving playback to it;
     reading stays open.
   - **Highest volume** (zone and speaker volume, steps too): refused above it ("the most you
     may set in Kitchen is 40"); turning down from above it is fine.
   - **Quiet hours** (local server time, over midnight when `to` comes first): a lower
     highest volume, and with "no playing" only pausing, stopping, a lower volume and tidying
     the queue (playing, resuming, adding, requests, skipping and seeking are refused, saying
     until when).
   - `/api/me` has `limits` (the rule per speaker for the person asking). The player bar shows
     "View only" or "Quiet hours until 07:00 · volume up to 20", turns its controls off, and
     the volume sliders stop at the limit. Settings → Users and roles → Zone limits edits the rules.
   - **Decided for you:** devices (kiosk screens, bridges) follow the "users" rules, guests the
     "listeners" rules; the buttons and knob on a bridge (HEP Control) are not limited (they
     are in the room).

8. **Activity and avatars.**
   - Avatars (uploaded or initials with a colour) on queue items and playlist entries
     ("added by").
   - An **activity feed:** who added, skipped, approved or changed what (admins see all,
     others their own and shared queues).
   - Notifications when your song is up next: in the browser, and as an Android
     notification.
   - **Tests:** API and UI.

   **Done (2026-11-28), as built:**
   - **Avatars:** `PUT/DELETE /api/me/avatar` (PNG, JPEG, WebP or GIF, at most 512 KB, checked
     by its first bytes; the web app makes it 256 px first), admins for others under
     `/api/users/{id}/avatar`, shown to everyone let in. `/api/people` gives everyone's name,
     colour and picture version (no roles). Queue items and playlist entries show the picture
     (or initials) with "added by"; Settings → Account adds or removes it; `people_changed`
     redraws.
   - **Activity feed** (`src/activity.rs`, `GET /api/activity`, the Activity page, live through
     `activity_changed`): playing, adding (next/at the end), removing, moving, clearing,
     skipping, stopping, party requests, approvals, taking back and skipping requests, and
     playlist changes (made, added to, removed from, moved, renamed, visibility, deleted). Admins
     see everything; others the zones (queues are shared), what they did, and playlists they
     can see. Filters by zone and (admins) person; kept 90 days. Pausing, seeking and volume
     aren't logged. Metadata and settings changes go to the admin change log (phase 11).
   - **Up next:** when the item after the one playing in any zone is yours, the web app says so
     once (a browser notification when the page isn't in front and you allowed them, else a
     toast); Settings → Account switches it. The Android app posts a phone notification itself
     (`UpNext.kt`, from the zone stream its media controls follow; the web app tells it who is
     logged in with `HearthApp.setUser`), also in the background while the app's media service
     runs.

9. **Per-user album and track EQ** (added 2026-11-26).
   - **Who may set them:** users (not only admins) set their own EQ for an album or track
     on a speaker, as the metadata plan's EQ assignments, but owned by the user. Admins'
     assignments stay the household's.
   - **Which one applies, in order:**
     1. the user's own track EQ;
     2. the user's own album EQ;
     3. the household's track EQ;
     4. the household's album EQ;
     5. the speaker's own EQ, with *add* or *replace* as set.
   - **Whose EQ that is:** the user who started the playback (or whose item it is in a
     shared queue). In a shared listening session (phase 10) the host's.
   - **Where it shows:** the EQ window and the Equalizer page offer "for me" or "for
     everyone" (admins). Chips and the quality chain name whose EQ applies ("EQ · album ·
     Anna's Warm").
   - **Tests:** the order of precedence (player unit tests and levels at the fake speaker),
     the owner rules per role, and the UI.

   **Done (2026-11-28), as built:**
   - People's own assignments are kept apart (`eq_assignments_own`, keyed by owner); the
     household's table is unchanged. `crate::eqassign::resolve` takes whose item it is and goes
     own track → own album → household track → household album; the player passes the item's
     `added_by` (whoever queued or started it).
   - A new ability **Own EQ for albums and tracks** (users yes, listeners no by default).
     `PUT/DELETE /api/eq/assignments` take `for`: "everyone" (needs settings) or "me" (needs
     the ability and a login); without it, admins mean everyone and others themselves. Listing
     shows the household's and your own (admins don't see others' own).
     `/api/eq/assignments/track/{id}?user=` says what applies to that person's item.
   - The EQ window has "For: me / everyone" and marks rows "yours" / "everyone's"; the
     Equalizer page's album/track mode has the same choice; listeners don't get EQ buttons.
     Chips and the quality chain name a person's own EQ ("EQ · album · Uma's Warm").
   - **Tested** by levels at the fake MPD speaker for each step of the order (no player unit
     test: the store is global and needs a library) and the UI.

10. **Shared listening sessions** (added 2026-11-26).
    - **Joining:** people join a zone's session ("I'm listening here") from the player bar,
      the zone panel or a kiosk (PIN). A session ends when the zone stops for a while.
      People drop out after some idle time or when they join another zone.
    - **Statistics:** a play counts for everyone in the session, not only the one who
      started it. The reports can tell "started" and "listened along" apart.
    - **Party mode:** fairness only rotates between people who are there.
    - **Where it shows:** the session's avatars in Now Playing and the zone panel.
    - **Tests:** joining and leaving, idle drop-out, plays counted for each member, the
      fairness with members.

    **Done (2026-11-28), as built:**
    - `src/sessions.rs`, in memory: `POST/DELETE /api/zones/{id}/listen` (people logged in;
      saying it again means "still here"; joining a zone leaves any other). The first to join is
      the host; when they leave, the next is. The zone's snapshot has `session` (members, host).
      A session ends after its zone has been stopped 10 minutes; people drop out after 3 hours
      without saying they're there (the web app says so every 10 minutes while they're in).
      Joining is allowed in zones someone may only look at (it isn't controlling).
    - **Plays:** `plays.along` keeps who else was there (also people who join during a play).
      A person's history and reports include plays they listened along to; `how=started` or
      `how=along` tells them apart; History marks "listened along"; the people report has
      `along` per person.
    - **Party mode:** with a session, requests of the people there come first and take turns
      among themselves; the others' follow.
    - **EQ:** the host's own album/track EQ applies to everything played in the zone while the
      session lasts (phase 9).
    - **Web:** "I'm listening" in the player bar, Now Playing and the zone panel, with the
      people's avatars (the host first). On a kiosk: switch in with the PIN, then join.
    - **Decided for you:** guests can't join (sessions are for people with accounts), so in a
      session their party requests come after the members'. Someone who only listened along
      (never started anything) isn't a row of their own in the people report.

11. **Admin change log** (added 2026-11-26).
    - **What's logged:** every change an admin (or a user with rights) makes: metadata,
      covers, tags, EQ, settings, devices, users, permissions, history deletions. Each entry
      has who, when, what, and the values before and after.
    - **Where:** Settings → Change log, filterable by person, kind and time, with links to
      what changed. It's kept for a set time (default one year).
    - **Undo:** changes the log can reverse:
      - metadata and album edits;
      - covers (the previous one is kept);
      - tags;
      - EQ assignments and presets;
      - settings;
      - playlist deletions (kept for 30 days).

      Bulk edits (the multi-edit window, Write to files excluded) undo as one step. Undo
      refuses with a clear message when something changed since.
    - **Tests:** each kind logged with before and after values; undo for each undoable
      kind; bulk undo; a refused undo after a later change.

    **Done (2026-11-28), as built:**
    - `src/changelog.rs`: a middleware inside the access guard. For the write routes it knows,
      it reads the state before, lets the change happen, reads it after and writes an entry
      (who, when, area, a sentence, a link into the web app, what was sent with secrets hidden,
      before, after). It covers metadata (one track, the multi-edit window, album edits),
      covers (the previous picture is kept with the entry), tags (made, on items, renamed;
      deleting and merging are logged only), EQ (presets, the household's assignments, a
      speaker's EQ; people's own EQ isn't logged), settings (playback, history, import,
      recording, ripping), permissions and zone limits, and playlist deletions. Other admin
      writes (people, devices, bridges, services, access, history deletions, Write to files,
      rescans) are logged with what was sent.
    - **Undo** (`POST /api/changelog/{id}/undo`, admins) goes through the same routes as the
      admin asking (so the usual checks and live updates apply), and refuses when the thing
      isn't as the change left it ("it changed since; undo the later change first"). A bulk
      edit is one entry and one undo. Deleted playlists come back with their name, owner,
      privacy and tracks for 30 days (who added each track isn't kept). The undo itself is
      logged and the entry marked "undone by …".
    - Settings → Change log (admins): filters by person, kind and time, details with before and
      after, Undo, how long entries are kept (`PUT /api/changelog/settings`, default 365 days).
    - **Decided for you:** deleting or merging tags, people, devices and history deletions
      aren't undoable (logged only); the change log is for admins only.

## Further ideas (not planned)
- **Continue here:** on the device or zone you're at, one tap picks up your own last queue
  (also hours after it stopped), without knowing which zone it was in; a kiosk offers
  "Continue from Living room" when you switch to your user. Mostly transfer with a per-user
  memory and a handier entry point; worthwhile once accounts exist.
- **Kids' profile:** a listener role with a curated library (only albums with a tag, e.g.
  "Kids") and limits by default.

## Order
- Phase 0 can come at any time.
- Phases 1–3 make the multi-user core.
- Phase 4 needs the listening plan's reports (its phases 2–4) and replaces its phase 5.
- Phases 5–8 build on 1–3.
- Phase 9 needs 1–2.
- Phase 10 goes well with 5 (party mode) and 4 (statistics).
- Phase 11 needs 1–2 and is best done before the other phases add more admin actions.

## Verification
- Every phase: its suites, the full `tests/run.sh`, the server rebuilt and restarted.
- **Security:**
  - passwords only as Argon2id hashes;
  - sessions revocable;
  - guest and role checks on the server, never only in the web app;
  - a table-driven suite trying every route as every role.
- **Silent playback only:** the virtual outputs; the real speakers are never touched.
- **Upgrading:** an existing install (open, or with a shared key) keeps working until the first
  admin is created.
