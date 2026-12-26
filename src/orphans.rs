//! Every installed app, and files left in the Library by apps that are gone.
use crate::insight::catalog::Catalog;
use crate::leftovers::{Rules, identifiers, list, size};
use crate::shell::run;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;

/// Apps in the Applications folders, and one folder further down, where some makers put theirs.
pub fn apps(rules: &Rules) -> Vec<String> {
    let mut out = vec![];
    for f in &rules.app_folders {
        for n in list(f) {
            let p = format!("{f}/{n}");
            if n.ends_with(".app") { out.push(p); }
            else if Path::new(&p).symlink_metadata().is_ok_and(|m| m.is_dir()) { out.extend(list(&p).into_iter().filter(|n| n.ends_with(".app")).map(|n| format!("{p}/{n}"))); }
        }
    }
    out.retain(|p| Path::new(&format!("{p}/Contents")).exists());
    out.sort();
    out.dedup();
    out
}

/// What is still here, in lower case. The wider this net, the less gets called a leftover by mistake.
#[derive(Default)]
pub struct Installed { pub ids: HashSet<String>, pub names: HashSet<String> }
impl Installed {
    pub fn find(rules: &Rules, labels: &[String]) -> Self {
        let mut i = Installed::default();
        for a in apps(rules) { i.add_app(&a); }
        // Spotlight also knows apps kept elsewhere, such as ones someone is building.
        let r = run("/usr/bin/mdfind", &["-attr", "kMDItemCFBundleIdentifier", "kMDItemContentType == 'com.apple.application-bundle'"], Duration::from_secs(30));
        for l in r.out.lines() {
            let Some((path, id)) = l.split_once("   kMDItemCFBundleIdentifier = ") else { continue };
            if path.contains("/.Trash/") { continue; }
            i.names.insert(stem_of(path));
            if id != "(null)" { i.ids.insert(id.trim().to_lowercase()); }
        }
        i.ids.extend(labels.iter().map(|l| l.to_lowercase()));
        i
    }
    fn add_app(&mut self, app: &str) {
        self.names.insert(stem_of(app));
        self.ids.extend(identifiers(app).into_iter().map(|i| i.to_lowercase()));
    }
    fn has(&self, id: &str) -> bool { self.ids.iter().any(|i| i == id || id.starts_with(&format!("{i}.")) || i.starts_with(&format!("{id}."))) }
    fn has_maker(&self, id: &str) -> bool {
        let v = maker(id);
        SHARED.contains(&v.as_str()) || self.ids.iter().any(|i| maker(i) == v) || id.split('.').skip(1).any(|p| p.len() > 3 && self.names.iter().any(|n| n.replace(' ', "") == p))
    }
    fn has_file(&self, app: &str) -> bool { self.names.contains(&stem_of(app)) }
}
/// Parts of macOS and developer tools whose files aren't named after Apple.
const SYSTEM: [&str; 4] = ["org.cups", "is.workflow", "org.swift", "com.android"];
/// Building blocks that many apps carry. Their files say nothing about which app made them, or whether it's still here.
const SHARED: [&str; 10] = ["com.amplitude", "com.segment", "com.launchdarkly", "com.telemetrydeck", "com.onevcat", "org.sparkle-project", "com.google", "com.crashlytics", "io.sentry", "com.plausiblelabs"];
fn stem_of(p: &str) -> String { p.rsplit('/').next().unwrap_or(p).trim_end_matches(".app").to_lowercase() }
/// "com.example" from "com.example.tool.helper".
fn maker(id: &str) -> String { id.split('.').take(2).collect::<Vec<_>>().join(".") }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Orphan {
    pub name: String,
    /// Each file or folder with its size, or None where looking inside would make macOS ask for permission.
    pub files: Vec<(String, Option<u64>)>,
    pub changed: Option<i64>,
    /// The app that made these, when the public app list names it.
    pub from: Option<String>,
    /// Its maker still has another app here, which might share these files.
    pub maker_here: bool,
}
impl Orphan {
    pub fn size(&self) -> u64 { self.files.iter().filter_map(|f| f.1).sum() }
    pub fn unknown_size(&self) -> bool { self.files.iter().any(|f| f.1.is_none()) }
    /// Something wrote to it lately, so it may still be in use.
    pub fn active(&self, now: i64) -> bool { self.changed.is_none_or(|c| now - c < 30 * 86_400) }
    pub fn likely(&self, now: i64) -> bool { !self.maker_here && !self.active(now) }
}

/// The identifier a file is named after: "com.example.tool" from "ABCDE12345.group.com.example.tool.plist".
fn identifier(file: &str) -> Option<String> {
    let mut n = file.to_lowercase();
    for e in [".plist", ".savedstate", ".binarycookies", ".shipit", ".log"] { if let Some(s) = n.strip_suffix(e) { n = s.to_string(); } }
    if let Some((team, rest)) = file.split_once('.') && team.len() == 10 && team.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) { n = n[n.len().min(11)..][..rest.len().min(n.len().saturating_sub(11))].to_string(); }
    for p in ["group.", "groups."] { if let Some(s) = n.strip_prefix(p) { n = s.to_string(); } }
    let parts: Vec<&str> = n.split('.').collect();
    let first = parts[0];
    let shaped = parts.len() >= 3 && (2..=4).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_lowercase()) && parts.iter().all(|p| !p.is_empty() && !p.contains(' '));
    let system = SYSTEM.contains(&maker(&n).as_str());
    (shaped && !system && parts[1] != "apple").then_some(n)
}

