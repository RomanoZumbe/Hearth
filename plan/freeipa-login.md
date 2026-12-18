# Plan: logging in with FreeIPA, and single sign-on in the browser

Status: phases 1–4 built (2026-12-18), not deployed. Tested: unit tests (in-process LDAPS
directory, fake Kerberos), suites `ipa` and `ipagui`, and Hearth's Kerberos bind (SASL GSSAPI
through the real `libgssapi_krb5`) against the real FreeIPA with a person's ticket (read only;
`real_kerberos_bind`, by hand). Not yet tried for real: accepting a browser's ticket (needs the
keytab, made by homelab-ansible at deployment).

**How it turned out:**
- The hourly check runs only with a keytab; without one, FreeIPA's changes count at the next
  login.
- `/api/me` has `ipa`, `sso`, `sso_paused`; `/api/settings/access` has `ipa`.
- A refused login with the right FreeIPA password isn't counted as a wrong attempt.

## Context
You run a FreeIPA domain (realm `HOME.LAN`, server `ipa.home.lan`). The Assistant already logs
people in with their FreeIPA password (PAM). You want Hearth to take its people from FreeIPA as
well, the same way Haven will: one password for everything, and who may use Hearth decided by
FreeIPA groups. On a computer that is joined to the domain and has a Kerberos ticket, the browser
should log you in by itself; the login form stays as the fallback.

**Your decisions (2026-12-18):**
- **Two new FreeIPA groups:** `hearth-users` may log in, `hearth-admins` are admins. You are in
  both. The names are settings.
- **Accounts are made on the first login** and linked by the FreeIPA user name (uid). Hearth
  keeps no password for them; the password is changed in FreeIPA.
- **Existing accounts are linked by name** (romano): plays, playlists, favourites, settings and
  sessions stay.
- **Local accounts stay** as the fallback (for when FreeIPA is down, and for people who aren't in
  FreeIPA).
- **Single sign-on** in the browser (HTTP Negotiate / Kerberos) on domain machines; the login
  form for phones, computers outside the domain and the public name.
- Haven gets the same (its own plan, E24); Hearth's design is the model.

**Already in place:**
- Accounts, sessions (cookie `hearth_session`), PINs, guests, device and API tokens
  (`src/users.rs`, `src/auth.rs`, multi-user plan).
- Login slow-down and lockout per address (`auth::failed`, `auth::locked`).
- rustls for TLS (no OpenSSL), the server's own HTTPS (`src/tls.rs`).
- Hearth runs on the applicationserver in Docker, behind Caddy
  (`https://hearth.home.romanozumbe.de`, LAN only; homelab-ansible role `hearth`).
- FreeIPA itself (homelab-ansible roles `ipa_server`, `ipa_client`); the workstation is an IPA
  client with a Kerberos ticket.

**What FreeIPA allows (checked 2026-12-18 with ldapsearch):**
- Anonymous binds see a user's `uid` and `cn`, but **not** `memberOf` and not a group's
  `member`. So the group check needs a bind:
  - with a password login, the person's own bind (anyone may read their own `memberOf`);
  - with single sign-on, Hearth's own service principal: a SASL GSSAPI bind with the keytab.
    No stored password anywhere.
