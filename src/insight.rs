//! What this Mac can tell about one program, without going online on its own.
use crate::maker::{self, Maker, Trust};
use crate::shell::run;
use crate::{actions, grouping};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(25);

/// The program being looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subject {
    /// The app bundle, or the program file.
    pub path: String,
    pub label: Option<String>,
    pub plist: Option<String>,
    pub pids: Vec<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seal { Apple, AppStore, Notarized, NotNotarized, SelfSigned, Unsigned, FilesChanged, Broken, Revoked, Missing, #[default] Unreadable }

#[derive(Clone, Debug, PartialEq)]
pub enum Access { Granted(Vec<String>), Locked }

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub name: String,
    /// Where that app is now, or None when it isn't installed.
    pub installed: Option<String>,
    pub about: String,
    /// Named by a catalog, rather than guessed from the start of its identifier.
    pub sure: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub seal: Seal,
    pub version: Option<String>,
    pub bundle_id: Option<String>,
    /// How it got here, and when, in seconds since 1970.
    pub origin: Option<(String, Option<i64>)>,
    pub file_date: Option<i64>,
    pub access: Access,
    pub could_ask: Vec<&'static str>,
    pub servers: Vec<IpAddr>,
    pub owner: Option<Owner>,
    pub about: Option<About>,
}

