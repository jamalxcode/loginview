//! Who made a program, according to its signature. A name only counts when the certificate chains to Apple.
use crate::shell;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trust { Apple, AppStore, Identified, SelfSigned, Unsigned, Missing, Unreadable }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Maker {
    pub trust: Trust,
    pub name: String,
    pub team: Option<String>,
}

impl Maker {
    pub fn verified(&self) -> bool { matches!(self.trust, Trust::Apple | Trust::AppStore | Trust::Identified) }
    /// What to compare over time. None when it couldn't be read just now.
    pub fn key(&self) -> Option<String> {
        if matches!(self.trust, Trust::Missing | Trust::Unreadable) { return None; }
        Some(self.team.clone().unwrap_or_else(|| self.name.clone()))
    }
}

type Cache = HashMap<String, (Option<SystemTime>, Maker)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

pub fn of(path: &str) -> Maker {
    let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((s, m)) = CACHE.lock().unwrap().get(path) {
        if *s == stamp { return m.clone(); }
    }
    let m = read(path);
    CACHE.lock().unwrap().insert(path.into(), (stamp, m.clone()));
    m
}

/// Both signed by the same verified team.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (of(a), of(b));
    a.verified() && b.verified() && a.team.is_some() && a.team == b.team
}

fn read(path: &str) -> Maker {
    let plain = |trust, name: &str| Maker { trust, name: name.into(), team: None };
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return plain(Trust::Missing, "File is missing"),
        Err(_) => return plain(Trust::Unreadable, "Can’t be read without an administrator"),
    };
    if meta.is_file() && std::fs::File::open(path).is_err() {
        return plain(Trust::Unreadable, "Can’t be read without an administrator");
    }
    let limit = Duration::from_secs(20);
    let d = shell::run("/usr/bin/codesign", &["-d", "--verbose=2", path], limit).err;
    let meets = |r: &str| shell::run("/usr/bin/codesign", &["--verify", "--ignore-resources", &format!("-R={r}"), path], limit).ok;
    if !d.lines().any(|l| l.starts_with("Authority=")) { return parse(&d, false, false); }
    let chain = meets("anchor apple generic");
    parse(&d, chain, chain && meets("anchor apple"))
}

/// Reads what `codesign -d` printed. `chain` is whether the certificate leads to Apple, and `apple` whether it is Apple's own.
pub(crate) fn parse(d: &str, chain: bool, apple: bool) -> Maker {
    let plain = |trust, name: &str| Maker { trust, name: name.into(), team: None };
    let field = |k: &str| d.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
    let Some(leaf) = field("Authority=") else { return plain(Trust::Unsigned, "Unknown") };
    let team = field("TeamIdentifier=").filter(|t| t != "not set");
    if !chain { return plain(Trust::SelfSigned, &format!("Self-signed as “{leaf}”")); }
    if apple { return plain(Trust::Apple, "Apple"); }
    if leaf == "Apple Mac OS Application Signing" {
        // Only Apple can put its own identifiers in the App Store, as it does for Pages or Xcode.
        let own = field("Identifier=").is_some_and(|i| i.starts_with("com.apple."));
        return Maker { trust: Trust::AppStore, name: if own { "Apple" } else { "App Store developer" }.into(), team };
    }
    let name = leaf.strip_prefix("Developer ID Application: ").unwrap_or(&leaf);
    let name = name.rsplit_once(" (").map_or(name, |n| n.0).to_string();
    Maker { trust: Trust::Identified, name, team }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn knows_apples_own_app_store_apps() {
        let d = |id: &str| format!("Identifier={id}\nAuthority=Apple Mac OS Application Signing\nTeamIdentifier=ABCDE12345\n");
        assert_eq!(parse(&d("com.apple.Pages"), true, false).name, "Apple");
        assert_eq!(parse(&d("com.other.app"), true, false).name, "App Store developer");
        assert_eq!(parse(&d("com.apple.Pages"), false, false).trust, Trust::SelfSigned);
    }
    #[test]
    fn tells_apple_unsigned_and_missing_apart() {
        assert_eq!(read("/bin/ls").trust, Trust::Apple);
        assert_eq!(read("/nope").trust, Trust::Missing);
        assert_eq!(read(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).trust, Trust::Unsigned);
    }
}
