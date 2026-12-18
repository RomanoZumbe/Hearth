//! People from FreeIPA (plan/freeipa-login.md): logging in with the FreeIPA password (an LDAPS
//! bind as the person), single sign-on with a Kerberos ticket (HTTP Negotiate), and the groups
//! that say who may log in (`hearth-users`) and who is an admin (`hearth-admins`).
//!
//! A Hearth account is made on the first login and linked by the FreeIPA user name (uid); an
//! existing account with that name is linked instead (it keeps its plays, playlists and
//! settings). Hearth keeps no password for linked accounts. Accounts that aren't linked work as
//! before, also when FreeIPA can't be reached.

pub mod gss;
pub mod ldap;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, bail};

use crate::settings::Settings;
use crate::users::{self, Role, User};

/// The settings (`ipa_*` in hearth.toml).
#[derive(Debug, Clone)]
pub struct IpaConfig {
    pub url: ldap::Url,
    pub base: String,
    pub ca: Option<PathBuf>,
    pub users_group: String,
    pub admins_group: String,
    pub realm: String,
    pub keytab: Option<PathBuf>,
    pub principal: Option<String>,
    pub sso: bool,
}

impl IpaConfig {
    /// From the config file's keys; None when `ipa_url` is unset.
    pub fn from_config(c: &crate::config::Config) -> Result<Option<IpaConfig>> {
        let Some(url) = c.ipa_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) else { return Ok(None) };
        let url = ldap::parse_url(url)?;
        let base = match c.ipa_base.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            Some(b) => b.to_string(),
            None => {
                // ipa.home.lan → dc=home,dc=lan
                let parts: Vec<&str> = url.host.split('.').skip(1).collect();
                if parts.is_empty() {
                    bail!("ipa_base: can't tell the directory's base from {}; set ipa_base (e.g. \"dc=home,dc=lan\")", url.host);
                }
                parts.iter().map(|p| format!("dc={p}")).collect::<Vec<_>>().join(",")
            }
        };
        let realm = match c.ipa_realm.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            Some(r) => r.to_string(),
            None => base.split(',').filter_map(|p| p.trim().strip_prefix("dc=")).collect::<Vec<_>>().join(".").to_uppercase(),
        };
        let keytab = c.ipa_keytab.clone().filter(|p| !p.as_os_str().is_empty());
        Ok(Some(IpaConfig {
            url,
            base,
            ca: c.ipa_ca.clone().filter(|p| !p.as_os_str().is_empty()),
            users_group: c.ipa_users_group.clone(),
            admins_group: c.ipa_admins_group.clone(),
            realm,
            sso: c.ipa_sso && keytab.is_some(),
            principal: c.ipa_principal.clone().filter(|p| !p.trim().is_empty()),
            keytab,
        }))
    }

    fn users_dn(&self) -> String {
        format!("cn=users,cn=accounts,{}", self.base)
    }
}

/// A person as FreeIPA knows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub uid: String,
    /// The names of their groups (nested ones included).
    pub groups: Vec<String>,
    pub locked: bool,
}

/// What a password check gave.
#[derive(Debug)]
pub enum Check {
    Ok(Person),
    /// Wrong password or no such uid.
    Wrong,
    /// Right password, but the account is locked in FreeIPA.
    Locked,
    /// FreeIPA can't be reached (or answered with an error).
    Unavailable(String),
}

/// Where people are looked up: FreeIPA, or a fake in tests.
pub trait Directory: Send + Sync {
    /// Binds as the person with their password and reads their groups.
    fn check_password(&self, uid: &str, password: &str) -> Check;
    /// Looks someone up with Hearth's own (Kerberos) bind. `Ok(None)`: no such person.
    fn lookup(&self, uid: &str) -> Result<Option<Person>>;
}

/// FreeIPA over LDAPS.
pub struct Ldap {
    cfg: IpaConfig,
    tls: Option<Arc<rustls::ClientConfig>>,
    initiators: Option<Arc<dyn gss::Initiators>>,
}

