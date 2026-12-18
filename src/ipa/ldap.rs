//! A small LDAPv3 client: simple and SASL binds, one-level searches, over LDAPS (rustls) or plain
//! LDAP (tests). Only what logging in against FreeIPA needs; blocking, with timeouts, so callers
//! run it in `spawn_blocking`.
//!
//! The BER encoding of RFC 4511 by hand: every element is tag, length, content. The test server
//! at the end speaks the same subset.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

/// How long connecting and each answer may take.
pub const TIMEOUT: Duration = Duration::from_secs(8);

// ---- BER

pub(crate) fn len_bytes(n: usize) -> Vec<u8> {
    if n < 0x80 {
        vec![n as u8]
    } else {
        let b: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|x| *x == 0).collect();
        let mut v = vec![0x80 | b.len() as u8];
        v.extend(b);
        v
    }
}

pub(crate) fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend(len_bytes(content.len()));
    v.extend_from_slice(content);
    v
}

pub(crate) fn int(tag: u8, n: i64) -> Vec<u8> {
    let mut b: Vec<u8> = n.to_be_bytes().to_vec();
    while b.len() > 1 && ((b[0] == 0 && b[1] & 0x80 == 0) || (b[0] == 0xff && b[1] & 0x80 != 0)) {
        b.remove(0);
    }
    tlv(tag, &b)
}

pub(crate) fn octets(s: &[u8]) -> Vec<u8> {
    tlv(0x04, s)
}

pub(crate) fn seq(tag: u8, parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(tag, &parts.concat())
}

/// One element read from a buffer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
}

impl<'a> Tlv<'a> {
    pub fn int(&self) -> Result<i64> {
        if self.body.is_empty() || self.body.len() > 8 {
            bail!("bad integer");
        }
        let mut n: i64 = if self.body[0] & 0x80 != 0 { -1 } else { 0 };
        for b in self.body {
            n = (n << 8) | *b as i64;
        }
        Ok(n)
    }
    pub fn children(&self) -> Result<Vec<Tlv<'a>>> {
        let mut out = Vec::new();
        let mut rest = self.body;
        while !rest.is_empty() {
            let (t, r) = read_tlv(rest)?;
            out.push(t);
            rest = r;
        }
        Ok(out)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(self.body).into_owned()
    }
}

/// The element at the start of `buf`, and what follows it.
pub(crate) fn read_tlv(buf: &[u8]) -> Result<(Tlv<'_>, &[u8])> {
    let (&tag, rest) = buf.split_first().ok_or_else(|| anyhow!("short BER element"))?;
    let (&l0, mut rest) = rest.split_first().ok_or_else(|| anyhow!("short BER element"))?;
    let len = if l0 & 0x80 == 0 {
        l0 as usize
    } else {
        let n = (l0 & 0x7f) as usize;
        if n == 0 || n > 4 || rest.len() < n {
            bail!("bad BER length");
        }
        let l = rest[..n].iter().fold(0usize, |a, b| (a << 8) | *b as usize);
        rest = &rest[n..];
        l
    };
    if rest.len() < len {
        bail!("short BER element");
    }
    Ok((Tlv { tag, body: &rest[..len] }, &rest[len..]))
}

/// Reads one whole element (an LDAP message) from a stream.
pub(crate) fn read_message(r: &mut dyn Read) -> Result<Vec<u8>> {
    let mut head = [0u8; 2];
    r.read_exact(&mut head)?;
    let mut msg = head.to_vec();
    let len = if head[1] & 0x80 == 0 {
        head[1] as usize
    } else {
        let n = (head[1] & 0x7f) as usize;
        if n == 0 || n > 4 {
            bail!("bad BER length");
        }
        let mut lb = vec![0u8; n];
        r.read_exact(&mut lb)?;
        msg.extend_from_slice(&lb);
        lb.iter().fold(0usize, |a, b| (a << 8) | *b as usize)
    };
    if len > 4 << 20 {
        bail!("LDAP message too large");
    }
    let start = msg.len();
    msg.resize(start + len, 0);
    r.read_exact(&mut msg[start..])?;
    Ok(msg)
}

