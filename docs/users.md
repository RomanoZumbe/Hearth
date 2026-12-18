# Users and roles

Out of the box Hearth is open to everyone on your network. You can keep it that way, protect it
with one shared key, or give everyone in the household an account.

## Without accounts

- **Open** (the default): anyone who can reach the server can use it. Fine on a trusted home
  network.
- **A shared key:** set `access_key = "a long random string"` in `hearth.toml`. Browsers ask for
  it once and keep a cookie; bridges and other devices use `--key` or `HEARTH_KEY`. Stream
  addresses stay open (with random ids), because Sonos and other renderers can't log in.

## Accounts

Create the first admin in **Settings → Users and roles**. From then on people log in with their name and
password, and Hearth keeps favourites, history, appearance and the default zone per person.

![Settings → Users and roles](images/settings-users.png)

| Role | Can |
|---|---|
| **Admin** | Everything: metadata, covers, settings, EQ, tags, devices, users. |
| **User** | Play, add to and reorder queues and playlists, group zones, make playlists, alarms, appearance, record. |
| **Listener** | Play in an idle zone, add to the queue, pause, favourites. |

Once something plays, **only admins replace it**; for others, Play on a busy zone adds to the
queue instead. Everyone may pause.

### Logging in

![Logging in](images/login.png)

- **Passwords** need at least 6 characters and are stored as Argon2id hashes.
- **Wrong passwords** are slowed down; ten wrong tries in 15 minutes lock that address for the
  rest of the window.
- **PIN:** on shared screens (a tablet, a Pi kiosk) people switch in with a 4–6 digit PIN
  instead of their password. PINs work only from the home network.
- **Guests:** visitors on the home network can listen without logging in, as listeners.
  Settings → Users and roles → *Guests can listen without logging in* switches that off. The home network
  is the private address ranges and the server itself, or `guest_networks` in `hearth.toml`.

### Settings → Users and roles (admins)

- **People:** add someone (name, role, password, optional PIN), change a role, reset a password
  or PIN, end someone's logins, disable an account.
- **Permissions:** what users and listeners may do, ability by ability:

  | Ability | User | Listener |
  |---|:-:|:-:|
  | Play in a zone that's idle | ✓ | ✓ |
  | Replace what's playing | | |
  | Add to the queue | ✓ | ✓ |
  | Reorder and remove queue items | ✓ | own items |
  | Pause and resume | ✓ | ✓ |
  | Skip, seek, volume, sleep timer | ✓ | |
  | Group zones, move playback | ✓ | |
  | Make and edit playlists | ✓ | |
  | Favourites | ✓ | ✓ |
  | Add streaming music and stations to the library | ✓ | |
  | Alarms | ✓ | |
  | Appearance profiles, themes, wave designs | ✓ | |
  | Edit metadata, covers, tags, pictures | | |
  | Delete from the history, history settings | | |
  | Record live inputs | ✓ | |
  | Review and import recordings and rips | | |
  | Settings, EQ, speakers, devices, rescans | | |
  | Own EQ for albums and tracks | ✓ | |

  (These are the defaults; admins can change every box. People, device tokens and access stay
  with admins.)