pub fn look(s: &Subject, home: &str) -> Local {
    let info = plist::Value::from_file(format!("{}/Contents/Info.plist", s.path)).ok().and_then(|v| v.into_dictionary()).unwrap_or_default();
    let text = |k: &str| info.get(k).and_then(|v| v.as_string()).map(str::to_string);
    let bundle_id = text("CFBundleIdentifier");
    let catalog = catalog::saved(home);
    let is_app = s.path.ends_with(".app");
    let owner = if is_app { None } else { s.label.as_deref().or(s.path.rsplit('/').next()).and_then(|l| owner_of(l, &s.path, home, catalog.as_deref())) };
    let about = catalog.as_deref().filter(|_| is_app).and_then(|c| c.app(&s.path, bundle_id.as_deref())).map(|e| About { text: e.desc.clone(), site: e.home.clone() });
    let seal = seal(&s.path);
    remember(&s.path, seal, bundle_id.clone());
    Local {
        seal,
        version: text("CFBundleShortVersionString"),
        origin: origin(&s.path, home),
        file_date: std::fs::metadata(&s.path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64),
        access: access(&s.path, bundle_id.as_deref(), home),
        could_ask: ASKS.iter().filter(|(k, _)| info.contains_key(k)).map(|a| a.1).collect(),
        servers: servers(&s.pids),
        bundle_id, owner, about,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct About { pub text: String, pub site: String }

/// Just enough to give a verdict for every row in a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quick { pub seal: Seal, pub bundle_id: Option<String>, pub scan: Option<Scan> }
static QUICK: std::sync::Mutex<BTreeMap<String, (u64, Quick)>> = std::sync::Mutex::new(BTreeMap::new());
fn remember(path: &str, seal: Seal, bundle_id: Option<String>) -> Quick {
    let c = saved(path);
    let q = Quick { seal: c.as_ref().and_then(|c| c.admin.as_ref()).map_or(seal, |a| a.seal), bundle_id, scan: c.and_then(|c| c.scan) };
    QUICK.lock().unwrap().insert(path.to_string(), (stamp(path), q.clone()));
    q
}
/// The answers from last time, so a list doesn't start out empty. `quick` still checks each of them again.
pub fn remembered() -> BTreeMap<String, Quick> {
    let all: BTreeMap<String, (u64, Quick)> = std::fs::read(folder(&home()).join("checked.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.into_iter().filter(|(p, (s, _))| *s == stamp(p)).map(|(p, (_, q))| (p, q)).collect()
}
pub fn remember_all() {
    if let Ok(b) = serde_json::to_vec(&*QUICK.lock().unwrap()) { let _ = write(&home(), "checked.json", &b); }
}

/// How much an app is used, as far as macOS knows. Times are seconds since 1970.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub opened: Option<i64>,
    pub added: Option<i64>,
    pub size: Option<u64>,
    /// When the app last wrote its own settings or caches. Only for apps whose files can all be seen.
    pub traced: Option<i64>,
}
/// Most apps write something each time they open, so their newest file is the next best thing to a date from macOS.
fn trace(app: &str, home: &str) -> Option<i64> {
    let v = plist::Value::from_file(format!("{app}/Contents/Info.plist")).ok()?;
    let id = v.as_dictionary()?.get("CFBundleIdentifier")?.as_string()?.to_string();
    // A sandboxed app keeps its files in a container that macOS doesn't let others look into, so its silence means nothing.
    if Path::new(&format!("{home}/Library/Containers/{id}")).exists() { return None; }
    ["Preferences/{}.plist", "Saved Application State/{}.savedState", "HTTPStorages/{}", "Caches/{}", "Application Support/{}", "WebKit/{}"].iter()
        .filter_map(|p| std::fs::metadata(format!("{home}/Library/{}", p.replace("{}", &id))).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64).max()
}
pub fn usage(path: &str) -> Usage {
    // Spotlight keeps these dates. Reading them opens no files and raises no prompts.
    let r = run("/usr/bin/mdls", &["-raw", "-name", "kMDItemLastUsedDate", "-name", "kMDItemDateAdded", path], LIMIT);
    let mut dates = r.out.split('\0').map(utc);
    let (opened, added) = (dates.next().flatten(), dates.next().flatten());
    // Measuring a big app reads thousands of entries, so once a day is enough unless it changes.
    static SIZES: std::sync::Mutex<BTreeMap<String, (u64, std::time::Instant, Option<u64>)>> = std::sync::Mutex::new(BTreeMap::new());
    let known = SIZES.lock().unwrap().get(path).filter(|s| s.0 == stamp(path) && s.1.elapsed() < Duration::from_secs(86_400)).map(|s| s.2);
    let size = known.unwrap_or_else(|| run("/usr/bin/du", &["-sk", path], LIMIT).out.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()).map(|k| k * 1024));
    SIZES.lock().unwrap().insert(path.to_string(), (stamp(path), std::time::Instant::now(), size));
    Usage { opened: opened.filter(|_| path.ends_with(".app")), added, size, traced: if path.ends_with(".app") { trace(path, &home()) } else { None } }
}
/// Reads "2026-12-25 03:57:18 +0000".
fn utc(t: &str) -> Option<i64> {
    let n: Vec<i64> = t.trim().strip_suffix(" +0000")?.split(['-', ' ', ':']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, m, d, h, min, s] = n[..] else { return None };
    // Days since 1970, counting years from March so that a leap day comes last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + s)
}

/// Checks a program once, and again only after its file changed.
pub fn quick(path: &str) -> Quick {
    if let Some((s, q)) = QUICK.lock().unwrap().get(path) && *s == stamp(path) { return q.clone(); }
    let id = plist::Value::from_file(format!("{path}/Contents/Info.plist")).ok().and_then(|v| v.as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(str::to_string));
    remember(path, seal(path), id)
}

// MARK: Apple's check

pub fn seal(path: &str) -> Seal {
    match maker::of(path).trust {
        Trust::Missing => return Seal::Missing,
        Trust::Unreadable => return saved(path).and_then(|c| c.admin).map_or(Seal::Unreadable, |a| a.seal),
        Trust::Unsigned => return Seal::Unsigned,
        Trust::SelfSigned => return Seal::SelfSigned,
        t => {
            let verify = |more: &[&str]| run("/usr/bin/codesign", &[&["--verify", "--strict"], more, &[path]].concat(), LIMIT);
            let mut r = verify(&[]);
            // Finder tags on a folder fail the strict check, though every file still matches what the maker signed.
            let tagged = !r.ok && r.err.contains("detritus");
            if tagged { r = run("/usr/bin/codesign", &["--verify", path], LIMIT); }
            if r.err.contains("CERT_REVOKED") { return Seal::Revoked; }
            if !r.ok && !r.err.is_empty() {
                // Some apps add files to themselves. That's untidy, but a changed program is worse.
                return if verify(&["--ignore-resources"]).ok { Seal::FilesChanged } else { Seal::Broken };
            }
            if t == Trust::Apple { return Seal::Apple; }
            if path.ends_with(".app") && run("/usr/sbin/spctl", &["--assess", "--type", "execute", "-vv", path], LIMIT).err.contains("REVOKED") { return Seal::Revoked; }
            if t == Trust::AppStore { return Seal::AppStore; }
            if (if tagged { run("/usr/bin/codesign", &["--verify", "-R=notarized", path], LIMIT) } else { verify(&["-R=notarized"]) }).ok { Seal::Notarized } else { Seal::NotNotarized }
        }
    }
}

// MARK: Where it came from

/// macOS notes who downloaded a file, and sometimes from where. Files that were built or installed on this Mac have no note.
fn origin(path: &str, home: &str) -> Option<(String, Option<i64>)> {
    if Path::new(&format!("{path}/Contents/_MASReceipt/receipt")).exists() { return Some(("App Store".into(), None)); }
    let q = run("/usr/bin/xattr", &["-p", "com.apple.quarantine", path], LIMIT);
    if !q.ok { return None; }
    let f: Vec<&str> = q.out.trim().split(';').collect();
    let when = f.get(1).and_then(|t| i64::from_str_radix(t, 16).ok()).filter(|t| *t > 0);
    let mut agent = f.get(2).unwrap_or(&"").replace("\\x20", " ");
    let mut site = String::new();
    // The number comes from the file itself, so only use it when it looks like one.
    if let Some(id) = f.get(3).filter(|i| i.len() == 36 && i.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) {
        let db = format!("{home}/Library/Preferences/com.apple.LaunchServices.QuarantineEventsV2");
        let r = run("/usr/bin/sqlite3", &["-readonly", "-separator", "\t", &db,
            &format!("select ifnull(LSQuarantineAgentName,''), ifnull(LSQuarantineOriginURLString, ifnull(LSQuarantineDataURLString,'')) from LSQuarantineEvent where LSQuarantineEventIdentifier='{id}'")], LIMIT);
        if let Some((a, u)) = r.out.lines().next().and_then(|l| l.split_once('\t')) {
            if agent.is_empty() { agent = a.into(); }
            site = u.split("://").nth(1).and_then(|r| r.split(['/', '?', ':']).next()).unwrap_or("").into();
        }
    }
    let by = if agent.is_empty() { "Downloaded".to_string() } else { format!("Downloaded by {agent}") };
    Some((if site.is_empty() { by } else { format!("{by} from {site}") }, when))
}

// MARK: What it can access

const ASKS: [(&str, &str); 9] = [
    ("NSCameraUsageDescription", "camera"), ("NSMicrophoneUsageDescription", "microphone"), ("NSContactsUsageDescription", "contacts"),
    ("NSCalendarsFullAccessUsageDescription", "calendars"), ("NSPhotoLibraryUsageDescription", "photos"), ("NSLocationUsageDescription", "location"),
    ("NSAppleEventsUsageDescription", "other apps"), ("NSBluetoothAlwaysUsageDescription", "Bluetooth"), ("NSLocalNetworkUsageDescription", "local network"),
];
/// The powerful ones come first, so they are never cut off.
const SERVICES: [(&str, &str); 17] = [
    ("SystemPolicyAllFiles", "all your files"), ("ListenEvent", "keystrokes"), ("ScreenCapture", "screen recording"), ("Accessibility", "controlling this Mac"),
    ("Camera", "camera"), ("Microphone", "microphone"), ("PostEvent", "sending clicks and keys"), ("AppleEvents", "other apps"), ("SystemPolicyAppBundles", "changing other apps"),
    ("AddressBook", "contacts"), ("Calendar", "calendars"), ("Reminders", "reminders"), ("Photos", "photos"), ("SystemPolicyDesktopFolder", "Desktop"),
    ("SystemPolicyDocumentsFolder", "Documents"), ("SystemPolicyDownloadsFolder", "Downloads"), ("BluetoothAlways", "Bluetooth"),
];
const TCC: &str = "Library/Application Support/com.apple.TCC/TCC.db";
/// Reading this never makes macOS ask for anything. It only works once the person has given Full Disk Access.
pub fn has_full_disk_access() -> bool { std::fs::File::open(format!("/{TCC}")).is_ok() }

fn access(path: &str, id: Option<&str>, home: &str) -> Access {
    let dbs = [format!("/{TCC}"), format!("{home}/{TCC}")];
    if !has_full_disk_access() { return Access::Locked; }
    let mut rows = String::new();
    for db in &dbs {
        let r = run("/usr/bin/sqlite3", &["-readonly", "-separator", "\t", db, "select service, client, auth_value from access"], LIMIT);
        if !r.ok { return Access::Locked; }
        rows += &r.out;
    }
    Access::Granted(granted(&rows, path, id))
}
fn granted(rows: &str, path: &str, id: Option<&str>) -> Vec<String> {
    let has: Vec<&str> = rows.lines().filter_map(|l| {
        let mut f = l.split('\t');
        let (service, client, value) = (f.next()?, f.next()?, f.next()?);
        // 2 is allowed and 3 is allowed with limits.
        let mine = Some(client) == id || client == path || client.starts_with(&format!("{path}/"));
        (mine && matches!(value, "2" | "3")).then(|| service.trim_start_matches("kTCCService"))
    }).collect();
    SERVICES.iter().filter(|s| has.contains(&s.0)).map(|s| s.1.to_string()).collect()
}

// MARK: Who it talks to

/// Only the person's own programs show their connections. System-wide services need an administrator, so they stay unknown.
fn servers(pids: &[i32]) -> Vec<IpAddr> {
    if pids.is_empty() { return vec![]; }
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    connections(&run("/usr/sbin/lsof", &["-nP", "-i", "-a", "-p", &list, "-F", "n"], LIMIT).out)
}
fn connections(text: &str) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = text.lines().filter_map(|l| {
        let far = l.strip_prefix('n')?.split_once("->")?.1.rsplit_once(':')?.0;
        far.trim_matches(['[', ']']).parse().ok()
    }).filter(is_public).collect();
    out.sort();
    out.dedup();
    out
}
pub fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_multicast() || a.is_broadcast() || o[0] == 0 || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_public(&IpAddr::V4(v4)),
            None => (a.segments()[0] & 0xe000) == 0x2000,
        },
    }
}

