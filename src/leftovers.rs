//! Finds an app's files the way AppCleaner does, and decides what this app may ever touch.
use crate::{grouping, maker, startup::Item};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Leftover {
    pub path: String,
    pub why: &'static str,
    /// Only certain matches start ticked. The rest is for the person to judge.
    pub certain: bool,
    pub size: u64,
}

pub struct Rules {
    pub home: String,
    pub library: String,
    pub app_folders: Vec<String>,
}

const THE_APP: &str = "The app itself";

impl Rules {
    pub fn new(home: &str) -> Self {
        Rules { home: home.into(), library: "/Library".into(), app_folders: vec!["/Applications".into(), format!("{home}/Applications")] }
    }
    pub(crate) fn places(&self) -> Vec<String> {
        let user = ["Application Support", "Caches", "Preferences", "Containers", "Group Containers", "Logs", "Saved Application State",
                    "HTTPStorages", "WebKit", "Cookies", "Application Scripts", "LaunchAgents"];
        let shared = ["Application Support", "Caches", "Preferences", "Logs", "LaunchAgents", "LaunchDaemons", "PrivilegedHelperTools"];
        user.iter().map(|p| format!("{}/Library/{p}", self.home)).chain(shared.iter().map(|p| format!("{}/{p}", self.library))).collect()
    }

    /// The only things that may go to the Trash: an app in an Applications folder, or an entry directly inside a
    /// known Library folder. Never a whole Library folder, Apple's files, or anything reached through "..".
    pub fn removable(&self, p: &str) -> bool {
        if !p.starts_with('/') || p.ends_with('/') || p.split('/').skip(1).any(|c| c.is_empty() || c == "." || c == "..") { return false; }
        let Some((parent, last)) = p.rsplit_once('/') else { return false };
        if last.to_lowercase().starts_with("com.apple.") || last == "Apple" { return false; }
        if last.ends_with(".app") && self.app_folders.iter().any(|f| parent == f || parent.starts_with(&format!("{f}/"))) {
            return maker::of(p).trust != maker::Trust::Apple;
        }
        if self.places().iter().any(|x| x == parent) { return true; }
        p.starts_with(&format!("{}/Library/Application Support/", self.home)) && is_bundle(last)
    }

    pub fn find(&self, app: Option<&str>, name: &str, items: &[Item]) -> Vec<Leftover> {
        let mut found: BTreeMap<String, Leftover> = BTreeMap::new();
        let mut add = |path: String, why, certain| {
            if !found.contains_key(&path) && self.removable(&path) && Path::new(&path).symlink_metadata().is_ok() {
                let size = size(Path::new(&path));
                found.insert(path.clone(), Leftover { path, why, certain, size });
            }
        };
        if let Some(a) = app { add(a.into(), THE_APP, true); }
        for i in items {
            if let Some(p) = &i.plist { add(p.clone(), "Starts it automatically", true); }
            if let (None, Some(p)) = (app, &i.program) { add(outer_bundle(p), "The program itself", true); }
        }
        let ids: Vec<String> = app.map(identifiers).unwrap_or_default().iter().map(|i| i.to_lowercase()).collect();
        let name = name.to_lowercase();
        let generic = ["apple", "logs", "caches", "google", "microsoft", "adobe"];
        for place in self.places() {
            let launch = place.ends_with("/LaunchAgents") || place.ends_with("/LaunchDaemons");
            for f in list(&place) {
                let (path, low) = (format!("{place}/{f}"), f.to_lowercase());
                if let (true, Some(a)) = (launch, app) {
                    if program_in(&path).and_then(|p| grouping::outer_app(&p)).as_deref() == Some(a) {
                        add(path, "Starts it automatically", true);
                        continue;
                    }
                }
                for id in &ids {
                    let rest = low.strip_prefix(id.as_str());
                    if matches!(rest, Some("" | ".plist" | ".savedstate" | ".binarycookies" | ".shipit" | ".helper")) {
                        add(path.clone(), "Named after the app’s identifier", true);
                    } else if place.ends_with("Group Containers") && low.ends_with(&format!(".{id}")) {
                        add(path.clone(), "Shared data for the app and its helpers", true);
                    } else if rest.is_some_and(|r| r.starts_with('.')) {
                        add(path.clone(), "Similar identifier, may belong to a related app", false);
                    }
                }
                if items.iter().any(|i| i.label.as_deref() == Some(&f)) { add(path.clone(), "Helper for its background service", true); }
                let stem = low.strip_suffix(".log").unwrap_or(&low);
                if stem == name && !generic.contains(&stem) { add(path, "Same name as the app", false); }
            }
        }
        let mut v: Vec<Leftover> = found.into_values().collect();
        v.sort_by_key(|l| (!l.certain, l.why != THE_APP));
        v
    }
}

