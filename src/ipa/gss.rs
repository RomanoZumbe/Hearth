//! Kerberos through GSSAPI: accepting a browser's ticket (single sign-on) and Hearth's own bind
//! to the directory (SASL GSSAPI with the service keytab).
//!
//! Both sit behind traits so the tests need no KDC. The real ones use the system's MIT
//! `libgssapi_krb5.so.2`, loaded at run time (dlopen): no build dependency, and without the
//! library single sign-on is off.

use anyhow::{Result, bail};

/// What a browser's ticket said: who it is (`romano@HOME.LAN`) and the answer token for
/// `WWW-Authenticate: Negotiate` (mutual authentication), if any.
#[derive(Debug, Clone)]
pub struct Accepted {
    pub principal: String,
    pub output: Option<Vec<u8>>,
}

/// Checks a token from `Authorization: Negotiate`.
pub trait Acceptor: Send + Sync {
    fn accept(&self, token: &[u8]) -> Result<Accepted>;
}

/// The client side of a GSSAPI context (Hearth's bind to the directory).
pub trait Initiator: Send {
    /// The next token to send, and whether the context is complete.
    fn step(&mut self, input: Option<&[u8]>) -> Result<(Vec<u8>, bool)>;
    fn wrap(&mut self, data: &[u8]) -> Result<Vec<u8>>;
    fn unwrap(&mut self, data: &[u8]) -> Result<Vec<u8>>;
}

/// Makes a new initiator per bind (`target`: the directory's host name).
pub trait Initiators: Send + Sync {
    fn new_initiator(&self, target_host: &str) -> Result<Box<dyn Initiator>>;
}

/// The fake mechanism of the tests (unit tests, the `ipa` suite with `tests/fakes/fake_ldap.py`):
/// a "ticket" is `FAKE-GSS:<principal>`, wrapping prefixes `WRAP:`. Only used when the keytab
/// file says it is a fake one and `HEARTH_IPA_FAKE_GSS=1` is set.
pub mod fake {
    use super::*;

    pub const KEYTAB_MAGIC: &[u8] = b"HEARTH-FAKE-KEYTAB";

    pub struct FakeAcceptor;

    impl Acceptor for FakeAcceptor {
        fn accept(&self, token: &[u8]) -> Result<Accepted> {
            match token.strip_prefix(b"FAKE-GSS:") {
                Some(p) if !p.is_empty() => Ok(Accepted { principal: String::from_utf8_lossy(p).into_owned(), output: Some(b"FAKE-AP-REP".to_vec()) }),
                _ => bail!("not a valid ticket"),
            }
        }
    }

    pub struct FakeInitiator {
        principal: String,
        step: u8,
    }

    impl FakeInitiator {
        pub fn new(principal: &str) -> Self {
            FakeInitiator { principal: principal.into(), step: 0 }
        }
    }

    impl Initiator for FakeInitiator {
        fn step(&mut self, input: Option<&[u8]>) -> Result<(Vec<u8>, bool)> {
            self.step += 1;
            match (self.step, input) {
                (1, None) => Ok((format!("FAKE-GSS:{}", self.principal).into_bytes(), false)),
                (2, Some(b"FAKE-AP-REP")) => Ok((vec![], true)),
                _ => bail!("fake GSSAPI: unexpected step"),
            }
        }
        fn wrap(&mut self, data: &[u8]) -> Result<Vec<u8>> {
            Ok([b"WRAP:".as_slice(), data].concat())
        }
        fn unwrap(&mut self, data: &[u8]) -> Result<Vec<u8>> {
            data.strip_prefix(b"WRAP:").map(<[u8]>::to_vec).ok_or_else(|| anyhow::anyhow!("fake GSSAPI: not wrapped"))
        }
    }

    pub struct FakeInitiators(pub String);

    impl Initiators for FakeInitiators {
        fn new_initiator(&self, _target: &str) -> Result<Box<dyn Initiator>> {
            Ok(Box::new(FakeInitiator::new(&self.0)))
        }
    }
}

/// The real GSSAPI: MIT Kerberos' `libgssapi_krb5.so.2`, loaded at run time.
#[cfg(unix)]
pub mod system {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;
    use std::sync::Arc;

    type Minor = *mut u32;
    type Name = *mut c_void;
    type Ctx = *mut c_void;
    type Cred = *mut c_void;