- **Zone limits:** what people may do with a speaker ([below](#zone-limits)).
- **Device tokens** for bridges, kiosks and other devices that can't log in.

The web app hides what a role can't do and says why ("only admins can change covers"). The
server checks every request itself, so nothing depends on hidden buttons.

### Settings → Account (everyone)

Your picture (or initials on your colour), your colour, your password, your PIN, **where
you're logged in** (with *Log out* per device), **API tokens** for scripts (e.g. Home
Assistant), and whether Hearth tells you **when your song is up next**.

## FreeIPA

If your household has a [FreeIPA](https://www.freeipa.org) domain, people can log in to Hearth with
their FreeIPA name and password, and browsers on computers of the domain log in by themselves
(single sign-on).

- **Who may log in:** members of the FreeIPA group `hearth-users`. Members of `hearth-admins`
  are admins (and may log in too). The names are settings.
- **Accounts are made at the first login**, linked to the FreeIPA user. Someone who already
  has a Hearth account with the same name keeps it: it is linked instead, with its history,
  playlists, favourites and settings.
- **Passwords stay in FreeIPA:** Hearth keeps none for linked people and has no password
  change for them (Settings → Account says so). Their PIN for quick switching stays Hearth's.
- **The groups count at every login:** joining `hearth-admins` makes an admin, leaving it makes
  an admin a user (other roles stay as set in Hearth). Someone who leaves both groups, or is
  locked in FreeIPA, is refused; their account is disabled and their logins end. A login that
  passes again enables it. With a keytab (below) Hearth also checks everyone linked every hour.
- **Local accounts stay:** people who aren't in FreeIPA log in as before, also while FreeIPA
  can't be reached. Keep one local admin for that case. Hearth never demotes or disables its
  last admin because of FreeIPA.
- Settings → Users and roles shows FreeIPA's settings and marks linked people **FreeIPA**.

### Setting it up

```toml
ipa_url = "ldaps://ipa.home.lan"
ipa_ca = "/etc/ipa/ca.crt"                  # FreeIPA's CA
# ipa_base = "dc=home,dc=lan"               # from the url when unset
# ipa_users_group = "hearth-users"
# ipa_admins_group = "hearth-admins"
```

Create the two groups in FreeIPA and add people. Hearth binds to the directory as the person
logging in; it needs no account or password of its own for that.

### Single sign-on

On a computer that is joined to the domain, with a Kerberos ticket (you logged in to the
computer with your FreeIPA account), the browser logs you in to Hearth without the login form.
Phones, other computers and browsers that aren't set up get the form, now with **Log in with
this computer's account**. Logging out pauses single sign-on in that browser, so you can log in
as someone else; the button logs you in again.

What it needs:

1. **A service principal and its keytab** for the name you open Hearth at, e.g.
   `HTTP/hearth.home.lan`:
   ```sh
   ipa host-add hearth.home.lan --force        # a DNS A record for it, not a CNAME
   ipa service-add HTTP/hearth.home.lan
   ipa-getkeytab -s ipa.home.lan -p HTTP/hearth.home.lan -k /etc/hearth/http.keytab
   ```
   Hearth reads the keytab (make it readable for Hearth's user only):
   ```toml
   ipa_keytab = "/etc/hearth/http.keytab"
   ipa_principal = "HTTP/hearth.home.lan"
   ```
   With the keytab Hearth also reads people's groups for single sign-on and the hourly check
   (FreeIPA doesn't show group memberships to anonymous binds). `ipa_sso = false` keeps the
   keytab for the check only.
2. **The Kerberos library:** `libgssapi_krb5.so.2` (Debian `libgssapi-krb5-2`; in Hearth's
   Docker image). Linux only.
3. **The browser must be allowed to use Kerberos for Hearth's name:**
   - Chromium, Chrome, Vivaldi, Edge: the policy `AuthServerAllowlist`, e.g. `*.home.lan` (on
     Linux a JSON file in `/etc/chromium/policies/managed/`, `/etc/opt/chrome/policies/managed/`
     or `/etc/vivaldi/policies/managed/`: `{"AuthServerAllowlist": "*.home.lan"}`), or start it
     with `--auth-server-allowlist="*.home.lan"`. Delegating tickets isn't needed.
   - Firefox: `about:config` → `network.negotiate-auth.trusted-uris` = `.home.lan`.
4. **Open Hearth at that name** (`https://hearth.home.lan`). The browser asks for a ticket of
   `HTTP/<the name in the address bar>`; if that name is a CNAME, Chromium asks for the target's
   name instead, so give it an A record.

If it doesn't work, the server's log says why ("single sign-on: a ticket wasn't accepted: …"),
and `klist` on the computer shows whether there is a ticket for `HTTP/hearth.home.lan`.

## Devices

- **Bridges, Pi screens and phones as speakers** connect without an account from the home
  network, or with a device token or the shared key from elsewhere.
- **The Android app** logs in like a browser and then gets a device token of its own for its
  speaker and audio sharing.
- **Kiosk screens** get their own token from their bridge, so they work even with guests off.

## What's per person

- **Favourites:** everyone has their own; `is:fav` means yours.
- **History and reports:** plays belong to whoever started them ([history](history.md)).
- **Appearance profile and zone:** a device follows whoever is logged in (except kiosk
  screens).
- **For you** on the start page ([library](library.md#for-you)).
- **Queue items and playlist entries** show who added them, with their picture.
- **Album and track EQ:** your own, applied to what you play ([below](#your-own-eq)).
- **Playlists** have an owner and are private, shared or collaborative
  ([playlists](library.md#playlists)).

## Party mode

For parties: guests add songs as **requests**, which take turns so nobody fills the queue
alone.

![Party mode](images/party-mode.png)

1. On the Queue page, press **Party mode**.
2. Choose whose additions become requests (listeners, or everyone but admins), who approves
   them (admins, or admins and users), and whether to **approve automatically**.
3. Requests wait in the party panel. Each person's requests are numbered by how many of theirs
   have played; lower numbers go first, then more votes, then earlier requests.
4. Everyone can **vote** a request up (voting again takes it back). Requesters can take back
   their own; approvers can skip any.
5. **End party** keeps the approved requests at the end of the queue.

With auto-approve on, every request goes straight in until it's switched off (switching it on
lets in what was waiting). Party mode lives in memory: a restart ends it.

When people are [listening together](#shared-listening) in the zone, the requests of the people
who are there come first and take turns among themselves; the others' follow.

## Zone limits

In **Settings → Users and roles → Zone limits**, admins set rules per speaker, for *listeners and
guests*, *users and devices*, or one person:

| Setting | Effect |
|---|---|
| **May control** | Off: the zone is view-only for them. They can't play, pause, add, change the volume or group it. |
| **Highest volume** | They can't turn the speaker up past this. Turning down is always fine. |
| **Quiet hours** (e.g. 20:00–07:00) | A lower highest volume, and optionally **no playing**. Pausing, stopping, turning down and tidying the queue still work. |

- A person's own rule for a speaker wins over their role's.
- A zone of several speakers follows the strictest one.
- Admins are never limited.
- Quiet hours use the server's local time. They run past midnight when the end comes first.

The player bar shows "View only" or "Quiet hours until 07:00 · volume up to 20". The volume
sliders stop at the limit. The server refuses anything else, with a message that says why.
The buttons and knob on a bridge aren't limited.

## Activity

![Activity](images/activity.png)


The **Activity** page (in the sidebar when there are accounts) shows who did what:

- playing, adding, removing, moving and clearing in the queues;
- skipping and stopping;
- party requests, approvals and skips;
- changes to playlists.

It updates live. Admins see everything and can filter by person. Others see what happens in
the zones, what they did themselves, and changes to playlists they can see. Pausing, seeking
and volume aren't listed. Entries are kept for 90 days.

**Pictures:** add one in Settings → Account (it's made small before it's uploaded). Admins can
set anyone's. Without a picture you get your initials on your colour.

**Your song is up next:** when something you queued is next in any zone, Hearth says so. In the
browser you get a notification while Hearth isn't in front (if you allow notifications), or a
message otherwise. In the Android app you get a phone notification, also while the app is in
the background. Switch it off in Settings → Account.

## Your own EQ

People with the ability (users, by default) set **their own EQ for an album or a track on a
speaker**. Use the EQ window: choose *For: me*. Admins choose *for me* or *for everyone* (the
household's); the Equalizer page offers the same choice.

What applies to something playing depends on whose it is (who queued or started it):

1. their own track EQ;
2. their own album EQ;
3. the household's track EQ;
4. the household's album EQ;
5. then the speaker's own EQ, added to or replaced as set.

In a [shared listening session](#shared-listening), the host's EQ applies to everything played
in the zone. The chips and the signal path say whose EQ it is ("EQ · album · Uma's Warm"). You
see the household's EQ and your own, never other people's. See also [EQ](eq.md).

## Shared listening

Starting playback in a zone or adding songs to its queue makes you a listener there by itself;
the button then shows **Listening**. Anyone else presses **I'm listening** in the player bar, Now
Playing or the zone panel to say they're listening too (on a kiosk, switch in with your PIN
first). The button only appears in zones that are playing, or paused with something queued.
Press it again to leave.

- Party requests, API tokens and linked apps (Home Assistant) don't make anyone a listener.
- The people listening show as pictures, the **host** (the first to join) first.
- Joining another zone leaves the first one.
- **A play counts for everyone there:** for whoever started it, and as "listened along" for the
  others. History marks those plays, and reports can show either kind ([history](history.md)).
- A session ends when its zone has been stopped for 10 minutes. People drop out after 3 hours
  without the web app saying they're still there; an open page says so every 10 minutes.
- Guests can't join, because sessions are for people with accounts.

## Change log

![Settings → Change log](images/settings-changelog.png)


**Settings → Change log** (admins) lists every change made by an admin, or by someone with the
right, to:

- metadata, covers and tags;
- EQ, settings and permissions (including zone limits);
- people and devices;
- the history and playlists.

Each entry says who, when and what, with the values before and after, and links to where the
change was made. Secrets such as passwords and keys are hidden. You can filter by person, kind
and time.

**Undo** works for:

- metadata and album edits (an edit of several tracks at once undoes as one step);
- covers (the previous picture is kept);
- tags on items, tag edits and new tags;
- EQ presets, the household's album and track EQ, and a speaker's EQ;
- settings, permissions and zone limits;
- deleted playlists, for 30 days.

If something changed again since, undo refuses until you undo the later change first.
Undoing is logged too.

People, devices, deleting or merging tags, and history deletions are logged but can't be undone.
Entries are kept for a year by default; the length is set at the bottom of the page.