- `memberOf` on the user includes nested groups (FreeIPA's memberOf plugin).

## How it works

### Password login (`POST /api/login {name, password}`)
1. The name is taken as a FreeIPA uid (`romano`, also `romano@HOME.LAN`); names that can't be a
   uid skip FreeIPA.
2. Hearth binds to `ldaps://ipa.home.lan` (FreeIPA's CA) as
   `uid=<uid>,cn=users,cn=accounts,dc=home,dc=lan` with the password, then reads its own entry
   (`memberOf`, `nsAccountLock`). An empty password never goes to LDAP (it would be an anonymous
   bind).
3. In `hearth-users` or `hearth-admins`: the account linked to this uid, else the unlinked
   account with this name (linked now, its local password removed), else a new account. Role:
   in `hearth-admins` → admin; not (any more) → an admin becomes a user, other roles stay as set
   in Hearth.
4. Not in the groups (or locked in FreeIPA): refused with "you aren't in the Hearth group in
   FreeIPA". A linked account that was refused is disabled (its sessions end) and enabled again
   by the next login that passes. An account an admin disabled stays disabled.
5. Wrong password, unknown uid, or FreeIPA unreachable: local accounts that aren't linked are
   checked as before (the fallback). A linked account can't log in while FreeIPA can't be
   reached (503, "FreeIPA can't be reached").
6. Hearth's last-admin rule stays: FreeIPA never demotes or disables the last admin who can log
   in (logged as a warning); keep a local admin as the fallback.

### Single sign-on (`GET /api/login/sso`)
- Without `Authorization: Negotiate`: 401 with `WWW-Authenticate: Negotiate`. A browser that may
  use Kerberos for this host sends its ticket; others give the 401 to the page, which shows the
  login form.
- With a token: Hearth's acceptor (GSSAPI, keytab of `HTTP/hearth.home.lan`) checks it and gives
  the principal (`romano@HOME.LAN`). Only the configured realm counts. The groups are read with
  Hearth's own SASL GSSAPI bind; then step 3 above. The answer sets the session cookie.
- GSSAPI comes from the system's `libgssapi_krb5.so.2`, loaded when single sign-on is configured
  (no build dependency; without the library single sign-on is off and logged). Acceptor and the
  LDAP bind's initiator sit behind traits; tests use fakes (no KDC needed).
- The web app tries it once per tab when nobody (or a guest) is logged in and single sign-on is
  on. **Log out** pauses it on this browser (cookie `hearth_sso=off`), so logging out doesn't
  log you straight back in; the login form then has **Log in with this computer's account**.
- Browsers only send tickets to allowed hosts: Chromium/Vivaldi
  `AuthServerAllowlist = "*.home.lan"` (a policy), Firefox `network.negotiate-auth.trusted-uris`.
  The name must have an A record (not a CNAME), or Chromium asks for the canonical host's
  ticket. `hearth.home.lan` gets its own A record and Caddy site; the public name
  (`hearth.home.romanozumbe.de`, a CNAME) keeps the form.

### Staying in step with FreeIPA
- Every hour (with a keytab) Hearth looks up its linked people: removed from the groups, locked
  or deleted in FreeIPA → disabled, sessions ended; admin flag synced. Without a keytab this
  happens at each login only.

### Configuration (`hearth.toml`, each also `HEARTH_<KEY>`)
| Key | Example | |
|---|---|---|
| `ipa_url` | `ldaps://ipa.home.lan` | on when set |
| `ipa_base` | `dc=home,dc=lan` | from the url's domain when unset |
| `ipa_ca` | `/etc/ipa/ca.crt` | the CA for LDAPS (system roots when unset) |
| `ipa_users_group`, `ipa_admins_group` | `hearth-users`, `hearth-admins` | |
| `ipa_realm` | `HOME.LAN` | the base in upper case when unset |
| `ipa_keytab` | `/etc/hearth/http.keytab` | single sign-on and the hourly check |
| `ipa_principal` | `HTTP/hearth.home.lan` | the keytab's principal (for the LDAP bind) |
| `ipa_sso` | `true` | single sign-on on when a keytab is set |

## Phases

### Phase 1: password login against FreeIPA
- `src/ipa/ldap.rs`: a small LDAPv3 client (simple and SASL bind, search, BER), LDAPS through
  rustls with the FreeIPA CA, timeouts.
- `src/ipa/mod.rs`: config, `Directory` trait (password check, lookup), provisioning and
  linking, role sync. Users table: `ipa_uid` (unique), `ipa_off`.
- `/api/login` tries FreeIPA first, falls back to unlinked local accounts.
- No password change for linked accounts (`PATCH /api/me`, `PATCH /api/users/{id}`).
- **Tests:** unit tests against an in-process LDAP server (TLS with a generated CA): bind,
  groups, nested names, locked, filter escaping, wrong password, unreachable; provisioning,
  linking by name, admin sync, last admin, refused → disabled → enabled.
- **Done when** a FreeIPA user in `hearth-users` logs in and gets an account, and `romano` keeps
  his history.

### Phase 2: single sign-on
- `src/ipa/gss.rs`: `Acceptor` and `Initiator` traits; the real ones on `libgssapi_krb5`
  (dlopen): `gss_acquire_cred_from` with the keytab, `gss_accept_sec_context`,
  `gss_init_sec_context`, `gss_wrap`/`gss_unwrap` for SASL GSSAPI.
- `GET /api/login/sso`; `/api/me` says `sso` and `sso_paused`; logout pauses it.
- The hourly check.
- **Tests:** fake acceptor and initiator (unit), and in the `ipa` suite a fake keytab that turns
  on a fake GSSAPI (`HEARTH_IPA_FAKE_GSS=1` and a keytab file starting with
  `HEARTH-FAKE-KEYTAB`) against a fake LDAP server (`tests/fakes/fake_ldap.py`).
- **Done when** a fake ticket logs in, a wrong realm, unknown user or missing group is refused,
  and a refused account loses its sessions.

### Phase 3: the web app
- The login page tries single sign-on first; the form is the fallback, with the button
  **Log in with this computer's account**. A guest on a domain machine is logged in too.
- Settings → Users and roles: a FreeIPA badge, no password reset for linked people; FreeIPA's
  state under Access. Settings → Account: "Your password is your FreeIPA password".
- **Tests:** `ipagui` (jsdom).

### Phase 4: docs, Docker, homelab-ansible
- docs/users.md (FreeIPA section), docs/api.md, docs/configuration.md, CHANGELOG.
- Docker image: `libgssapi-krb5-2`.
- homelab-ansible (branch `hearth-ipa`): groups, host `hearth.home.lan` (A record), service
  `HTTP/hearth.home.lan` and its keytab, the CA and keytab mounted read-only, the settings,
  Caddy site `hearth.home.lan`. The workstation's browser policy where the repo manages it,
  else a manual step in docs/hearth.md.