// ---- LDAP

pub const SUCCESS: i64 = 0;
pub const SASL_IN_PROGRESS: i64 = 14;
pub const INVALID_CREDENTIALS: i64 = 49;
pub const UNWILLING: i64 = 53;

/// A bind's or search's result.
#[derive(Debug, Clone)]
pub struct LdapResult {
    pub code: i64,
    pub message: String,
    /// The server's SASL answer (binds).
    pub sasl: Option<Vec<u8>>,
}

/// An entry found: its DN and attributes (names in lower case).
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub dn: String,
    pub attrs: Vec<(String, Vec<String>)>,
}

impl Entry {
    pub fn get(&self, name: &str) -> &[String] {
        self.attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_slice()).unwrap_or(&[])
    }
}

/// Where the server is: `ldaps://host[:636]` or `ldap://host[:389]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Url {
    pub tls: bool,
    pub host: String,
    pub port: u16,
}

pub fn parse_url(s: &str) -> Result<Url> {
    let s = s.trim().trim_end_matches('/');
    let (tls, rest) = if let Some(r) = s.strip_prefix("ldaps://") {
        (true, r)
    } else if let Some(r) = s.strip_prefix("ldap://") {
        (false, r)
    } else {
        bail!("ipa_url: {s:?} isn't ldaps://host or ldap://host");
    };
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') || h.ends_with(']') => (h, p.parse::<u16>().map_err(|_| anyhow!("ipa_url: bad port in {s:?}"))?),
        _ => (rest, if tls { 636 } else { 389 }),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        bail!("ipa_url: no host in {s:?}");
    }
    Ok(Url { tls, host: host.to_string(), port })
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// One connection to the directory.
pub struct Conn {
    io: Box<dyn Stream>,
    next_id: i64,
}