impl Ldap {
    pub fn new(cfg: IpaConfig, initiators: Option<Arc<dyn gss::Initiators>>) -> Result<Ldap> {
        let tls = if cfg.url.tls { Some(ldap::tls_config(cfg.ca.as_deref())?) } else { None };
        Ok(Ldap { cfg, tls, initiators })
    }

    fn person(&self, c: &mut ldap::Conn, uid: &str) -> Result<Option<Person>> {
        let found = c.search_eq(&self.cfg.users_dn(), "uid", uid, &["uid", "memberOf", "nsAccountLock"])?;
        let Some(e) = found.into_iter().next() else { return Ok(None) };
        let suffix = format!(",cn=groups,cn=accounts,{}", self.cfg.base).to_ascii_lowercase();
        let groups = e
            .get("memberof")
            .iter()
            .filter_map(|dn| {
                let l = dn.to_ascii_lowercase().replace(", ", ",");
                let first = l.strip_suffix(&suffix)?;
                let name = first.strip_prefix("cn=")?;
                (!name.contains(',')).then(|| dn.split(',').next().unwrap_or("")[3..].to_string())
            })
            .collect();
        let locked = e.get("nsaccountlock").iter().any(|v| v.eq_ignore_ascii_case("true"));
        Ok(Some(Person { uid: e.get("uid").first().cloned().unwrap_or_else(|| uid.to_string()), groups, locked }))
    }
}

impl Directory for Ldap {
    fn check_password(&self, uid: &str, password: &str) -> Check {
        if password.is_empty() {
            return Check::Wrong; // an empty password would be an anonymous bind
        }
        let mut c = match ldap::Conn::open(&self.cfg.url, self.tls.as_ref()) {
            Ok(c) => c,
            Err(e) => return Check::Unavailable(format!("{e:#}")),
        };
        let dn = format!("uid={uid},{}", self.cfg.users_dn());
        let r = match c.simple_bind(&dn, password) {
            Ok(r) => r,
            Err(e) => return Check::Unavailable(format!("{e:#}")),
        };
        let out = match r.code {
            ldap::SUCCESS => match self.person(&mut c, uid) {
                Ok(Some(p)) if p.locked => Check::Locked,
                Ok(Some(p)) => Check::Ok(p),
                Ok(None) => Check::Wrong,
                Err(e) => Check::Unavailable(format!("{e:#}")),
            },
            ldap::INVALID_CREDENTIALS => Check::Wrong,
            // 389 DS: "Account inactivated" for locked accounts
            ldap::UNWILLING if r.message.to_ascii_lowercase().contains("inactivated") => Check::Locked,
            c => Check::Unavailable(format!("the directory answered {c} {}", r.message)),
        };
        c.unbind();
        out
    }

    fn lookup(&self, uid: &str) -> Result<Option<Person>> {
        let mut c = ldap::Conn::open(&self.cfg.url, self.tls.as_ref())?;
        if let Some(i) = &self.initiators {
            let mut init = i.new_initiator(&self.cfg.url.host)?;
            c.gssapi_bind(init.as_mut())?;
        }
        let p = self.person(&mut c, uid);
        c.unbind();
        p
    }
}

/// FreeIPA as Hearth uses it: the settings, the directory and (with single sign-on) the acceptor.
pub struct Ipa {
    pub cfg: IpaConfig,
    pub dir: Arc<dyn Directory>,
    pub acceptor: Option<Arc<dyn gss::Acceptor>>,
    /// Whether lookups without a password work (a keytab, or tests): the hourly check and
    /// single sign-on need them.
    pub can_lookup: bool,
}

static IPA: OnceLock<Option<Arc<Ipa>>> = OnceLock::new();

/// FreeIPA, when it is set up.
pub fn get() -> Option<Arc<Ipa>> {
    IPA.get().cloned().flatten()
}