/// Lists only what is named after an identifier, or after an app in the public list. Anything else can't be told apart from the person's own files.
pub fn find(rules: &Rules, here: &Installed, catalog: Option<&Catalog>, look_inside: bool) -> Vec<Orphan> {
    let mut found: BTreeMap<String, Orphan> = BTreeMap::new();
    for place in rules.places() {
        if place.ends_with("/LaunchAgents") || place.ends_with("/LaunchDaemons") || place.ends_with("/PrivilegedHelperTools") { continue; } // Starts at Login covers these.
        let folder = place.rsplit('/').next().unwrap_or("");
        // Since macOS 14, looking inside another app's container makes macOS ask the person.
        let closed = matches!(folder, "Containers" | "Group Containers" | "Application Scripts") && !look_inside;
        for f in list(&place) {
            let path = format!("{place}/{f}");
            if !rules.removable(&path) { continue; }
            let id = identifier(&f);
            let (key, name, from, maker_here) = match &id {
                Some(id) => {
                    if here.has(id) { continue; }
                    let e = catalog.and_then(|c| c.owner(id));
                    if e.is_some_and(|e| e.apps.iter().any(|a| here.has_file(a))) { continue; }
                    let short = id.split('.').take(3).collect::<Vec<_>>().join(".");
                    match e { Some(e) => (e.name.clone(), e.name.clone(), Some(e.name.clone()), here.has_maker(id)), None => (short.clone(), short, None, here.has_maker(id)) }
                }
                None => {
                    if here.names.contains(&f.to_lowercase()) { continue; }
                    let Some(e) = catalog.and_then(|c| c.folder(folder, &f)) else { continue };
                    if e.apps.is_empty() || e.apps.iter().any(|a| here.has_file(a)) || here.names.contains(&e.name.to_lowercase()) { continue; }
                    (e.name.clone(), e.name.clone(), Some(e.name.clone()), e.ids().any(|i| here.has_maker(&i)))
                }
            };
            let o = found.entry(key).or_insert(Orphan { name, files: vec![], changed: None, from, maker_here: false });
            o.maker_here |= maker_here;
            o.changed = o.changed.max(changed(&path, closed));
            o.files.push((path.clone(), (!closed).then(|| size(Path::new(&path)))));
        }
    }
    found.into_values().collect()
}
/// The newest date on it or directly inside it.
fn changed(p: &str, closed: bool) -> Option<i64> {
    let date = |p: &Path| p.symlink_metadata().and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64);
    let own = date(Path::new(p));
    if closed { return own; }
    std::fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.file_name() != ".DS_Store").map(|e| date(&e.path())).chain([own]).flatten().max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insight::catalog;
    use crate::leftovers::tests::fake;
    use std::fs;
    #[test]
    fn reads_identifiers_from_file_names() {
        for (f, want) in [("com.a.b.plist", Some("com.a.b")), ("ABCDE12345.com.a.b", Some("com.a.b")), ("ABCDE12345.group.com.a.b", Some("com.a.b")), ("group.com.a.b", Some("com.a.b")),
                          ("com.A.b.savedState", Some("com.a.b")), ("com.apple.finder", None), ("group.com.apple.notes", None), ("org.cups.printers.plist", None), ("Dummy", None), ("my.own notes.txt", None), ("ABCDE12345.blip", None)] {
            assert_eq!(identifier(f).as_deref(), want, "{f}");
        }
    }
    #[test]
    fn finds_only_files_whose_app_is_gone() {
        let (t, r) = fake("orphans");
        for d in ["Caches/org.gone.tool", "Application Support/Gone Tool", "Application Support/My Notes", "Containers/com.lctest.other", "Preferences/com.apple.x.y"] { fs::create_dir_all(format!("{t}/home/Library/{d}")).unwrap(); }
        fs::write(format!("{t}/home/Library/Caches/org.gone.tool/data"), vec![1; 9000]).unwrap();
        fs::write(format!("{t}/home/Library/Preferences/org.gone.tool.plist"), "x").unwrap();
        assert_eq!(apps(&r), [format!("{t}/Applications/Dummy.app")]);
        let mut here = Installed::default();
        for a in apps(&r) { here.add_app(&a); }
        let names = |o: &[Orphan]| o.iter().map(|o| (o.name.clone(), o.files.len(), o.maker_here)).collect::<Vec<_>>();
        let o = find(&r, &here, None, false);
        assert_eq!(names(&o), [("com.lctest.dummy2".to_string(), 1, true), ("com.lctest.other".into(), 1, true), ("org.gone.tool".into(), 2, false)]);
        assert!(o[2].size() >= 9000 && o[1].unknown_size());
        assert!(o[2].active(crate::actions::now() as i64) && o[2].likely(crate::actions::now() as i64 + 40 * 86_400));
        let c = catalog::parse(br#"[{"name":["Gone Tool"],"desc":"d","homepage":"h","artifacts":[{"app":["Gone Tool.app"]},{"zap":[{"trash":["~/Library/Application Support/Gone Tool","~/Library/Caches/org.gone.tool"]}]}]},
            {"name":["Dummy"],"artifacts":[{"app":["Dummy.app"]},{"zap":[{"trash":["~/Library/Application Support/Dummy"]}]}]}]"#, 1).unwrap();
        let o = find(&r, &here, Some(&c), false);
        assert_eq!(names(&o)[0], ("Gone Tool".to_string(), 3, false));
        assert!(!o.iter().any(|o| o.files.iter().any(|f| f.0.contains("My Notes") || f.0.ends_with("/Dummy"))));
        fs::remove_dir_all(t).unwrap();
    }
}