/// The TLS settings for LDAPS: the CA file (PEM), else the system's web roots.
pub fn tls_config(ca: Option<&std::path::Path>) -> Result<Arc<rustls::ClientConfig>> {
    use rustls_pki_types::CertificateDer;
    use rustls_pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    match ca {
        Some(p) => {
            for c in CertificateDer::pem_file_iter(p).with_context(|| format!("reading {}", p.display()))? {
                roots.add(c.with_context(|| format!("parsing {}", p.display()))?).context("the FreeIPA CA")?;
            }
            if roots.is_empty() {
                bail!("{} has no certificate", p.display());
            }
        }
        None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    let cfg =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
    Ok(Arc::new(cfg))
}

impl Conn {
    pub fn open(url: &Url, tls: Option<&Arc<rustls::ClientConfig>>) -> Result<Conn> {
        // every address in turn ("localhost" may be ::1 first, the server on 127.0.0.1)
        let mut last = anyhow!("{} has no address", url.host);
        let mut tcp = None;
        for addr in (url.host.as_str(), url.port).to_socket_addrs().with_context(|| format!("resolving {}", url.host))? {
            match TcpStream::connect_timeout(&addr, TIMEOUT) {
                Ok(t) => {
                    tcp = Some(t);
                    break;
                }
                Err(e) => last = anyhow::Error::from(e).context(format!("connecting to {}:{}", url.host, url.port)),
            }
        }
        let tcp = tcp.ok_or(last)?;
        tcp.set_read_timeout(Some(TIMEOUT))?;
        tcp.set_write_timeout(Some(TIMEOUT))?;
        let io: Box<dyn Stream> = if url.tls {
            let cfg = tls.cloned().ok_or_else(|| anyhow!("no TLS settings"))?;
            let name = rustls_pki_types::ServerName::try_from(url.host.clone()).map_err(|_| anyhow!("bad host name {}", url.host))?;
            let conn = rustls::ClientConnection::new(cfg, name)?;
            Box::new(rustls::StreamOwned::new(conn, tcp))
        } else {
            Box::new(tcp)
        };
        Ok(Conn { io, next_id: 1 })
    }

    fn send(&mut self, op: Vec<u8>) -> Result<i64> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = seq(0x30, &[int(0x02, id), op]);
        self.io.write_all(&msg)?;
        self.io.flush()?;
        Ok(id)
    }

    /// The next message for `id`: its protocol operation's tag and body.
    fn recv(&mut self, id: i64) -> Result<(u8, Vec<u8>)> {
        loop {
            let raw = read_message(&mut self.io).context("reading from the directory")?;
            let (m, _) = read_tlv(&raw)?;
            let parts = m.children()?;
            let (Some(mid), Some(op)) = (parts.first(), parts.get(1)) else { bail!("malformed LDAP message") };
            if mid.int()? != id {
                continue; // a notice of disconnection (id 0) or a stray answer
            }
            return Ok((op.tag, op.body.to_vec()));
        }
    }

    fn result(body: &[u8]) -> Result<LdapResult> {
        let t = Tlv { tag: 0x30, body };
        let p = t.children()?;
        let code = p.first().ok_or_else(|| anyhow!("malformed LDAP result"))?.int()?;
        let message = p.get(2).map(|x| x.text()).unwrap_or_default();
        let sasl = p.iter().find(|x| x.tag == 0x87).map(|x| x.body.to_vec());
        Ok(LdapResult { code, message, sasl })
    }

    pub fn simple_bind(&mut self, dn: &str, password: &str) -> Result<LdapResult> {
        let op = seq(0x60, &[int(0x02, 3), octets(dn.as_bytes()), tlv(0x80, password.as_bytes())]);
        let id = self.send(op)?;
        let (tag, body) = self.recv(id)?;
        if tag != 0x61 {
            bail!("unexpected answer to a bind");
        }
        Self::result(&body)
    }

    pub fn sasl_bind(&mut self, mech: &str, creds: &[u8]) -> Result<LdapResult> {
        let sasl = seq(0xa3, &[octets(mech.as_bytes()), octets(creds)]);
        let op = seq(0x60, &[int(0x02, 3), octets(b""), sasl]);
        let id = self.send(op)?;
        let (tag, body) = self.recv(id)?;
        if tag != 0x61 {
            bail!("unexpected answer to a bind");
        }
        Self::result(&body)
    }

    /// SASL GSSAPI (RFC 4752) with this initiator: the context, then "no security layer"
    /// (the connection is TLS already).
    pub fn gssapi_bind(&mut self, init: &mut dyn super::gss::Initiator) -> Result<()> {
        let mut input: Option<Vec<u8>> = None;
        for _ in 0..8 {
            let (out, done) = init.step(input.as_deref())?;
            let r = self.sasl_bind("GSSAPI", &out)?;
            match r.code {
                SUCCESS => return Ok(()),
                SASL_IN_PROGRESS => {}
                c => bail!("the directory refused Hearth's Kerberos bind ({c}: {})", r.message),
            }
            let server = r.sasl.unwrap_or_default();
            if done {
                let offer = init.unwrap(&server)?;
                if offer.len() < 4 || offer[0] & 1 == 0 {
                    bail!("the directory wants a SASL security layer");
                }
                let reply = init.wrap(&[1, 0, 0, 0])?;
                let r = self.sasl_bind("GSSAPI", &reply)?;
                if r.code != SUCCESS {
                    bail!("the directory refused Hearth's Kerberos bind ({}: {})", r.code, r.message);
                }
                return Ok(());
            }
            input = Some(server);
        }
        bail!("the Kerberos bind took too many steps")
    }

    /// Entries one level below `base` whose `attr` equals `value` (an equality filter; the
    /// value is sent as bytes, so nothing in it can change the filter).
    pub fn search_eq(&mut self, base: &str, attr: &str, value: &str, attrs: &[&str]) -> Result<Vec<Entry>> {
        let filter = seq(0xa3, &[octets(attr.as_bytes()), octets(value.as_bytes())]);
        let wanted: Vec<Vec<u8>> = attrs.iter().map(|a| octets(a.as_bytes())).collect();
        let op = seq(0x63, &[octets(base.as_bytes()), int(0x0a, 1), int(0x0a, 0), int(0x02, 2), int(0x02, 10), tlv(0x01, &[0]), filter, seq(0x30, &wanted)]);
        let id = self.send(op)?;
        let mut out = Vec::new();
        loop {
            let (tag, body) = self.recv(id)?;
            match tag {
                0x64 => {
                    let t = Tlv { tag, body: &body };
                    let p = t.children()?;
                    let dn = p.first().map(|x| x.text()).unwrap_or_default();
                    let mut e = Entry { dn, attrs: vec![] };
                    if let Some(list) = p.get(1) {
                        for a in list.children()? {
                            let ap = a.children()?;
                            let name = ap.first().map(|x| x.text().to_ascii_lowercase()).unwrap_or_default();
                            let vals = ap.get(1).map(|v| v.children().map(|c| c.iter().map(|x| x.text()).collect()).unwrap_or_default()).unwrap_or_default();
                            e.attrs.push((name, vals));
                        }
                    }
                    out.push(e);
                }
                0x73 => {} // a referral elsewhere: not followed
                0x65 => {
                    let r = Self::result(&body)?;
                    if r.code != SUCCESS && r.code != 4 {
                        bail!("searching the directory: {} {}", r.code, r.message);
                    }
                    return Ok(out);
                }
                _ => bail!("unexpected answer to a search"),
            }
        }
    }

    pub fn unbind(mut self) {
        let _ = self.send(tlv(0x42, &[]));
    }
}

