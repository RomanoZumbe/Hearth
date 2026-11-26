//! HTTPS next to plain HTTP (`https_listen`). Browsers treat only https pages (and localhost)
//! as secure contexts, which unlock the precise audio engine (AudioWorklet), the microphone
//! and Web Locks for the web app's "This Browser" speaker. Plain HTTP stays: network speakers
//! (Sonos, Cast, MPD) fetch their streams over it and can't check certificates.
//!
//! Certificates: `tls_cert` + `tls_key` (PEM files, e.g. made with mkcert, whose local CA
//! browsers then trust), or a self-signed certificate that Hearth creates next to its
//! database (`tls/`), valid for this host's names and LAN address. Browsers warn about a
//! self-signed certificate once; after confirming, the page is a secure context.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};

/// Validity of generated certificates; Apple platforms refuse server certificates valid
/// longer than 825 days.
const SELF_SIGNED_DAYS: i64 = 800;
/// Generated certificates are renewed when they expire within this many days.
const RENEW_DAYS: i64 = 30;

/// Where the TLS certificate came from (for the log and the status API).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Files,
    SelfSigned { dir: PathBuf, names: Vec<String> },
}

/// The rustls server config for the configured or generated certificate.
pub fn server_config(cert: Option<&Path>, key: Option<&Path>, data_dir: &Path) -> Result<(Arc<rustls::ServerConfig>, Source)> {
    let (cert_path, key_path, source) = match (cert, key) {
        (Some(c), Some(k)) => (c.to_path_buf(), k.to_path_buf(), Source::Files),
        (None, None) => {
            let dir = data_dir.join("tls");
            let names = host_names();
            ensure_self_signed(&dir, &names)?;
            (dir.join("cert.pem"), dir.join("key.pem"), Source::SelfSigned { dir, names })
        }
        _ => anyhow::bail!("set both tls_cert and tls_key, or neither (then Hearth makes a self-signed certificate)"),
    };
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(&cert_path)
        .with_context(|| format!("reading {}", cert_path.display()))?
        .collect::<Result<_, _>>()
        .with_context(|| format!("parsing {}", cert_path.display()))?;
    if certs.is_empty() {
        anyhow::bail!("no certificate in {}", cert_path.display());
    }
    let key = PrivateKeyDer::from_pem_file(&key_path).with_context(|| format!("reading the key {}", key_path.display()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| anyhow!("certificate and key don't fit together: {e}"))?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((Arc::new(cfg), source))
}

/// Names a browser may use for this host: hostname, hostname.local, localhost, the LAN
/// address (the one the default route uses; no packet is sent) and loopback.
pub fn host_names() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(h) = std::fs::read_to_string("/proc/sys/kernel/hostname").or_else(|_| std::env::var("HOSTNAME")) {
        let h = h.trim().to_ascii_lowercase();
        if !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
            v.push(h.clone());
            if !h.contains('.') {
                v.push(format!("{h}.local"));
            }
        }
    }
    v.push("localhost".into());
    if let Some(ip) = lan_ip() {
        v.push(ip.to_string());
    }
    v.push("127.0.0.1".into());
    v.push("::1".into());
    v.dedup();
    v
}

