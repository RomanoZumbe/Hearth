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

Create the first admin in **Settings → Users**. From then on people log in with their name and
password, and Hearth keeps favourites, history, appearance and the default zone per person.

![Settings → Users](images/settings-users.png)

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
  Settings → Users → *Guests can listen without logging in* switches that off. The home network
  is the private address ranges and the server itself, or `guest_networks` in `hearth.toml`.

### Settings → Users (admins)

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

  (These are the defaults; admins can change every box. People, device tokens and access stay
  with admins.)
- **Device tokens** for bridges, kiosks and other devices that can't log in.

The web app hides what a role can't do and says why ("only admins can change covers"). The
server checks every request itself, so nothing depends on hidden buttons.

### Settings → Account (everyone)

Your colour, your password, your PIN, **where you're logged in** (with *Log out* per device),
and **API tokens** for scripts (e.g. Home Assistant).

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
- **Queue items and playlist entries** show who added them.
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

## Not built yet

Planned for later: zone permissions and limits per person (which zones they may control, a
maximum volume, quiet hours), activity and avatars, EQ per person, shared listening sessions,
and an admin change log with undo.