    #[repr(C)]
    struct Buffer {
        length: usize,
        value: *mut c_void,
    }

    #[repr(C)]
    struct Oid {
        length: u32,
        elements: *mut c_void,
    }

    #[repr(C)]
    struct OidSet {
        count: usize,
        elements: *mut Oid,
    }

    #[repr(C)]
    struct KeyValue {
        key: *const c_char,
        value: *const c_char,
    }

    #[repr(C)]
    struct KeyValueSet {
        count: u32,
        elements: *const KeyValue,
    }

    const C_INITIATE: i32 = 1;
    const C_ACCEPT: i32 = 2;
    const C_INDEFINITE: u32 = 0xffff_ffff;
    const S_COMPLETE: u32 = 0;
    const S_CONTINUE_NEEDED: u32 = 1;
    const C_MUTUAL_FLAG: u32 = 2;
    const C_SEQUENCE_FLAG: u32 = 8;
    const C_INTEG_FLAG: u32 = 32;
    const C_GSS_CODE: i32 = 1;
    const C_MECH_CODE: i32 = 2;

    // 1.2.840.113554.1.2.1.4 (host-based service), 1.2.840.113554.1.2.2.1 (Kerberos principal),
    // 1.2.840.113554.1.2.2 (Kerberos 5)
    static NT_HOSTBASED: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x01, 0x04];
    static NT_KRB5_PRINCIPAL: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02, 0x01];
    static MECH_KRB5: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02];

    fn oid(b: &'static [u8]) -> Oid {
        Oid { length: b.len() as u32, elements: b.as_ptr() as *mut c_void }
    }

    type AcquireCredFrom = unsafe extern "C" fn(Minor, Name, u32, *mut OidSet, i32, *const KeyValueSet, *mut Cred, *mut *mut OidSet, *mut u32) -> u32;
    type AcceptSecContext = unsafe extern "C" fn(Minor, *mut Ctx, Cred, *mut Buffer, *mut c_void, *mut Name, *mut *mut Oid, *mut Buffer, *mut u32, *mut u32, *mut Cred) -> u32;
    type InitSecContext = unsafe extern "C" fn(Minor, Cred, *mut Ctx, Name, *mut Oid, u32, u32, *mut c_void, *mut Buffer, *mut *mut Oid, *mut Buffer, *mut u32, *mut u32) -> u32;
    type DisplayName = unsafe extern "C" fn(Minor, Name, *mut Buffer, *mut *mut Oid) -> u32;
    type ImportName = unsafe extern "C" fn(Minor, *mut Buffer, *mut Oid, *mut Name) -> u32;
    type ReleaseName = unsafe extern "C" fn(Minor, *mut Name) -> u32;
    type ReleaseBuffer = unsafe extern "C" fn(Minor, *mut Buffer) -> u32;
    type ReleaseCred = unsafe extern "C" fn(Minor, *mut Cred) -> u32;
    type DeleteSecContext = unsafe extern "C" fn(Minor, *mut Ctx, *mut Buffer) -> u32;
    type DisplayStatus = unsafe extern "C" fn(Minor, u32, i32, *mut Oid, *mut u32, *mut Buffer) -> u32;
    type Wrap = unsafe extern "C" fn(Minor, Ctx, i32, u32, *mut Buffer, *mut i32, *mut Buffer) -> u32;
    type Unwrap = unsafe extern "C" fn(Minor, Ctx, *mut Buffer, *mut Buffer, *mut i32, *mut u32) -> u32;

    /// The library's functions Hearth uses.
    struct Lib {
        acquire_cred_from: AcquireCredFrom,
        accept_sec_context: AcceptSecContext,
        init_sec_context: InitSecContext,
        display_name: DisplayName,
        import_name: ImportName,
        release_name: ReleaseName,
        release_buffer: ReleaseBuffer,
        release_cred: ReleaseCred,
        delete_sec_context: DeleteSecContext,
        display_status: DisplayStatus,
        wrap: Wrap,
        unwrap: Unwrap,
    }

    // SAFETY: function pointers into a library that stays loaded for the life of the process.
    unsafe impl Send for Lib {}
    unsafe impl Sync for Lib {}

    fn lib() -> Result<&'static Lib> {
        static LIB: std::sync::OnceLock<Result<Lib, String>> = std::sync::OnceLock::new();
        LIB.get_or_init(|| load().map_err(|e| e.to_string())).as_ref().map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn load() -> Result<Lib> {
        let mut handle = null_mut();
        for name in [c"libgssapi_krb5.so.2", c"libgssapi_krb5.so"] {
            // SAFETY: dlopen with a valid C string; the handle is never closed.
            handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !handle.is_null() {
                break;
            }
        }
        if handle.is_null() {
            bail!("libgssapi_krb5.so.2 isn't installed (Debian: libgssapi-krb5-2)");
        }
        let sym = |n: &CStr| -> Result<*mut c_void> {
            // SAFETY: dlsym on a live handle with a valid C string.
            let p = unsafe { libc::dlsym(handle, n.as_ptr()) };
            if p.is_null() { bail!("libgssapi_krb5 has no {}", n.to_string_lossy()) } else { Ok(p) }
        };
        // SAFETY: each symbol has the C signature of RFC 2744 / MIT's gssapi_ext.h given above.
        unsafe {
            Ok(Lib {
                acquire_cred_from: std::mem::transmute::<*mut c_void, AcquireCredFrom>(sym(c"gss_acquire_cred_from")?),
                accept_sec_context: std::mem::transmute::<*mut c_void, AcceptSecContext>(sym(c"gss_accept_sec_context")?),
                init_sec_context: std::mem::transmute::<*mut c_void, InitSecContext>(sym(c"gss_init_sec_context")?),
                display_name: std::mem::transmute::<*mut c_void, DisplayName>(sym(c"gss_display_name")?),
                import_name: std::mem::transmute::<*mut c_void, ImportName>(sym(c"gss_import_name")?),
                release_name: std::mem::transmute::<*mut c_void, ReleaseName>(sym(c"gss_release_name")?),
                release_buffer: std::mem::transmute::<*mut c_void, ReleaseBuffer>(sym(c"gss_release_buffer")?),
                release_cred: std::mem::transmute::<*mut c_void, ReleaseCred>(sym(c"gss_release_cred")?),
                delete_sec_context: std::mem::transmute::<*mut c_void, DeleteSecContext>(sym(c"gss_delete_sec_context")?),
                display_status: std::mem::transmute::<*mut c_void, DisplayStatus>(sym(c"gss_display_status")?),
                wrap: std::mem::transmute::<*mut c_void, Wrap>(sym(c"gss_wrap")?),
                unwrap: std::mem::transmute::<*mut c_void, Unwrap>(sym(c"gss_unwrap")?),
            })
        }
    }

    /// Whether the library can be loaded (for the log at start).
    pub fn available() -> Result<()> {
        lib().map(|_| ())
    }

    fn empty() -> Buffer {
        Buffer { length: 0, value: null_mut() }
    }

    fn take(l: &Lib, b: &mut Buffer) -> Vec<u8> {
        let v = if b.value.is_null() || b.length == 0 {
            vec![]
        } else {
            // SAFETY: the library filled `length` bytes at `value`.
            unsafe { std::slice::from_raw_parts(b.value as *const u8, b.length).to_vec() }
        };
        let mut m = 0;
        // SAFETY: a buffer the library allocated.
        unsafe { (l.release_buffer)(&mut m, b) };
        v
    }

    /// The library's words for a status.
    fn status(l: &Lib, what: &str, major: u32, minor: u32) -> anyhow::Error {
        let mut parts = Vec::new();
        for (code, kind) in [(major, C_GSS_CODE), (minor, C_MECH_CODE)] {
            if code == 0 {
                continue;
            }
            let mut ctx = 0u32;
            for _ in 0..4 {
                let (mut m, mut buf) = (0, empty());
                // SAFETY: plain out-parameters.
                let r = unsafe { (l.display_status)(&mut m, code, kind, null_mut(), &mut ctx, &mut buf) };
                if r != S_COMPLETE {
                    break;
                }
                parts.push(String::from_utf8_lossy(&take(l, &mut buf)).into_owned());
                if ctx == 0 {
                    break;
                }
            }
        }
        anyhow::anyhow!("{what}: {}", if parts.is_empty() { format!("GSSAPI error {major:#x}/{minor}") } else { parts.join("; ") })
    }

    /// Credentials from a keytab, for accepting (`client = false`) or initiating as `principal`.
    struct Creds {
        lib: &'static Lib,
        cred: Cred,
    }
    // SAFETY: MIT credentials may be used from any thread; Hearth never uses one from two at once
    // without the library's own locking (accept_sec_context takes it read-only).
    unsafe impl Send for Creds {}
    unsafe impl Sync for Creds {}

    impl Drop for Creds {
        fn drop(&mut self) {
            let mut m = 0;
            // SAFETY: a credential handle the library gave.
            unsafe { (self.lib.release_cred)(&mut m, &mut self.cred) };
        }
    }

    fn import(l: &Lib, text: &str, kind: &'static [u8]) -> Result<Name> {
        let mut t = text.as_bytes().to_vec();
        let mut buf = Buffer { length: t.len(), value: t.as_mut_ptr() as *mut c_void };
        let mut o = oid(kind);
        let (mut m, mut name) = (0, null_mut());
        // SAFETY: the buffer and OID live for the call.
        let r = unsafe { (l.import_name)(&mut m, &mut buf, &mut o, &mut name) };
        if r != S_COMPLETE {
            return Err(status(l, &format!("the name {text}"), r, m));
        }
        Ok(name)
    }

    fn creds(keytab: &Path, principal: Option<&str>) -> Result<Creds> {
        let l = lib()?;
        let kt = CString::new(keytab.to_string_lossy().as_bytes())?;
        let ccache = CString::new(format!("MEMORY:hearth-ipa-{}", std::process::id()))?;
        let (store, usage, mut name) = match principal {
            None => (vec![KeyValue { key: c"keytab".as_ptr(), value: kt.as_ptr() }], C_ACCEPT, null_mut()),
            Some(p) => {
                (vec![KeyValue { key: c"client_keytab".as_ptr(), value: kt.as_ptr() }, KeyValue { key: c"ccache".as_ptr(), value: ccache.as_ptr() }], C_INITIATE, import(l, p, &NT_KRB5_PRINCIPAL)?)
            }
        };
        let set = KeyValueSet { count: store.len() as u32, elements: store.as_ptr() };
        let (mut m, mut cred) = (0, null_mut());
        // SAFETY: the store's strings live for the call.
        let r = unsafe { (l.acquire_cred_from)(&mut m, name, C_INDEFINITE, null_mut(), usage, &set, &mut cred, null_mut(), null_mut()) };
        if !name.is_null() {
            let mut mm = 0;
            // SAFETY: a name the library made.
            unsafe { (l.release_name)(&mut mm, &mut name) };
        }
        if r != S_COMPLETE {
            return Err(status(l, &format!("the keytab {}", keytab.display()), r, m));
        }
        Ok(Creds { lib: l, cred })
    }

    /// Accepts browsers' tickets for the principals in a keytab.
    pub struct SystemAcceptor {
        keytab: PathBuf,
    }

    impl SystemAcceptor {
        /// Checks that the library loads and the keytab gives credentials.
        pub fn new(keytab: &Path) -> Result<Self> {
            creds(keytab, None)?;
            Ok(SystemAcceptor { keytab: keytab.to_path_buf() })
        }
    }

    impl Acceptor for SystemAcceptor {
        fn accept(&self, token: &[u8]) -> Result<Accepted> {
            let l = lib()?;
            // read per ticket: a keytab replaced on disk (new keys) works without a restart
            let c = creds(&self.keytab, None)?;
            let mut input = token.to_vec();
            let mut ib = Buffer { length: input.len(), value: input.as_mut_ptr() as *mut c_void };
            let (mut m, mut ctx, mut src, mut out) = (0, null_mut(), null_mut(), empty());
            let (mut flags, mut time) = (0u32, 0u32);
            // SAFETY: input lives for the call; out-parameters are released below.
            let r = unsafe { (l.accept_sec_context)(&mut m, &mut ctx, c.cred, &mut ib, null_mut(), &mut src, null_mut(), &mut out, &mut flags, &mut time, null_mut()) };
            let output = take(l, &mut out);
            if !ctx.is_null() {
                let mut mm = 0;
                // SAFETY: a context the library made.
                unsafe { (l.delete_sec_context)(&mut mm, &mut ctx, null_mut()) };
            }
            if r != S_COMPLETE {
                if !src.is_null() {
                    let mut mm = 0;
                    // SAFETY: a name the library made.
                    unsafe { (l.release_name)(&mut mm, &mut src) };
                }
                if r == S_CONTINUE_NEEDED {
                    bail!("the browser started a negotiation of several steps (NTLM?); only Kerberos works");
                }
                return Err(status(l, "the ticket", r, m));
            }
            let (mut mm, mut nb) = (0, empty());
            // SAFETY: src is the name the context gave.
            let r = unsafe { (l.display_name)(&mut mm, src, &mut nb, null_mut()) };
            let principal = String::from_utf8_lossy(&take(l, &mut nb)).into_owned();
            let mut m3 = 0;
            // SAFETY: as above.
            unsafe { (l.release_name)(&mut m3, &mut src) };
            if r != S_COMPLETE {
                return Err(status(l, "the ticket's name", r, mm));
            }
            Ok(Accepted { principal, output: (!output.is_empty()).then_some(output) })
        }
    }

    /// Hearth's own Kerberos binds to the directory, as the keytab's principal.
    pub struct SystemInitiators {
        pub keytab: PathBuf,
        pub principal: String,
    }

    struct SystemInitiator {
        lib: &'static Lib,
        creds: Arc<Creds>,
        target: Name,
        ctx: Ctx,
    }
    // SAFETY: used by one thread at a time (one bind).
    unsafe impl Send for SystemInitiator {}

    impl Drop for SystemInitiator {
        fn drop(&mut self) {
            let mut m = 0;
            // SAFETY: handles the library made (null ones are ignored).
            unsafe {
                if !self.ctx.is_null() {
                    (self.lib.delete_sec_context)(&mut m, &mut self.ctx, null_mut());
                }
                (self.lib.release_name)(&mut m, &mut self.target);
            }
        }
    }

    impl Initiators for SystemInitiators {
        fn new_initiator(&self, target_host: &str) -> Result<Box<dyn Initiator>> {
            let l = lib()?;
            let creds = Arc::new(creds(&self.keytab, Some(&self.principal))?);
            let target = import(l, &format!("ldap@{target_host}"), &NT_HOSTBASED)?;
            Ok(Box::new(SystemInitiator { lib: l, creds, target, ctx: null_mut() }))
        }
    }

    impl Initiator for SystemInitiator {
        fn step(&mut self, input: Option<&[u8]>) -> Result<(Vec<u8>, bool)> {
            let l = self.lib;
            let mut data = input.map(<[u8]>::to_vec).unwrap_or_default();
            let mut ib = Buffer { length: data.len(), value: if data.is_empty() { null_mut() } else { data.as_mut_ptr() as *mut c_void } };
            let mut mech = oid(&MECH_KRB5);
            let (mut m, mut out) = (0, empty());
            let (mut flags, mut time) = (0u32, 0u32);
            // SAFETY: input and mech live for the call; out is released by take().
            let r = unsafe {
                (l.init_sec_context)(
                    &mut m,
                    self.creds.cred,
                    &mut self.ctx,
                    self.target,
                    &mut mech,
                    C_MUTUAL_FLAG | C_SEQUENCE_FLAG | C_INTEG_FLAG,
                    0,
                    null_mut(),
                    if input.is_some() { &mut ib } else { null_mut() },
                    null_mut(),
                    &mut out,
                    &mut flags,
                    &mut time,
                )
            };
            let token = take(l, &mut out);
            match r {
                S_COMPLETE => Ok((token, true)),
                S_CONTINUE_NEEDED => Ok((token, false)),
                _ => Err(status(l, "Hearth's Kerberos login to the directory", r, m)),
            }
        }

        fn wrap(&mut self, data: &[u8]) -> Result<Vec<u8>> {
            let l = self.lib;
            let mut d = data.to_vec();
            let mut ib = Buffer { length: d.len(), value: d.as_mut_ptr() as *mut c_void };
            let (mut m, mut out, mut conf) = (0, empty(), 0);
            // SAFETY: as in step().
            let r = unsafe { (l.wrap)(&mut m, self.ctx, 0, 0, &mut ib, &mut conf, &mut out) };
            let v = take(l, &mut out);
            if r != S_COMPLETE {
                return Err(status(l, "gss_wrap", r, m));
            }
            Ok(v)
        }

        fn unwrap(&mut self, data: &[u8]) -> Result<Vec<u8>> {
            let l = self.lib;
            let mut d = data.to_vec();
            let mut ib = Buffer { length: d.len(), value: d.as_mut_ptr() as *mut c_void };
            let (mut m, mut out, mut conf, mut qop) = (0, empty(), 0, 0u32);
            // SAFETY: as in step().
            let r = unsafe { (l.unwrap)(&mut m, self.ctx, &mut ib, &mut out, &mut conf, &mut qop) };
            let v = take(l, &mut out);
            if r != S_COMPLETE {
                return Err(status(l, "gss_unwrap", r, m));
            }
            Ok(v)
        }
    }

    /// An initiator from an existing credential cache (the logged-in person's ticket): only for
    /// the manual test against the real FreeIPA below.
    #[cfg(test)]
    fn initiator_from_ccache(ccache: &str, principal: &str, host: &str) -> Result<Box<dyn Initiator>> {
        let l = lib()?;
        let cc = CString::new(ccache)?;
        let store = [KeyValue { key: c"ccache".as_ptr(), value: cc.as_ptr() }];
        let set = KeyValueSet { count: 1, elements: store.as_ptr() };
        let mut name = import(l, principal, &NT_KRB5_PRINCIPAL)?;
        let (mut m, mut cred) = (0, null_mut());
        // SAFETY: as in creds().
        let r = unsafe { (l.acquire_cred_from)(&mut m, name, C_INDEFINITE, null_mut(), C_INITIATE, &set, &mut cred, null_mut(), null_mut()) };
        let mut mm = 0;
        // SAFETY: a name the library made.
        unsafe { (l.release_name)(&mut mm, &mut name) };
        if r != S_COMPLETE {
            return Err(status(l, "the credential cache", r, m));
        }
        let target = import(l, &format!("ldap@{host}"), &NT_HOSTBASED)?;
        Ok(Box::new(SystemInitiator { lib: l, creds: Arc::new(Creds { lib: l, cred }), target, ctx: null_mut() }))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// By hand, on a computer of the domain with a ticket (`kinit`): Hearth's SASL GSSAPI
        /// bind against the real FreeIPA, which then shows the person's groups. Only reads.
        ///   HEARTH_TEST_KRB_PRINCIPAL=romano@HOME.LAN HEARTH_TEST_KRB_CCACHE=KEYRING:persistent:$(id -u) \
        ///   HEARTH_TEST_IPA=ipa.home.lan cargo test --lib real_kerberos_bind -- --ignored --nocapture
        #[test]
        #[ignore]
        fn real_kerberos_bind() {
            let (p, cc, host) = (std::env::var("HEARTH_TEST_KRB_PRINCIPAL").unwrap(), std::env::var("HEARTH_TEST_KRB_CCACHE").unwrap(), std::env::var("HEARTH_TEST_IPA").unwrap());
            let mut init = initiator_from_ccache(&cc, &p, &host).unwrap();
            let url = crate::ipa::ldap::parse_url(&format!("ldaps://{host}")).unwrap();
            let tls = crate::ipa::ldap::tls_config(Some(Path::new("/etc/ipa/ca.crt"))).unwrap();
            let mut c = crate::ipa::ldap::Conn::open(&url, Some(&tls)).unwrap();
            c.gssapi_bind(init.as_mut()).unwrap();
            let base = host.split_once('.').unwrap().1.split('.').map(|d| format!("dc={d}")).collect::<Vec<_>>().join(",");
            let uid = p.split('@').next().unwrap();
            let e = c.search_eq(&format!("cn=users,cn=accounts,{base}"), "uid", uid, &["memberOf"]).unwrap();
            println!("{:?}", e[0].get("memberof"));
            assert!(!e[0].get("memberof").is_empty(), "a Kerberos bind sees the groups");
        }

        /// Without a keytab the real acceptor says why (or that the library is missing), and
        /// doesn't crash.
        #[test]
        fn missing_keytab_is_an_error() {
            let e = SystemAcceptor::new(Path::new("/nonexistent/hearth.keytab"));
            assert!(e.is_err());
        }
    }
}