// MARK: Which app a helper belongs to

fn owner_of(label: &str, path: &str, home: &str, c: Option<&catalog::Catalog>) -> Option<Owner> {
    if label.starts_with("com.apple.") { return None; }
    let apps: Vec<String> = ["/Applications".to_string(), format!("{home}/Applications")].iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path().to_string_lossy().into_owned()).filter(|p| p.ends_with(".app"))).collect();
    if let Some(e) = c.and_then(|c| c.helper(label, path)) {
        let installed = apps.iter().find(|a| e.apps.iter().any(|n| a.rsplit('/').next() == Some(n))).cloned();
        return Some(Owner { name: e.name.clone(), installed, about: e.desc.clone(), sure: true });
    }
    let stem = stem(label)?;
    let found = apps.iter().find(|a| {
        plist::Value::from_file(format!("{a}/Contents/Info.plist")).ok().and_then(|v| v.as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(str::to_string))
            .is_some_and(|id| id == stem || id.starts_with(&format!("{stem}.")))
    });
    Some(match found {
        Some(a) => Owner { name: grouping::app_name(a), installed: Some(a.clone()), about: String::new(), sure: false },
        None => Owner { name: stem.rsplit('.').next().unwrap_or(&stem).to_string(), installed: None, about: String::new(), sure: false },
    })
}
/// "com.example" from "com.example.socket". Shared prefixes such as com.github need one more part to mean anything.
fn stem(label: &str) -> Option<String> {
    let parts: Vec<&str> = label.split('.').collect();
    let shared = ["github", "gitlab", "electron", "google", "microsoft"].contains(parts.get(1)?);
    let n = if shared { 3 } else { 2 };
    (parts.len() >= n && matches!(parts[0], "com" | "org" | "net" | "io" | "dev" | "app" | "co" | "me" | "ai")).then(|| parts[..n].join("."))
}