pub(crate) fn list(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.')).collect()
}
fn is_bundle(n: &str) -> bool { [".app", ".xpc", ".bundle"].iter().any(|e| n.ends_with(e)) }

/// A helper's outermost bundle. A bare program is returned as it is.
fn outer_bundle(p: &str) -> String {
    let mut built = String::new();
    for c in p.split('/').filter(|c| !c.is_empty()) {
        built = format!("{built}/{c}");
        if is_bundle(c) { return built; }
    }
    p.into()
}
fn program_in(plist: &str) -> Option<String> {
    let d = plist::Value::from_file(plist).ok()?.into_dictionary()?;
    let args: Vec<&str> = d.get("ProgramArguments").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_string()).collect();
    let p = d.get("Program").and_then(|v| v.as_string()).or(args.first().copied())?;
    if p == "/usr/bin/open" { args.iter().find(|a| a.contains(".app")).map(|s| s.to_string()) } else { Some(p.into()) }
}

/// Identifiers of the app and of the helpers packed inside it.
pub(crate) fn identifiers(app: &str) -> Vec<String> {
    let ident = |p: &str| plist::Value::from_file(format!("{p}/Contents/Info.plist")).ok()?
        .as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(str::to_string);
    let mut ids: Vec<String> = ident(app).into_iter().collect();
    for sub in ["Library/LoginItems", "XPCServices", "PlugIns", "Helpers"] {
        let dir = format!("{app}/Contents/{sub}");
        for f in list(&dir) { ids.extend(ident(&format!("{dir}/{f}"))); }
    }
    ids.retain(|i| i.contains('.') && !i.to_lowercase().starts_with("com.apple."));
    ids
}

pub(crate) fn size(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = p.symlink_metadata() else { return 0 };
    let own = m.blocks() * 512;
    if !m.is_dir() { return own; }
    own + std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size(&e.path())).sum::<u64>()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    /// A pretend home folder, so tests never look at or touch the real one.
    pub(crate) fn fake(tag: &str) -> (String, Rules) {
        let t = fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("lc-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let t = t.to_str().unwrap().to_string();
        for d in ["Applications/Dummy.app/Contents", "home/Library/Caches/com.lctest.dummy", "home/Library/Caches/com.lctest.dummy.other",
                  "home/Library/Caches/com.lctest.dummy2", "home/Library/Application Support/Dummy", "home/Library/Preferences",
                  "home/Library/LaunchAgents", "home/Documents/Dummy"] { fs::create_dir_all(format!("{t}/{d}")).unwrap(); }
        let write = |p: &str, body: &str| fs::write(format!("{t}/{p}"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{body}</dict></plist>")).unwrap();
        write("Applications/Dummy.app/Contents/Info.plist", "<key>CFBundleIdentifier</key><string>com.lctest.dummy</string>");
        write("home/Library/Preferences/com.lctest.dummy.plist", "");
        write("home/Library/LaunchAgents/odd.plist", &format!("<key>Program</key><string>{t}/Applications/Dummy.app/Contents/MacOS/D</string>"));
        let r = Rules { home: format!("{t}/home"), library: format!("{t}/Library"), app_folders: vec![format!("{t}/Applications")] };
        (t, r)
    }
    #[test]
    fn matches_only_what_belongs_to_the_app() {
        let (t, r) = fake("find");
        let l = r.find(Some(&format!("{t}/Applications/Dummy.app")), "Dummy", &[]);
        let names = |sure| { let mut v: Vec<&str> = l.iter().filter(|x| x.certain == sure).map(|x| x.path.rsplit('/').next().unwrap()).collect(); v.sort(); v };
        assert_eq!(names(true), ["Dummy.app", "com.lctest.dummy", "com.lctest.dummy.plist", "odd.plist"]);
        assert_eq!(names(false), ["Dummy", "com.lctest.dummy.other"]);
        assert!(!l.iter().any(|x| x.path.contains("Documents") || x.path.contains("dummy2")));
        fs::remove_dir_all(t).unwrap();
    }
    #[test]
    fn refuses_everything_outside_known_places() {
        let r = Rules::new("/Users/me");
        for p in ["/", "/Applications", "/Users/me", "/Users/me/Library", "/Users/me/Library/Caches", "/Users/me/Library/Caches/", "/Users/me/Documents/x",
                  "/Users/me/Library/Caches/..", "/Users/me/Library/Caches/../../Documents", "/Users/me/Library/Preferences/com.apple.finder.plist",
                  "/usr/bin/ssh", "/System/Applications/Mail.app", "/Users/me/Projects/run.sh", "relative"] {
            assert!(!r.removable(p), "{p}");
        }
        assert!(r.removable("/Users/me/Library/Caches/com.x.y"));
        assert!(r.removable("/Library/LaunchDaemons/com.x.y.plist"));
    }
}