/// Sets FreeIPA up from the config (once, at start). Problems with single sign-on are logged
/// and leave the password login on; a broken `ipa_url` or CA stops the start.
pub fn init(c: &crate::config::Config) -> Result<()> {
    let Some(cfg) = IpaConfig::from_config(c)? else {
        let _ = IPA.set(None);
        return Ok(());
    };
    let fake = std::env::var("HEARTH_IPA_FAKE_GSS").is_ok_and(|v| v == "1") && cfg.keytab.as_ref().is_some_and(|k| std::fs::read(k).is_ok_and(|b| b.starts_with(gss::fake::KEYTAB_MAGIC)));
    // unset: HTTP/hearth.<the directory's domain>
    let principal = cfg.principal.clone().unwrap_or_else(|| format!("HTTP/hearth.{}", cfg.url.host.split_once('.').map_or(cfg.url.host.as_str(), |(_, d)| d)));
    let principal = if principal.contains('@') { principal } else { format!("{principal}@{}", cfg.realm) };
    let mut initiators: Option<Arc<dyn gss::Initiators>> = None;
    let mut acceptor: Option<Arc<dyn gss::Acceptor>> = None;
    if let Some(kt) = &cfg.keytab {
        if fake {
            tracing::warn!("FreeIPA: FAKE Kerberos (HEARTH_IPA_FAKE_GSS and a fake keytab): for tests only");
            initiators = Some(Arc::new(gss::fake::FakeInitiators(principal.clone())));
            acceptor = Some(Arc::new(gss::fake::FakeAcceptor));
        } else {
            #[cfg(unix)]
            match gss::system::SystemAcceptor::new(kt) {
                Ok(a) => {
                    initiators = Some(Arc::new(gss::system::SystemInitiators { keytab: kt.clone(), principal: principal.clone() }));
                    acceptor = Some(Arc::new(a));
                }
                Err(e) => tracing::warn!("FreeIPA: single sign-on and the hourly group check are off: {e:#}"),
            }
            #[cfg(not(unix))]
            tracing::warn!("FreeIPA: single sign-on needs Linux (GSSAPI); {} is ignored", kt.display());
        }
    }
    let can_lookup = initiators.is_some();
    let dir = Arc::new(Ldap::new(cfg.clone(), initiators)?);
    let sso = cfg.sso && acceptor.is_some();
    tracing::info!(
        "FreeIPA: logins against {}:{} (groups {} / {}){}",
        cfg.url.host,
        cfg.url.port,
        cfg.users_group,
        cfg.admins_group,
        if sso { format!("; single sign-on as {principal}") } else { String::new() }
    );
    let _ = IPA.set(Some(Arc::new(Ipa { acceptor: if sso { acceptor } else { None }, cfg, dir, can_lookup })));
    Ok(())
}

/// A name typed at the login as a FreeIPA uid: `romano`, `Romano`, `romano@HOME.LAN`. None
/// when it can't be one (then only local accounts are checked).
pub fn uid_of(name: &str, realm: &str) -> Option<String> {
    let n = name.trim();
    let n = match n.rsplit_once('@') {
        Some((u, r)) if r.eq_ignore_ascii_case(realm) => u,
        Some(_) => return None,
        None => n,
    };
    let n = n.to_ascii_lowercase();
    let ok = !n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) && !n.starts_with('-');
    ok.then_some(n)
}

/// Why someone was turned away.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// Not in the users or admins group.
    NotInGroup,
    /// Locked or deleted in FreeIPA.
    Locked,
    /// An admin disabled the account in Hearth.
    Disabled,
    /// No users yet and this person isn't an admin.
    FirstNotAdmin,
}

impl Refusal {
    pub fn message(&self, ipa: &IpaConfig) -> String {
        match self {
            Refusal::NotInGroup => format!("you aren't in the FreeIPA group {} (ask an admin)", ipa.users_group),
            Refusal::Locked => "your FreeIPA account is locked".into(),
            Refusal::Disabled => "your account is disabled in Hearth".into(),
            Refusal::FirstNotAdmin => format!("the first account must be an admin (FreeIPA group {})", ipa.admins_group),
        }
    }
}

/// A linked or unlinked account row.
struct Linked {
    id: i64,
    role: Role,
    disabled: bool,
    ipa_off: bool,
}