// MARK: Behaviour

/// Uses Apple's name without Apple's signature.
pub fn poses_as_apple(names: &[&str], m: &Maker) -> bool {
    !matches!(m.trust, Trust::Apple | Trust::Unreadable | Trust::Missing) && !(m.trust == Trust::AppStore && m.name == "Apple")
        && names.iter().any(|n| { let n = n.to_lowercase(); n.starts_with("com.apple.") || n.starts_with("apple ") || n == "apple" })
}
/// A guess, so it only ever counts together with something else.
pub fn looks_random(name: &str) -> bool {
    let n = name.rsplit('/').next().unwrap_or(name).trim_end_matches(".app");
    let n = n.rsplit('.').next().unwrap_or(n);
    if n.len() < 9 || !n.bytes().all(|b| b.is_ascii_alphanumeric()) { return false; }
    let flips = n.as_bytes().windows(2).filter(|w| w[0].is_ascii_digit() != w[1].is_ascii_digit()).count();
    let vowels = n.bytes().filter(|b| b"aeiouyAEIOUY".contains(b)).count();
    flips >= 4 || vowels * 8 < n.len()
}

// MARK: The verdict

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict { Trusted, Unknown, Suspicious }

#[derive(Clone, Debug)]
pub struct Signs {
    pub seal: Seal,
    pub hidden: bool,
    pub starts: bool,
    pub apple_name: bool,
    pub random: bool,
    pub changed: Option<&'static str>,
    pub scan: Option<Scan>,
}

