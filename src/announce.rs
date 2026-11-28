//! Hearth announces itself on the network (mDNS `_hearth._tcp`), so apps like Home Assistant's
//! integration find it without an address. TXT records: the server's stable id, version, the
//! HTTPS port when there is one, and the API version. Bridges keep using UDP discovery (9332).

use std::collections::HashMap;

use crate::settings::Settings;

pub const MDNS_TYPE: &str = "_hearth._tcp.local.";
/// Bumped when the API changes in a way apps must know about.
pub const API_VERSION: &str = "1";

/// This server's stable id (made once, kept in the settings database).
pub fn server_id(settings: &Settings) -> String {
    if let Some(id) = settings.kv("server_id").filter(|v| !v.is_empty()) {
        return id;
    }
    let id = crate::auth::random_token()[..16].to_string();
    let _ = settings.set_kv("server_id", &id);
    id
}

/// The TXT records of the announcement.
pub fn txt(id: &str, https_port: Option<u16>) -> HashMap<String, String> {
    let mut t = HashMap::new();
    t.insert("id".into(), id.to_string());
    t.insert("version".into(), env!("CARGO_PKG_VERSION").to_string());
    t.insert("api".into(), API_VERSION.to_string());
    if let Some(p) = https_port {
        t.insert("https_port".into(), p.to_string());
    }
    t
}

/// Announce the server (`name`, HTTP on `port`) on the network until the process ends.
pub fn start(settings: &Settings, name: &str, port: u16, https_port: Option<u16>) {
    let Some(d) = crate::snapcast::mdns() else { return };
    let host = hearth_core::hostname("hearth");
    let host = host.split('.').next().unwrap_or("hearth").to_string();
    let id = server_id(settings);
    match mdns_sd::ServiceInfo::new(MDNS_TYPE, name, &format!("{host}.local."), "", port, txt(&id, https_port)).map(|i| i.enable_addr_auto()) {
        Ok(info) => {
            let full = info.get_fullname().to_string();
            match d.register(info) {
                Ok(()) => tracing::info!("announced on the network as {full}"),
                Err(e) => tracing::warn!("mDNS announcement failed: {e}"),
            }
        }
        Err(e) => tracing::warn!("mDNS announcement failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_records() {
        let t = txt("abc123", Some(9443));
        assert_eq!(t["id"], "abc123");
        assert_eq!(t["api"], API_VERSION);
        assert_eq!(t["https_port"], "9443");
        assert!(!t["version"].is_empty());
        assert!(!txt("x", None).contains_key("https_port"));
    }

    #[test]
    fn id_is_kept() {
        let s = Settings::open(std::path::Path::new(":memory:")).unwrap();
        let a = server_id(&s);
        assert_eq!(a.len(), 16);
        assert_eq!(server_id(&s), a);
    }
}