#[cfg(test)]
pub(crate) mod testserver {
    //! An in-process directory for tests: FreeIPA's layout and access rules in small. Anonymous
    //! searches don't see `memberOf` (as in FreeIPA); a bound user or Hearth's Kerberos bind
    //! (the fake GSSAPI of `gss::fake`) do.
    use super::*;
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone)]
    pub struct User {
        pub password: String,
        pub groups: Vec<String>,
        pub locked: bool,
    }

    pub struct Server {
        pub url: String,
        pub ca_pem: Option<String>,
        pub users: Arc<parking_lot::Mutex<HashMap<String, User>>>,
        /// How many binds it answered.
        pub binds: Arc<AtomicUsize>,
    }

    pub const BASE: &str = "dc=home,dc=lan";

    impl Server {
        pub fn start(tls: bool) -> Server {
            let users: Arc<parking_lot::Mutex<HashMap<String, User>>> = Default::default();
            let binds = Arc::new(AtomicUsize::new(0));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let (cfg, ca_pem) = if tls {
                let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
                let cert = ck.cert.der().clone();
                let key = rustls_pki_types::PrivateKeyDer::Pkcs8(ck.signing_key.serialize_der().into());
                let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![cert], key)
                    .unwrap();
                (Some(Arc::new(cfg)), Some(ck.cert.pem()))
            } else {
                (None, None)
            };
            let (u2, b2) = (users.clone(), binds.clone());
            std::thread::spawn(move || {
                for s in listener.incoming().flatten() {
                    let (u, b, cfg) = (u2.clone(), b2.clone(), cfg.clone());
                    std::thread::spawn(move || {
                        let io: Box<dyn Stream> = match cfg {
                            Some(c) => Box::new(rustls::StreamOwned::new(rustls::ServerConnection::new(c).unwrap(), s)),
                            None => Box::new(s),
                        };
                        let _ = serve(io, &u, &b);
                    });
                }
            });
            let scheme = if tls { "ldaps" } else { "ldap" };
            Server { url: format!("{scheme}://localhost:{port}"), ca_pem, users, binds }
        }

        pub fn add(&self, uid: &str, password: &str, groups: &[&str]) {
            self.users.lock().insert(uid.into(), User { password: password.into(), groups: groups.iter().map(|g| g.to_string()).collect(), locked: false });
        }
    }

    fn answer(io: &mut dyn Stream, id: i64, op: Vec<u8>) -> Result<()> {
        io.write_all(&seq(0x30, &[int(0x02, id), op]))?;
        io.flush()?;
        Ok(())
    }

    fn result(tag: u8, code: i64, msg: &str, sasl: Option<&[u8]>) -> Vec<u8> {
        let mut parts = vec![int(0x0a, code), octets(b""), octets(msg.as_bytes())];
        if let Some(s) = sasl {
            parts.push(tlv(0x87, s));
        }
        seq(tag, &parts)
    }

    fn serve(mut io: Box<dyn Stream>, users: &parking_lot::Mutex<HashMap<String, User>>, binds: &AtomicUsize) -> Result<()> {
        // who is bound: None anonymous, Some(uid or principal)
        let mut bound: Option<String> = None;
        let mut sasl_step = 0;
        let mut sasl_who = String::new();
        loop {
            let raw = read_message(&mut io)?;
            let (m, _) = read_tlv(&raw)?;
            let p = m.children()?;
            let id = p[0].int()?;
            let op = p[1];
            match op.tag {
                0x60 => {
                    binds.fetch_add(1, Ordering::Relaxed);
                    let b = op.children()?;
                    let dn = b[1].text();
                    let auth = b[2];
                    if auth.tag == 0x80 {
                        let pw = auth.text();
                        let uid = dn.strip_prefix("uid=").and_then(|r| r.strip_suffix(&format!(",cn=users,cn=accounts,{BASE}"))).unwrap_or("").to_string();
                        let u = users.lock().get(&uid).cloned();
                        let (code, msg) = match u {
                            _ if pw.is_empty() => (SUCCESS, ""), // anonymous, as LDAP does
                            Some(u) if u.locked && u.password == pw => (UNWILLING, "Account inactivated. Contact system administrator."),
                            Some(u) if u.password == pw => (SUCCESS, ""),
                            _ => (INVALID_CREDENTIALS, ""),
                        };
                        bound = if code == SUCCESS && !pw.is_empty() { Some(uid) } else { None };
                        answer(&mut io, id, result(0x61, code, msg, None))?;
                    } else {
                        let s = auth.children()?;
                        let creds = s.get(1).map(|c| c.body.to_vec()).unwrap_or_default();
                        let (code, back): (i64, Vec<u8>) = match sasl_step {
                            0 => match creds.strip_prefix(b"FAKE-GSS:") {
                                Some(p) => {
                                    sasl_who = String::from_utf8_lossy(p).into_owned();
                                    sasl_step = 1;
                                    (SASL_IN_PROGRESS, b"FAKE-AP-REP".to_vec())
                                }
                                None => (INVALID_CREDENTIALS, vec![]),
                            },
                            1 => {
                                sasl_step = 2;
                                (SASL_IN_PROGRESS, [b"WRAP:".as_slice(), &[0x07, 0, 0x10, 0]].concat())
                            }
                            _ => {
                                sasl_step = 0;
                                if creds.strip_prefix(b"WRAP:").is_some_and(|c| c.first() == Some(&1)) {
                                    bound = Some(sasl_who.clone());
                                    (SUCCESS, vec![])
                                } else {
                                    (INVALID_CREDENTIALS, vec![])
                                }
                            }
                        };
                        answer(&mut io, id, result(0x61, code, "", if code == SASL_IN_PROGRESS { Some(&back) } else { None }))?;
                    }
                }
                0x63 => {
                    let s = op.children()?;
                    let base = s[0].text();
                    let f = s[6].children()?;
                    let (attr, value) = (f[0].text(), f[1].text());
                    if base == format!("cn=users,cn=accounts,{BASE}") && attr == "uid" {
                        let u = users.lock().get(&value).cloned();
                        if let Some(u) = u {
                            let mut attrs = vec![seq(0x30, &[octets(b"uid"), seq(0x31, &[octets(value.as_bytes())])])];
                            if bound.is_some() {
                                let groups: Vec<Vec<u8>> = u.groups.iter().map(|g| octets(format!("cn={g},cn=groups,cn=accounts,{BASE}").as_bytes())).collect();
                                attrs.push(seq(0x30, &[octets(b"memberOf"), seq(0x31, &groups)]));
                                if u.locked {
                                    attrs.push(seq(0x30, &[octets(b"nsAccountLock"), seq(0x31, &[octets(b"TRUE")])]));
                                }
                            }
                            let dn = format!("uid={value},cn=users,cn=accounts,{BASE}");
                            answer(&mut io, id, seq(0x64, &[octets(dn.as_bytes()), seq(0x30, &attrs)]))?;
                        }
                    }
                    answer(&mut io, id, result(0x65, SUCCESS, "", None))?;
                }
                0x42 => return Ok(()),
                _ => answer(&mut io, id, result(0x61, 2, "unsupported", None))?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ber_round_trip() {
        for n in [0i64, 1, 127, 128, 255, 256, 65535, -1, -129, 1 << 40] {
            let e = int(0x02, n);
            assert_eq!(read_tlv(&e).unwrap().0.int().unwrap(), n, "{n}");
        }
        let long = vec![7u8; 300];
        let e = octets(&long);
        assert_eq!(&e[..4], &[0x04, 0x82, 0x01, 0x2c]);
        let (t, rest) = read_tlv(&e).unwrap();
        assert!(t.body == long.as_slice() && rest.is_empty());
        assert!(read_tlv(&[0x04, 0x05, 1, 2]).is_err(), "short");
        assert_eq!(read_message(&mut e.as_slice()).unwrap(), e);
    }

    #[test]
    fn urls() {
        assert_eq!(parse_url("ldaps://ipa.home.lan").unwrap(), Url { tls: true, host: "ipa.home.lan".into(), port: 636 });
        assert_eq!(parse_url("ldap://localhost:3389/").unwrap(), Url { tls: false, host: "localhost".into(), port: 3389 });
        assert!(parse_url("https://ipa").is_err() && parse_url("ldaps://").is_err() && parse_url("ldaps://h:x").is_err());
    }

    #[test]
    fn bind_and_search_over_tls() {
        let srv = testserver::Server::start(true);
        srv.add("anna", "secret", &["hearth-users"]);
        let dir = std::env::temp_dir().join(format!("hearth-ldap-ca-{}", std::process::id()));
        std::fs::write(&dir, srv.ca_pem.as_ref().unwrap()).unwrap();
        let tls = tls_config(Some(&dir)).unwrap();
        let url = parse_url(&srv.url).unwrap();
        let mut c = Conn::open(&url, Some(&tls)).unwrap();
        let base = format!("cn=users,cn=accounts,{}", testserver::BASE);
        // anonymous: no groups
        let e = c.search_eq(&base, "uid", "anna", &["memberOf"]).unwrap();
        assert!(e.len() == 1 && e[0].get("memberof").is_empty());
        assert_eq!(c.simple_bind(&format!("uid=anna,{base}"), "wrong").unwrap().code, INVALID_CREDENTIALS);
        assert_eq!(c.simple_bind(&format!("uid=anna,{base}"), "secret").unwrap().code, SUCCESS);
        let e = c.search_eq(&base, "uid", "anna", &["memberOf"]).unwrap();
        assert_eq!(e[0].get("memberOf"), ["cn=hearth-users,cn=groups,cn=accounts,dc=home,dc=lan"]);
        assert!(c.search_eq(&base, "uid", "anna)(uid=*", &[]).unwrap().is_empty(), "the value is bytes, not filter text");
        assert_eq!(srv.binds.load(std::sync::atomic::Ordering::Relaxed), 2);
        c.unbind();
        // another CA: refused
        let other = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        std::fs::write(&dir, other.cert.pem()).unwrap();
        let bad = tls_config(Some(&dir)).unwrap();
        assert!(Conn::open(&url, Some(&bad)).and_then(|mut c| c.simple_bind("", "")).is_err());
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn gssapi_bind_with_the_fake() {
        let srv = testserver::Server::start(false);
        srv.add("anna", "secret", &["hearth-admins"]);
        let mut c = Conn::open(&parse_url(&srv.url).unwrap(), None).unwrap();
        let mut init = super::super::gss::fake::FakeInitiator::new("HTTP/hearth.home.lan@HOME.LAN");
        c.gssapi_bind(&mut init).unwrap();
        let e = c.search_eq(&format!("cn=users,cn=accounts,{}", testserver::BASE), "uid", "anna", &["memberOf"]).unwrap();
        assert_eq!(e[0].get("memberof").len(), 1);
    }
}