/// The strongest reasons come first. A clean result is never proof, so the wording stays careful.
pub fn judge(s: &Signs) -> (Verdict, Vec<String>) {
    let (mut bad, mut doubt, mut good) = (vec![], vec![], vec![]);
    match s.scan {
        Some(Scan::Known { bad: n, total }) if n >= 3 => bad.push(format!("{n} of {total} virus scanners flag it")),
        Some(Scan::Known { bad: n, total }) if n > 0 => doubt.push(format!("{n} of {total} virus scanners flag it, which is often a false alarm")),
        Some(Scan::Known { total, .. }) => good.push(format!("none of {total} virus scanners flag it")),
        _ => {}
    }
    match s.seal {
        Seal::Revoked => bad.push("Apple revoked its certificate".into()),
        Seal::Broken => bad.push("it was changed after its maker signed it".into()),
        Seal::FilesChanged => doubt.push("some of its files changed after its maker signed it".into()),
        Seal::NotNotarized => doubt.push("Apple hasn’t scanned it".into()),
        Seal::SelfSigned | Seal::Unsigned => doubt.push("nobody vouches for who made it".into()),
        Seal::Missing => doubt.push("its file is missing".into()),
        Seal::Unreadable => doubt.push("its maker can’t be read without an administrator".into()),
        Seal::Apple => good.insert(0, "made by Apple".into()),
        Seal::AppStore => good.insert(0, "reviewed for the App Store".into()),
        Seal::Notarized => good.insert(0, "known maker, scanned by Apple".into()),
    }
    if s.apple_name { bad.push("it uses Apple’s name but isn’t Apple’s".into()); }
    let nobody = matches!(s.seal, Seal::Unsigned | Seal::SelfSigned);
    if s.hidden && nobody && s.starts { bad.push("it starts by itself from a hidden folder".into()); }
    if s.random && nobody { bad.push("its name looks random".into()); }
    if let Some(c) = s.changed { doubt.push(c.into()); }
    if !bad.is_empty() { bad.extend(doubt); (Verdict::Suspicious, bad) }
    else if !doubt.is_empty() { (Verdict::Unknown, doubt) }
    else { (Verdict::Trusted, good) }
}

// MARK: Results worth keeping

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scan { Known { bad: u64, total: u64 }, NeverSeen }

/// What an administrator's one-time look at an unreadable file showed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Admin { pub maker: Maker, pub seal: Seal, pub sha256: String }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checks {
    /// The file's date when it was checked. A changed file needs a new check.
    stamp: u64,
    pub at: u64,
    pub scan: Option<Scan>,
    pub owners: BTreeMap<IpAddr, String>,
    pub admin: Option<Admin>,
}

static CHECKS: std::sync::Mutex<Option<BTreeMap<String, Checks>>> = std::sync::Mutex::new(None);
fn folder(home: &str) -> std::path::PathBuf { Path::new(home).join("Library/Application Support/Login Control") }
fn home() -> String { std::env::var("HOME").unwrap_or_default() }
fn stamp(path: &str) -> u64 {
    std::fs::metadata(program(path)).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}