fn linked(settings: &Settings, uid: &str) -> Result<Option<Linked>> {
    use rusqlite::OptionalExtension;
    Ok(settings
        .conn()
        .query_row("SELECT id, role, disabled, ipa_off FROM users WHERE ipa_uid = ?1", [uid], |r| {
            Ok(Linked {
                id: r.get(0)?,
                role: if r.get::<_, String>(1)? == "admin" {
                    Role::Admin
                } else if r.get::<_, String>(1)? == "user" {
                    Role::User
                } else {
                    Role::Listener
                },
                disabled: r.get::<_, i64>(2)? != 0,
                ipa_off: r.get::<_, i64>(3)? != 0,
            })
        })
        .optional()?)
}

/// Whether a Hearth account is linked to FreeIPA (no local password, changes in FreeIPA).
pub fn is_linked(settings: &Settings, user_id: i64) -> bool {
    settings.conn().query_row("SELECT ipa_uid IS NOT NULL FROM users WHERE id = ?1", [user_id], |r| r.get::<_, bool>(0)).unwrap_or(false)
}

fn active_admins_except(settings: &Settings, id: i64) -> i64 {
    settings.conn().query_row("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0 AND id != ?1", [id], |r| r.get(0)).unwrap_or(0)
}

/// Lets a person FreeIPA vouched for in (password or ticket): their linked account, else the
/// unlinked one with their name (linked now), else a new one. Syncs the admin flag.
pub fn admit(settings: &Settings, cfg: &IpaConfig, p: &Person) -> Result<std::result::Result<User, Refusal>> {
    let in_group = |g: &str| p.groups.iter().any(|x| x.eq_ignore_ascii_case(g));
    let admin = in_group(&cfg.admins_group);
    let allowed = admin || in_group(&cfg.users_group);
    let existing = linked(settings, &p.uid)?;
    if p.locked || !allowed {
        if let Some(l) = &existing {
            shut_out(settings, l.id, &p.uid);
        }
        return Ok(Err(if p.locked { Refusal::Locked } else { Refusal::NotInGroup }));
    }
    let id = match existing {
        Some(l) => {
            if l.disabled && !l.ipa_off {
                return Ok(Err(Refusal::Disabled));
            }
            if l.ipa_off {
                settings.conn().execute("UPDATE users SET disabled = 0, ipa_off = 0 WHERE id = ?1", [l.id])?;
                tracing::info!("FreeIPA: {} may log in again", p.uid);
            }
            sync_role(settings, l.id, l.role, admin, &p.uid)?;
            l.id
        }
        None => {
            use rusqlite::OptionalExtension;
            // an account with this name that isn't linked yet: linked now (its local password goes)
            let by_name: Option<(i64, String, bool)> =
                settings.conn().query_row("SELECT id, role, disabled FROM users WHERE name = ?1 AND ipa_uid IS NULL", [&p.uid], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0))).optional()?;
            match by_name {
                Some((_, _, true)) => return Ok(Err(Refusal::Disabled)),
                Some((id, role, false)) => {
                    settings.conn().execute("UPDATE users SET ipa_uid = ?1, pw_hash = '' WHERE id = ?2", rusqlite::params![p.uid, id])?;
                    tracing::info!("FreeIPA: the account {} is linked to FreeIPA now", p.uid);
                    let role = if role == "admin" {
                        Role::Admin
                    } else if role == "user" {
                        Role::User
                    } else {
                        Role::Listener
                    };
                    sync_role(settings, id, role, admin, &p.uid)?;
                    id
                }
                None => {
                    if !users::any(settings) && !admin {
                        return Ok(Err(Refusal::FirstNotAdmin));
                    }
                    let u = users::create_linked(settings, &p.uid, if admin { Role::Admin } else { Role::User }, &p.uid)?;
                    tracing::info!("FreeIPA: new account {} ({})", p.uid, if admin { "admin" } else { "user" });
                    u.id
                }
            }
        }
    };
    users::get(settings, id)?.map(Ok).ok_or_else(|| anyhow!("no such user"))
}