fn lan_ip() -> Option<IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?; // TEST-NET address: only picks the route, sends nothing
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// Create (or renew) the self-signed certificate in `dir` unless the existing one still covers
/// `names` and has more than `RENEW_DAYS` left. `dir/info` records the expiry and names.
pub fn ensure_self_signed(dir: &Path, names: &[String]) -> Result<bool> {
    let info_path = dir.join("info");
    let today = chrono::Utc::now().date_naive();
    if let (Ok(info), true, true) = (std::fs::read_to_string(&info_path), dir.join("cert.pem").exists(), dir.join("key.pem").exists()) {
        let mut lines = info.lines();
        let expires = lines.next().and_then(|l| chrono::NaiveDate::parse_from_str(l.trim(), "%Y-%m-%d").ok());
        let have: Vec<&str> = lines.map(str::trim).filter(|l| !l.is_empty()).collect();
        let covered = names.iter().all(|n| have.contains(&n.as_str()));
        if covered && expires.is_some_and(|e| (e - today).num_days() > RENEW_DAYS) {
            return Ok(false);
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut params = rcgen::CertificateParams::new(names.to_vec())?;
    let host = names.first().cloned().unwrap_or_else(|| "localhost".into());
    params.distinguished_name.push(rcgen::DnType::CommonName, format!("Hearth on {host}"));
    params.distinguished_name.push(rcgen::DnType::OrganizationName, "Hearth (self-signed)");
    let start = today - chrono::Duration::days(1);
    let end = today + chrono::Duration::days(SELF_SIGNED_DAYS);
    use chrono::Datelike;
    params.not_before = rcgen::date_time_ymd(start.year(), start.month() as u8, start.day() as u8);
    params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);
    params.is_ca = rcgen::IsCa::NoCa;
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let key = rcgen::KeyPair::generate()?;
    let cert = params.self_signed(&key)?;
    write_private(&dir.join("key.pem"), key.serialize_pem().as_bytes())?;
    std::fs::write(dir.join("cert.pem"), cert.pem())?;
    std::fs::write(&info_path, format!("{}\n{}\n", end.format("%Y-%m-%d"), names.join("\n")))?;
    tracing::info!("created a self-signed TLS certificate for {} (valid until {end}) in {}", names.join(", "), dir.display());
    Ok(true)
}

/// Write a file only the owner can read (the private key).
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).with_context(|| format!("writing {}", path.display()))?;
    f.write_all(data)?;
    Ok(())
}

/// Serve `app` over TLS on `listen` until the process ends. WebSockets work (HTTP/1.1
/// upgrades); a failed handshake only affects that connection.
pub async fn serve(listen: &str, app: axum::Router, cfg: Arc<rustls::ServerConfig>) -> Result<()> {
    use hyper_util::rt::TokioIo;
    let listener = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("binding {listen}"))?;
    let acceptor = tokio_rustls::TlsAcceptor::from(cfg);
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!("https accept: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            }
        };
        let acceptor = acceptor.clone();
        let app = app.clone();
        tokio::spawn(async move {
            let tls = match tokio::time::timeout(std::time::Duration::from_secs(10), acceptor.accept(tcp)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    // Browsers that don't trust the certificate yet hang up here; that's normal.
                    tracing::debug!("TLS handshake with {peer} failed: {e}");
                    return;
                }
                Err(_) => return,
            };
            // who is connecting (guests and the PIN only from the home network; see crate::auth)
            let app = app.layer(axum::Extension(axum::extract::ConnectInfo(peer)));
            let svc = hyper_util::service::TowerToHyperService::new(app);
            if let Err(e) = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), svc).with_upgrades().await {
                tracing::debug!("https connection from {peer}: {e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_signed_is_made_once_and_renewed_for_new_names() {
        let dir = std::env::temp_dir().join(format!("hearth-tls-test-{}", std::process::id()));
        let names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
        assert!(ensure_self_signed(&dir, &names).unwrap(), "created");
        assert!(!ensure_self_signed(&dir, &names).unwrap(), "reused");
        let mut more = names.clone();
        more.push("hearth.local".into());
        assert!(ensure_self_signed(&dir, &more).unwrap(), "new name → new certificate");
        let info = std::fs::read_to_string(dir.join("info")).unwrap();
        assert!(info.contains("hearth.local"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("key.pem")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // the files load as a server config
        let certs: Vec<CertificateDer> = CertificateDer::pem_file_iter(dir.join("cert.pem")).unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(certs.len(), 1);
        let (cfg, src) = server_config(Some(&dir.join("cert.pem")), Some(&dir.join("key.pem")), &dir).unwrap();
        assert_eq!(src, Source::Files);
        assert_eq!(cfg.alpn_protocols, vec![b"http/1.1".to_vec()]);
        assert!(server_config(Some(&dir.join("cert.pem")), None, &dir).is_err(), "cert without key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_names_cover_localhost() {
        let n = host_names();
        assert!(n.contains(&"localhost".to_string()) && n.contains(&"127.0.0.1".to_string()));
    }
}
