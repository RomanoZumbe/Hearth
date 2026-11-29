//! Hearth's version (release plan, phase 1): one SemVer for the server, the bridge, the web
//! app, the Android app and the Home Assistant integration, from the workspace `Cargo.toml`.
//!
//! * A release build (`HEARTH_RELEASE=1` when building) is the plain version: `0.9.0`.
//! * Any other build is a development build: `0.9.0-dev+<id>`, where the id is the build id the
//!   build scripts pass (`HEARTH_BUILD`, see `tools/build_id.sh`: the commit, plus a time stamp
//!   when there were uncommitted changes) or else the commit the source was built from.
//!
//! Bridge updates compare versions by SemVer precedence ([`offer_update`]).

use std::cmp::Ordering;
use std::sync::OnceLock;

/// The version in `Cargo.toml` (`[workspace.package] version`).
pub const BASE: &str = env!("CARGO_PKG_VERSION");

/// This build's version string (see the module docs).
pub fn full() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| stamp(BASE, is_release(), option_env!("HEARTH_BUILD"), option_env!("HEARTH_GIT")))
}

/// Whether this is a release build.
pub fn is_release() -> bool {
    option_env!("HEARTH_RELEASE") == Some("1")
}

/// The version string for a base version: plain for releases, else `-dev` with the build id
/// (or the git commit) as SemVer build metadata.
pub fn stamp(base: &str, release: bool, build: Option<&str>, git: Option<&str>) -> String {
    if release {
        return base.to_string();
    }
    let id: String = build
        .filter(|b| !b.trim().is_empty())
        .or(git.filter(|g| !g.trim().is_empty()))
        .unwrap_or("")
        .trim()
        // build metadata allows only [0-9A-Za-z-] in dot-separated parts
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '-' })
        .collect();
    if id.is_empty() { format!("{base}-dev") } else { format!("{base}-dev+{id}") }
}

/// A parsed SemVer version (`1.2.3`, `1.2.3-dev`, `1.2.3-rc.1+abc`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release identifiers ("dev", "rc", "1"); empty for a release.
    pub pre: Vec<String>,
    /// Build metadata (ignored for precedence).
    pub build: String,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix('v').unwrap_or(s);
        let (rest, build) = match s.split_once('+') {
            Some((r, b)) => (r, b.to_string()),
            None => (s, String::new()),
        };
        let (core, pre) = match rest.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(str::to_string).collect::<Vec<_>>()),
            None => (rest, Vec::new()),
        };
        if pre.iter().any(|p| p.is_empty()) {
            return None;
        }
        let mut n = core.split('.');
        let major = n.next()?.parse().ok()?;
        let minor = n.next()?.parse().ok()?;
        let patch = n.next()?.parse().ok()?;
        if n.next().is_some() {
            return None;
        }
        Some(Version { major, minor, patch, pre, build })
    }

    /// SemVer precedence (build metadata ignored).
    pub fn precedence(&self, other: &Version) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater, // 1.0.0 > 1.0.0-dev
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                    let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less, // numeric < alphanumeric
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => a.cmp(b),
                    };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        })
    }
}

/// Whether a bridge running `running` should be offered the build `available`: when that is
/// newer by SemVer, or the same version but another build (development builds of the same
/// version differ only in their build id). Versions that don't parse: whenever they differ.
pub fn offer_update(available: &str, running: &str) -> bool {
    match (Version::parse(available), Version::parse(running)) {
        (Some(a), Some(r)) => match a.precedence(&r) {
            Ordering::Greater => true,
            Ordering::Equal => a.build != r.build,
            Ordering::Less => false,
        },
        _ => available.trim() != running.trim(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps() {
        assert_eq!(stamp("0.9.0", true, Some("abc"), Some("def")), "0.9.0");
        assert_eq!(stamp("0.9.0", false, Some("abc1234.d20261129"), Some("def")), "0.9.0-dev+abc1234.d20261129");
        assert_eq!(stamp("0.9.0", false, None, Some("def5678")), "0.9.0-dev+def5678");
        assert_eq!(stamp("0.9.0", false, Some(" "), Some("")), "0.9.0-dev");
        assert_eq!(stamp("0.9.0", false, Some("a/b c"), None), "0.9.0-dev+a-b-c");
        assert!(Version::parse(full()).is_some(), "{}", full());
    }

    #[test]
    fn parses() {
        let v = Version::parse("v1.2.3-rc.1+abc.5").unwrap();
        assert_eq!((v.major, v.minor, v.patch), (1, 2, 3));
        assert_eq!(v.pre, vec!["rc", "1"]);
        assert_eq!(v.build, "abc.5");
        assert!(Version::parse("1.2").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
        assert!(Version::parse("1.2.x").is_none());
        assert!(Version::parse("1.2.3-").is_none());
    }

    #[test]
    fn precedence_follows_semver() {
        // the example from semver.org, in order
        let order = ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0", "1.0.1", "1.1.0", "2.0.0"];
        for w in order.windows(2) {
            let (a, b) = (Version::parse(w[0]).unwrap(), Version::parse(w[1]).unwrap());
            assert_eq!(a.precedence(&b), Ordering::Less, "{} < {}", w[0], w[1]);
            assert_eq!(b.precedence(&a), Ordering::Greater);
        }
        assert_eq!(Version::parse("1.0.0+a").unwrap().precedence(&Version::parse("1.0.0+b").unwrap()), Ordering::Equal);
    }

    #[test]
    fn update_offers() {
        assert!(offer_update("0.9.0", "0.1.0+abc"), "older bridges get newer builds");
        assert!(offer_update("0.9.0", "0.9.0-dev+abc"), "a release over a dev build of it");
        assert!(!offer_update("0.9.0-dev+abc", "0.9.0"), "not a dev build over its release");
        assert!(!offer_update("0.9.0", "0.10.0"), "never older");
        assert!(offer_update("0.9.0-dev+new", "0.9.0-dev+old"), "dev builds of one version: another build");
        assert!(!offer_update("0.9.0-dev+same", "0.9.0-dev+same"));
        assert!(!offer_update("0.9.0", "0.9.0"));
        assert!(offer_update("weird", "other"), "unparsable: when different");
        assert!(!offer_update("weird", "weird"));
    }
}