/// The admin flag follows `hearth-admins`: in it → admin; out of it → an admin becomes a user
/// (other roles stay as set in Hearth). Never the last admin.
fn sync_role(settings: &Settings, id: i64, role: Role, admin: bool, uid: &str) -> Result<()> {
    let want = match (admin, role) {
        (true, Role::Admin) | (false, Role::User | Role::Listener) => return Ok(()),
        (true, _) => "admin",
        (false, Role::Admin) => {
            if active_admins_except(settings, id) == 0 {
                tracing::warn!("FreeIPA: {uid} isn't in the admins group any more, but is Hearth's last admin: stays admin");
                return Ok(());
            }
            "user"
        }
    };
    settings.conn().execute("UPDATE users SET role = ?1 WHERE id = ?2", rusqlite::params![want, id])?;
    tracing::info!("FreeIPA: {uid} is {want} now");
    Ok(())
}

/// Disables a linked account FreeIPA no longer lets in (sessions end); the next login that
/// passes enables it again. Never the last admin.
fn shut_out(settings: &Settings, id: i64, uid: &str) {
    let c = settings.conn();
    let (role, disabled): (String, i64) = match c.query_row("SELECT role, disabled FROM users WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))) {
        Ok(x) => x,
        Err(_) => return,
    };
    if disabled != 0 {
        return;
    }
    drop(c);
    if role == "admin" && active_admins_except(settings, id) == 0 {
        tracing::warn!("FreeIPA: {uid} may no longer log in, but is Hearth's last admin: the account stays on (logins are refused)");
        return;
    }
    let c = settings.conn();
    let _ = c.execute("UPDATE users SET disabled = 1, ipa_off = 1 WHERE id = ?1", [id]);
    let _ = c.execute("DELETE FROM sessions WHERE user_id = ?1", [id]);
    tracing::info!("FreeIPA: {uid} may no longer log in; account disabled, logins ended");
}

/// The hourly check (with a keytab): everyone linked is looked up; those FreeIPA no longer lets
/// in are disabled, the admin flag follows the group. Returns how many were checked.
pub fn recheck(settings: &Settings, ipa: &Ipa) -> Result<usize> {
    let rows: Vec<(i64, String, String, bool, bool)> = {
        let c = settings.conn();
        let mut st = c.prepare("SELECT id, ipa_uid, role, disabled, ipa_off FROM users WHERE ipa_uid IS NOT NULL")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get::<_, i64>(4)? != 0)))?.collect::<rusqlite::Result<_>>()?
    };
    for (id, uid, role, disabled, ipa_off) in &rows {
        let p = ipa.dir.lookup(uid)?;
        let Some(p) = p else {
            shut_out(settings, *id, uid);
            continue;
        };
        let admin = p.groups.iter().any(|g| g.eq_ignore_ascii_case(&ipa.cfg.admins_group));
        let allowed = admin || p.groups.iter().any(|g| g.eq_ignore_ascii_case(&ipa.cfg.users_group));
        if p.locked || !allowed {
            shut_out(settings, *id, uid);
        } else if !*disabled || *ipa_off {
            // back in the group: enabled at their next login; the role follows now
            let role = if role == "admin" {
                Role::Admin
            } else if role == "user" {
                Role::User
            } else {
                Role::Listener
            };
            sync_role(settings, *id, role, admin, uid)?;
        }
    }
    Ok(rows.len())
}