/// The file that actually runs, which for an app is inside its bundle.
pub fn program(path: &str) -> String {
    let name = plist::Value::from_file(format!("{path}/Contents/Info.plist")).ok().and_then(|v| v.as_dictionary()?.get("CFBundleExecutable")?.as_string().map(str::to_string));
    name.filter(|n| !n.contains('/')).map_or_else(|| path.to_string(), |n| format!("{path}/Contents/MacOS/{n}"))
}
fn with_checks<T>(f: impl FnOnce(&mut BTreeMap<String, Checks>) -> T) -> T {
    let mut c = CHECKS.lock().unwrap();
    f(c.get_or_insert_with(|| std::fs::read(folder(&home()).join("checks.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
}
pub fn saved(path: &str) -> Option<Checks> { let s = stamp(path); with_checks(|c| c.get(path).filter(|k| k.stamp == s).cloned()) }
pub fn save(path: &str, change: impl FnOnce(&mut Checks)) -> std::io::Result<()> {
    let s = stamp(path);
    let data = with_checks(|c| {
        let k = c.entry(path.to_string()).or_default();
        if k.stamp != s { *k = Checks { stamp: s, ..Default::default() }; }
        change(k);
        serde_json::to_vec(c)
    })?;
    write(&home(), "checks.json", &data)
}
pub(crate) fn write(home: &str, name: &str, data: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder(home))?;
    let tmp = folder(home).join(format!("{name}.tmp"));
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, folder(home).join(name))
}

/// Reads a file only administrators may read. macOS asks for approval, so this only runs on a click.
pub fn read_as_admin(path: &str) -> Result<(), String> {
    let p = crate::shell::quote(path);
    let sign = "/usr/bin/codesign";
    let out = actions::as_admin(&format!(
        "{sign} -d --verbose=2 {p} 2>&1; {sign} --verify --strict {p} 2>/dev/null && echo LC_INTACT; {sign} --verify -R='anchor apple generic' {p} 2>/dev/null && echo LC_CHAIN; \
         {sign} --verify -R='anchor apple' {p} 2>/dev/null && echo LC_APPLE; {sign} --verify -R=notarized {p} 2>/dev/null && echo LC_NOTARIZED; echo LC_SHA $(/usr/bin/shasum -a 256 {p})"),
        &format!("Login Control needs your permission to read who made {}. It changes nothing.", path.rsplit('/').next().unwrap_or(path)))?;
    let a = parse_admin(&out).ok_or("The file couldn’t be read.")?;
    save(path, |c| c.admin = Some(a)).map_err(|e| e.to_string())
}
fn parse_admin(out: &str) -> Option<Admin> {
    // `do shell script` gives back carriage returns.
    let out = out.replace('\r', "\n");
    let has = |m: &str| out.lines().any(|l| l == m);
    let sha256 = out.lines().find_map(|l| l.strip_prefix("LC_SHA "))?.split_whitespace().next()?.to_string();
    let maker = maker::parse(&out, has("LC_CHAIN"), has("LC_APPLE"));
    let seal = match maker.trust {
        Trust::Unsigned => Seal::Unsigned,
        Trust::SelfSigned => Seal::SelfSigned,
        _ if !has("LC_INTACT") => Seal::Broken,
        Trust::Apple => Seal::Apple,
        Trust::AppStore => Seal::AppStore,
        _ if has("LC_NOTARIZED") => Seal::Notarized,
        _ => Seal::NotNotarized,
    };
    Some(Admin { maker, seal, sha256 })
}

/// A small copy of Homebrew's public list of Mac apps, kept on this Mac so that looking something up tells nobody.
pub mod catalog {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct Entry { pub name: String, pub desc: String, pub home: String, pub apps: Vec<String>, pub marks: Vec<String>,
        /// "Caches/Some App", for folders that carry an app's name instead of its identifier.
        #[serde(default)] pub folders: Vec<String> }
    impl Entry {
        pub fn ids(&self) -> impl Iterator<Item = String> + '_ { self.marks.iter().map(|m| m.trim_end_matches(".plist").to_lowercase()) }
    }
    #[derive(Default, Serialize, Deserialize)]
    pub struct Catalog { pub at: u64, pub entries: Vec<Entry> }
    impl Catalog {
        /// Lists saved by older versions have no folders yet.
        pub fn complete(&self) -> bool { self.entries.iter().any(|e| !e.folders.is_empty()) }
        pub fn owner(&self, id: &str) -> Option<&Entry> {
            self.entries.iter().filter(|e| !e.apps.is_empty() && e.marks.iter().any(|m| m.len() >= id.len() && m.is_char_boundary(id.len()) && m[..id.len()].eq_ignore_ascii_case(id) && matches!(&m[id.len()..], "" | ".plist" | ".savedState"))).min_by_key(|e| e.name.len())
        }
        pub fn folder(&self, place: &str, name: &str) -> Option<&Entry> { let f = format!("{place}/{name}"); self.entries.iter().filter(|e| e.folders.contains(&f)).min_by_key(|e| e.name.len()) }
    }
    static SAVED: Mutex<Option<Arc<Catalog>>> = Mutex::new(None);

    pub fn saved(home: &str) -> Option<Arc<Catalog>> {
        let mut s = SAVED.lock().unwrap();
        if s.is_none() { *s = std::fs::read(folder(home).join("catalog.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).map(Arc::new); }
        s.clone()
    }
    pub fn store(home: &str, json: &[u8], now: u64) -> Result<(), String> {
        let c = parse(json, now).ok_or("The app catalog couldn’t be read.")?;
        write(home, "catalog.json", &serde_json::to_vec(&c).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        *SAVED.lock().unwrap() = Some(Arc::new(c));
        Ok(())
    }
    fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }
    pub(crate) fn parse(json: &[u8], now: u64) -> Option<Catalog> {
        let v: serde_json::Value = serde_json::from_slice(json).ok()?;
        let entries: Vec<Entry> = v.as_array()?.iter().filter_map(|c| {
            let text = |k: &str| c[k].as_str().unwrap_or_default().to_string();
            let (mut apps, mut marks, mut folders) = (vec![], vec![], vec![]);
            for a in c["artifacts"].as_array()? {
                for s in a["app"].as_array().into_iter().flatten().filter_map(|s| s.as_str()) { apps.push(s.rsplit('/').next().unwrap_or(s).to_string()); }
                for k in ["uninstall", "zap"] {
                    let mut all = vec![];
                    strings(&a[k], &mut all);
                    folders.extend(all.iter().filter_map(|s| s.strip_prefix("~/Library/")).filter(|s| s.split('/').count() == 2 && !s.contains('*') && !s.contains('.')).map(str::to_string));
                    // The last part of each path or identifier is enough to recognise a helper.
                    marks.extend(all.iter().map(|s| s.rsplit('/').next().unwrap_or(s).to_string()).filter(|s| s.contains('.') && s.len() > 7));
                }
            }
            marks.sort();
            marks.dedup();
            (!apps.is_empty() || !marks.is_empty()).then(|| Entry { name: c["name"][0].as_str().unwrap_or_default().into(), desc: text("desc"), home: text("homepage"), apps, marks, folders })
        }).collect();
        (entries.len() > 1).then_some(Catalog { at: now, entries })
    }
    impl Catalog {
        /// Several entries can share a file name. Its identifier decides between them, else there is no answer.
        pub fn app(&self, path: &str, id: Option<&str>) -> Option<&Entry> {
            let file = path.rsplit('/').next()?;
            let named: Vec<&Entry> = self.entries.iter().filter(|e| e.apps.iter().any(|a| a == file)).collect();
            let by_id = id.and_then(|id| named.iter().find(|e| e.marks.iter().any(|m| m.starts_with(id))));
            by_id.copied().or(if named.len() == 1 { named.first().copied() } else { named.iter().find(|e| named.iter().all(|o| o.desc == e.desc)).copied() })
        }
        pub fn helper(&self, label: &str, path: &str) -> Option<&Entry> {
            let file = path.rsplit('/').next().unwrap_or(path);
            self.entries.iter().filter(|e| e.marks.iter().any(|m| m == label || m == file || m.strip_suffix(".plist") == Some(label))).min_by_key(|e| e.name.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(seal: Seal) -> Signs { Signs { seal, hidden: false, starts: false, apple_name: false, random: false, changed: None, scan: None } }

    #[test]
    fn verdicts_follow_the_strongest_sign() {
        assert_eq!(judge(&signs(Seal::Notarized)).0, Verdict::Trusted);
        assert_eq!(judge(&signs(Seal::Unsigned)).0, Verdict::Unknown);
        assert_eq!(judge(&signs(Seal::Revoked)).0, Verdict::Suspicious);
        assert_eq!(judge(&Signs { hidden: true, starts: true, ..signs(Seal::Unsigned) }).0, Verdict::Suspicious);
        assert_eq!(judge(&Signs { hidden: true, starts: true, ..signs(Seal::Notarized) }).0, Verdict::Trusted);
        assert_eq!(judge(&Signs { changed: Some("its maker changed"), ..signs(Seal::Notarized) }).0, Verdict::Unknown);
        assert_eq!(judge(&Signs { scan: Some(Scan::Known { bad: 9, total: 70 }), ..signs(Seal::Notarized) }).0, Verdict::Suspicious);
        assert_eq!(judge(&Signs { scan: Some(Scan::Known { bad: 1, total: 70 }), ..signs(Seal::Notarized) }).0, Verdict::Unknown);
        assert_eq!(judge(&Signs { scan: Some(Scan::NeverSeen), ..signs(Seal::Notarized) }).0, Verdict::Trusted);
    }
    #[test]
    fn reads_spotlight_dates() {
        assert_eq!(utc("1970-01-01 00:00:00 +0000"), Some(0));
        assert_eq!(utc("2024-02-29 12:00:00 +0000"), Some(1_709_208_000));
        assert_eq!(utc("(null)"), None);
        assert_eq!(utc(""), None);
    }
    #[test]
    fn names_that_look_random_or_pretend() {
        for n in ["com.x.k3j9d8f2a1", "xkcdqwrtplm"] { assert!(looks_random(n), "{n}"); }
        for n in ["com.example.socket", "Some Code Editor", "PhotoFrameRotator", "backgroundtaskhelper", "7Things"] { assert!(!looks_random(n), "{n}"); }
        let m = |trust| Maker { trust, name: "x".into(), team: None };
        assert!(poses_as_apple(&["com.apple.updater"], &m(Trust::Unsigned)));
        assert!(!poses_as_apple(&["com.apple.updater"], &m(Trust::Apple)));
        assert!(!poses_as_apple(&["Applesauce"], &m(Trust::Unsigned)));
    }
    #[test]
    fn reads_connections() {
        let t = "p821\nf17\nn192.168.1.2:61683->45.60.80.20:443\nf18\nn192.168.1.2:61684->192.168.1.9:80\nf19\nn[2001:db8::1]:5000->[2606:4700::1111]:443\nf20\nn*:5353\nf21\nn127.0.0.1:8080\n";
        assert_eq!(connections(t).iter().map(|i| i.to_string()).collect::<Vec<_>>(), ["45.60.80.20", "2606:4700::1111"]);
    }
    #[test]
    fn permissions_match_by_identifier_or_path() {
        let rows = "kTCCServiceCamera\tcom.a.b\t2\nkTCCServiceMicrophone\tcom.a.b\t0\nkTCCServiceListenEvent\t/Applications/A.app/Contents/MacOS/A\t2\nkTCCServiceScreenCapture\tcom.a.bc\t2\n";
        assert_eq!(granted(rows, "/Applications/A.app", Some("com.a.b")), ["keystrokes", "camera"]);
    }
    #[test]
    fn the_catalog_names_apps_and_helpers() {
        let j = br#"[{"name":["Example Desktop"],"desc":"Containers","homepage":"https://d","artifacts":[{"app":["Example.app"],"target":"/Applications/Example.app"},{"uninstall":[{"launchctl":["com.example.socket"],"delete":"/Library/PrivilegedHelperTools/com.example.netd"}]}]},
            {"name":["Tool"],"desc":"T","homepage":"h","artifacts":[{"app":["Tool.app"]}]},{"name":["Font"],"artifacts":[{"font":["a.ttf"]}]}]"#;
        let c = catalog::parse(j, 1).unwrap();
        assert_eq!(c.entries.len(), 2);
        assert_eq!(c.app("/Applications/Example.app", None).unwrap().desc, "Containers");
        assert_eq!(c.helper("com.example.socket", "/x/com.example.socket").unwrap().name, "Example Desktop");
        assert_eq!(c.helper("other", "/Library/PrivilegedHelperTools/com.example.netd").unwrap().name, "Example Desktop");
        assert!(c.helper("com.example.other", "/x").is_none());
        assert_eq!(stem("com.example.socket").as_deref(), Some("com.example"));
        assert_eq!(stem("com.github.me.tool").as_deref(), Some("com.github.me"));
        assert_eq!(stem("plainname"), None);
    }
    #[test]
    fn reads_what_an_administrator_saw() {
        let t = "Executable=/x\rAuthority=Developer ID Application: Example Inc (ABCDE12345)\rAuthority=Apple Root CA\rTeamIdentifier=ABCDE12345\rLC_INTACT\rLC_CHAIN\rLC_NOTARIZED\rLC_SHA abc123  /x";
        let a = parse_admin(t).unwrap();
        assert_eq!((a.maker.name.as_str(), a.seal, a.sha256.as_str()), ("Example Inc", Seal::Notarized, "abc123"));
        assert_eq!(parse_admin("/x: code object is not signed at all\rLC_SHA ab  /x").unwrap().seal, Seal::Unsigned);
    }
}