/// Runs [`recheck`] every hour while Hearth runs (only with a keytab).
pub fn spawn_recheck(settings: Arc<Settings>) {
    let Some(ipa) = get().filter(|i| i.can_lookup) else { return };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            let (s, i) = (settings.clone(), ipa.clone());
            match tokio::task::spawn_blocking(move || recheck(&s, &i)).await {
                Ok(Ok(n)) => tracing::debug!("FreeIPA: checked {n} linked accounts"),
                Ok(Err(e)) => tracing::warn!("FreeIPA: the hourly check failed: {e:#}"),
                Err(_) => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ldap::testserver::Server;

    fn cfg(url: &str, ca: Option<PathBuf>) -> IpaConfig {
        IpaConfig {
            url: ldap::parse_url(url).unwrap(),
            base: "dc=home,dc=lan".into(),
            ca,
            users_group: "hearth-users".into(),
            admins_group: "hearth-admins".into(),
            realm: "HOME.LAN".into(),
            keytab: None,
            principal: None,
            sso: false,
        }
    }

    #[test]
    fn config_defaults() {
        let mut c: crate::config::Config = toml::from_str("ipa_url = \"ldaps://ipa.home.lan\"").unwrap();
        let i = IpaConfig::from_config(&c).unwrap().unwrap();
        assert_eq!((i.base.as_str(), i.realm.as_str(), i.users_group.as_str(), i.admins_group.as_str(), i.sso), ("dc=home,dc=lan", "HOME.LAN", "hearth-users", "hearth-admins", false));
        c.ipa_keytab = Some("/k".into());
        assert!(IpaConfig::from_config(&c).unwrap().unwrap().sso, "on with a keytab");
        c.ipa_url = None;
        assert!(IpaConfig::from_config(&c).unwrap().is_none());
        c.ipa_url = Some("ldaps://ipa".into());
        assert!(IpaConfig::from_config(&c).is_err(), "no domain to take the base from");
    }

    #[test]
    fn uids() {
        assert_eq!(uid_of(" Romano ", "HOME.LAN").as_deref(), Some("romano"));
        assert_eq!(uid_of("romano@home.lan", "HOME.LAN").as_deref(), Some("romano"));
        assert_eq!(uid_of("romano@OTHER", "HOME.LAN"), None);
        assert_eq!(uid_of("Anna Maria", "HOME.LAN"), None);
        assert_eq!(uid_of("x)(uid=*", "HOME.LAN"), None);
        assert_eq!(uid_of("", "HOME.LAN"), None);
    }

    #[test]
    fn password_checks_against_the_directory() {
        let srv = Server::start(true);
        srv.add("anna", "secret", &["hearth-users"]);
        srv.add("ben", "secret", &["editors"]);
        srv.add("carl", "secret", &["hearth-admins"]);
        srv.users.lock().get_mut("carl").unwrap().locked = true;
        let ca = std::env::temp_dir().join(format!("hearth-ipa-ca-{}", std::process::id()));
        std::fs::write(&ca, srv.ca_pem.as_ref().unwrap()).unwrap();
        let d = Ldap::new(cfg(&srv.url, Some(ca.clone())), None).unwrap();
        match d.check_password("anna", "secret") {
            Check::Ok(p) => assert_eq!(p, Person { uid: "anna".into(), groups: vec!["hearth-users".into()], locked: false }),
            o => panic!("{o:?}"),
        }
        assert!(matches!(d.check_password("anna", "nope"), Check::Wrong));
        assert!(matches!(d.check_password("anna", ""), Check::Wrong), "never an anonymous bind");
        assert!(matches!(d.check_password("nobody", "secret"), Check::Wrong));
        assert!(matches!(d.check_password("ben", "secret"), Check::Ok(p) if p.groups == ["editors"]));
        assert!(matches!(d.check_password("carl", "secret"), Check::Locked));
        // without a Kerberos bind, lookups are anonymous: FreeIPA hides the groups
        assert_eq!(d.lookup("anna").unwrap().unwrap().groups, Vec::<String>::new());
        // with Hearth's (fake) Kerberos bind they show
        let d2 = Ldap::new(cfg(&srv.url, Some(ca.clone())), Some(Arc::new(gss::fake::FakeInitiators("HTTP/hearth.home.lan@HOME.LAN".into())))).unwrap();
        assert_eq!(d2.lookup("anna").unwrap().unwrap().groups, ["hearth-users"]);
        assert!(d2.lookup("nobody").unwrap().is_none());
        // unreachable
        let off = Ldap::new(cfg("ldaps://127.0.0.1:1", Some(ca.clone())), None).unwrap();
        assert!(matches!(off.check_password("anna", "secret"), Check::Unavailable(_)));
        let _ = std::fs::remove_file(&ca);
    }

    fn person(uid: &str, groups: &[&str]) -> Person {
        Person { uid: uid.into(), groups: groups.iter().map(|g| g.to_string()).collect(), locked: false }
    }

    #[test]
    fn accounts_made_linked_and_synced() {
        let s = Settings::in_memory();
        let c = cfg("ldaps://ipa.home.lan", None);
        // no users yet: the first account must be an admin
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap_err(), Refusal::FirstNotAdmin);
        // an existing local admin "Romano" with history: linked by name, keeps its id
        let romano = users::create(&s, "Romano", Role::Admin, "local-pw", Some("1234")).unwrap();
        let u = admit(&s, &c, &person("romano", &["hearth-users", "hearth-admins"])).unwrap().unwrap();
        assert_eq!((u.id, u.role, u.ipa.as_deref()), (romano.id, Role::Admin, Some("romano")));
        assert!(users::check_login(&s, "Romano", Some("local-pw"), None).is_none(), "the local password is gone");
        assert!(users::check_login(&s, "Romano", None, Some("1234")).is_some(), "the PIN stays");
        assert!(is_linked(&s, romano.id));
        // a new person in the users group: a new account, a user
        let anna = admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap();
        assert_eq!((anna.name.as_str(), anna.role), ("anna", Role::User));
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap().id, anna.id, "the same account next time");
        // made admin in FreeIPA, and back
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-admins"])).unwrap().unwrap().role, Role::Admin);
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap().role, Role::User);
        // a listener set in Hearth stays a listener
        users::update(&s, anna.id, &users::Change { role: Some(Role::Listener), ..Default::default() }).unwrap();
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap().role, Role::Listener);
        // out of the group: refused, disabled, sessions end; back in: enabled
        let t = users::new_session(&s, anna.id, "web", "x", Some(100)).unwrap();
        assert_eq!(admit(&s, &c, &person("anna", &["editors"])).unwrap().unwrap_err(), Refusal::NotInGroup);
        assert!(users::get(&s, anna.id).unwrap().unwrap().disabled && users::session_user(&s, &t).is_none());
        assert!(!admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap().disabled);
        // disabled by an admin in Hearth: stays out
        users::update(&s, anna.id, &users::Change { disabled: Some(true), ..Default::default() }).unwrap();
        assert_eq!(admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap_err(), Refusal::Disabled);
        // locked in FreeIPA
        let mut l = person("romano", &["hearth-admins"]);
        l.locked = true;
        assert_eq!(admit(&s, &c, &l).unwrap().unwrap_err(), Refusal::Locked);
        // ... but Romano is the last admin: the account stays on (only this login is refused)
        assert!(!users::get(&s, romano.id).unwrap().unwrap().disabled);
        assert_eq!(admit(&s, &c, &person("romano", &["hearth-users"])).unwrap().unwrap().role, Role::Admin, "the last admin isn't demoted");
        // a local account that isn't in FreeIPA is untouched
        let ben = users::create(&s, "Ben", Role::User, "benpass", None).unwrap();
        assert!(users::check_login(&s, "Ben", Some("benpass"), None).is_some() && !is_linked(&s, ben.id));
    }

    #[test]
    fn hourly_check() {
        let srv = Server::start(false);
        srv.add("anna", "x", &["hearth-users"]);
        srv.add("carl", "x", &["hearth-admins"]);
        let s = Settings::in_memory();
        let c = cfg(&srv.url, None);
        let ipa = Ipa { cfg: c.clone(), dir: Arc::new(Ldap::new(c.clone(), Some(Arc::new(gss::fake::FakeInitiators("HTTP/h@HOME.LAN".into())))).unwrap()), acceptor: None, can_lookup: true };
        let carl = admit(&s, &c, &person("carl", &["hearth-admins"])).unwrap().unwrap();
        let anna = admit(&s, &c, &person("anna", &["hearth-users"])).unwrap().unwrap();
        let t = users::new_session(&s, anna.id, "web", "x", Some(100)).unwrap();
        assert_eq!(recheck(&s, &ipa).unwrap(), 2);
        assert!(users::session_user(&s, &t).is_some(), "nothing changed");
        srv.users.lock().get_mut("anna").unwrap().groups = vec!["hearth-admins".into()];
        recheck(&s, &ipa).unwrap();
        assert_eq!(users::get(&s, anna.id).unwrap().unwrap().role, Role::Admin);
        srv.users.lock().remove("anna");
        recheck(&s, &ipa).unwrap();
        assert!(users::get(&s, anna.id).unwrap().unwrap().disabled && users::session_user(&s, &t).is_none(), "deleted in FreeIPA");
        assert!(!users::get(&s, carl.id).unwrap().unwrap().disabled);
    }
}
