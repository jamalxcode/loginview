//! Remembers what has been seen, so that anything arriving later stands out.
use crate::startup::Item;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Seen {
    pub name: String,
    pub path: Option<String>,
    pub maker: String,
    pub verified: bool,
    pub first_seen: u64,
    pub known: bool,
    pub maker_changed: bool,
    /// What it runs and how often, for things that start by themselves.
    #[serde(default)]
    pub setup: Option<String>,
    #[serde(default)]
    pub setup_changed: bool,
    /// Why it needed a look when the person said they know it. If that ever reads differently, it comes back.
    #[serde(default)]
    pub familiar: Option<String>,
}

pub struct Sighting {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    /// None when the maker can't be read right now, for example because the file is gone.
    pub maker: Option<String>,
    pub verified: bool,
    pub setup: Option<String>,
}

/// Something switched off here, kept so it can be switched back on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnedOff {
    pub name: String,
    pub label: Option<String>,
    pub plist: Option<String>,
    pub app: Option<String>,
    pub system_wide: bool,
    pub date: u64,
}

/// Something moved to the Trash, as (where it was, where it is now).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Removed {
    pub name: String,
    pub date: u64,
    pub files: Vec<(String, String)>,
}

/// Something that must not come back. Keyed by the identifier it has while running.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub name: String,
    pub app: Option<String>,
    pub label: Option<String>,
    pub since: u64,
    pub times: u32,
    pub last: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    kept: BTreeMap<String, Kept>,
    /// Whether browser extensions were ever looked at. The first look is where they start from, not news.
    extensions: bool,
    began: Option<u64>,
    seen: BTreeMap<String, Seen>,
    off: Vec<TurnedOff>,
    removed: Vec<Removed>,
    /// The last full list the person asked for, and when.
    full: Option<(u64, Vec<Item>)>,
}

pub struct History {
    file: File,
    path: PathBuf,
    pub load_problem: Option<String>,
}

impl History {
    pub fn open(path: PathBuf, now: u64) -> Self {
        let mut h = History { file: File::default(), path, load_problem: None };
        if let Ok(bytes) = std::fs::read(&h.path) {
            match serde_json::from_slice(&bytes) {
                Ok(f) => h.file = f,
                Err(_) => {
                    // Keep the unreadable file rather than writing over it.
                    let _ = std::fs::rename(&h.path, h.path.with_extension(format!("unreadable-{now}.json")));
                    h.load_problem = Some("The saved history couldn't be read, so tracking starts again from now.".into());
                }
            }
        }
        h
    }
    pub fn full(&self) -> Option<&(u64, Vec<Item>)> { self.file.full.as_ref() }
    /// Returns true the first time, when nothing in the list should count as a new arrival.
    pub fn set_full(&mut self, items: Vec<Item>, now: u64) -> std::io::Result<bool> {
        let first = self.file.full.is_none();
        self.file.full = Some((now, items));
        self.save()?;
        Ok(first)
    }
    /// Keeps the saved list in step with an app added to or taken out of Open at Login here.
    pub fn note_login_app(&mut self, app: &str, on: bool) -> std::io::Result<()> {
        for i in self.file.full.iter_mut().flat_map(|f| &mut f.1) {
            if i.kind == crate::startup::Kind::LoginApp && i.app.as_deref() == Some(app) { i.enabled = on; }
        }
        self.save()
    }
    pub fn kept(&self) -> &BTreeMap<String, Kept> { &self.file.kept }
    pub fn keep_off(&mut self, id: &str, k: Kept) -> std::io::Result<()> { self.file.kept.insert(id.into(), k); self.save() }
    pub fn allow(&mut self, id: &str) -> std::io::Result<()> { self.file.kept.remove(id); self.save() }
    pub fn came_back(&mut self, id: &str, now: u64) -> std::io::Result<()> {
        if let Some(k) = self.file.kept.get_mut(id) { k.times += 1; k.last = Some(now); }
        self.save()
    }
    /// Returns what is new since the last look.
    pub fn record_extensions(&mut self, list: Vec<Sighting>, now: u64) -> std::io::Result<Vec<String>> {
        // Before the very first look at the Mac there is nothing to compare with.
        if self.file.began.is_none() { return Ok(vec![]); }
        let first = !std::mem::replace(&mut self.file.extensions, true);
        let r = self.record(list, now, first);
        if first { self.save()?; }
        r
    }
    pub fn turned_off(&self) -> &[TurnedOff] { &self.file.off }
    pub fn removed(&self) -> &[Removed] { &self.file.removed }
    pub fn add_off(&mut self, t: TurnedOff) -> std::io::Result<()> {
        self.file.off.retain(|o| (&o.label, &o.app) != (&t.label, &t.app));
        self.file.off.push(t);
        self.save()
    }
    pub fn drop_off(&mut self, t: &TurnedOff) -> std::io::Result<()> {
        self.file.off.retain(|o| o != t);
        self.save()
    }
    pub fn add_removed(&mut self, r: Removed) -> std::io::Result<()> {
        self.file.removed.push(r);
        self.save()
    }
    /// Swaps an entry for what is still in the Trash, or drops it when nothing is.
    pub fn update_removed(&mut self, old: &Removed, rest: Removed) -> std::io::Result<()> {
        if let Some(i) = self.file.removed.iter().position(|r| r == old) {
            if rest.files.is_empty() { self.file.removed.remove(i); } else { self.file.removed[i] = rest; }
        }
        self.save()
    }
    pub fn first_seen(&self, id: &str) -> Option<u64> { self.file.seen.get(id).map(|s| s.first_seen) }
    pub fn changed(&self, id: &str) -> Option<&'static str> {
        let s = self.file.seen.get(id)?;
        if s.maker_changed { Some("its maker changed") } else if s.setup_changed { Some("what it starts changed") } else { None }
    }
    pub fn began(&self) -> Option<u64> { self.file.began }
    pub fn is_new(&self, id: &str) -> bool { self.file.seen.get(id).is_some_and(|s| !s.known) }
    pub fn arrivals(&self) -> Vec<(&String, &Seen)> {
        let mut v: Vec<_> = self.file.seen.iter().filter(|(_, s)| !s.known).collect();
        v.sort_by_key(|(_, s)| std::cmp::Reverse(s.first_seen));
        v
    }

    /// The first call is the baseline, so it must cover both running apps and startup items.
    /// Later calls return the ids that are new or whose maker changed.
    /// `expected` is for the first full list, whose entries were there all along.
    pub fn record(&mut self, list: Vec<Sighting>, now: u64, expected: bool) -> std::io::Result<Vec<String>> {
        let baseline = self.file.began.is_none();
        let mut added = false;
        let mut fresh = vec![];
        for s in list {
            if let (Some(old), Some(new)) = (self.file.seen.get_mut(&s.id), &s.setup) {
                if old.setup.as_ref().is_some_and(|o| o != new) {
                    old.known = false;
                    old.setup_changed = true;
                    old.familiar = None;
                    old.first_seen = now;
                    fresh.push(s.id.clone());
                }
                added |= old.setup.as_ref() != Some(new);
                old.setup = Some(new.clone());
            }
            match (self.file.seen.get_mut(&s.id), s.maker) {
                (Some(old), Some(m)) if old.maker != m => {
                    old.maker = m;
                    old.verified = s.verified;
                    old.known = false;
                    old.maker_changed = true;
                    old.familiar = None;
                    old.first_seen = now;
                    if fresh.last() != Some(&s.id) { fresh.push(s.id); }
                }
                (Some(_), _) => {}
                (None, m) => {
                    self.file.seen.insert(s.id.clone(), Seen {
                        name: s.name, path: s.path, maker: m.unwrap_or_default(), verified: s.verified,
                        first_seen: now, known: baseline || expected, maker_changed: false, setup: s.setup, setup_changed: false, familiar: None,
                    });
                    added = true;
                    if !baseline && !expected { fresh.push(s.id); }
                }
            }
        }
        if baseline { self.file.began = Some(now); }
        if baseline || added || !fresh.is_empty() { self.save()?; }
        Ok(fresh)
    }
    pub fn mark_known(&mut self, ids: &[String]) -> std::io::Result<()> {
        for i in ids {
            if let Some(s) = self.file.seen.get_mut(i) { (s.known, s.maker_changed, s.setup_changed) = (true, false, false); }
        }
        self.save()
    }
    /// Keeps something out of the way for as long as `why` stays the same. None brings it back.
    pub fn set_familiar(&mut self, id: &str, why: Option<String>) -> std::io::Result<()> {
        if let Some(s) = self.file.seen.get_mut(id) { s.familiar = why; }
        self.save()
    }
    pub fn familiar(&self, id: &str) -> Option<&str> { self.file.seen.get(id)?.familiar.as_deref() }
    fn save(&self) -> std::io::Result<()> {
        if let Some(d) = self.path.parent() { std::fs::create_dir_all(d)?; }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.file)?)?;
        std::fs::rename(tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(id: &str, maker: &str) -> Sighting {
        Sighting { id: id.into(), name: id.into(), path: None, maker: Some(maker.into()), verified: true, setup: None }
    }
    #[test]
    fn baseline_then_arrivals_then_maker_change() {
        let p = std::env::temp_dir().join(format!("lc-history-{}.json", std::process::id()));
        let mut h = History::open(p.clone(), 1);
        assert!(h.record(vec![s("a", "Dev")], 1, false).unwrap().is_empty());
        assert_eq!(h.record(vec![s("a", "Dev"), s("b", "Dev")], 2, false).unwrap(), ["b"]);
        let mut h = History::open(p.clone(), 3);
        assert!(h.is_new("b"));
        h.mark_known(&["b".into()]).unwrap();
        assert!(!h.is_new("b"));
        assert_eq!(h.record(vec![s("a", "Other")], 4, false).unwrap(), ["a"]);
        assert!(h.record(vec![s("c", "Dev")], 5, true).unwrap().is_empty());
        assert!(!h.is_new("c"));
        let run = |x: &str| vec![Sighting { setup: Some(x.into()), ..s("a", "Other") }];
        assert!(h.record(run("one"), 6, false).unwrap().is_empty()); // The first look at its setup.
        h.set_familiar("a", Some("why".into())).unwrap();
        assert_eq!(h.familiar("a"), Some("why"));
        assert_eq!(h.record(run("two"), 7, false).unwrap(), ["a"]);
        assert_eq!(h.familiar("a"), None); // A change brings it back.
        assert_eq!(h.changed("a"), Some("its maker changed"));
        h.mark_known(&["a".into()]).unwrap();
        assert_eq!(h.changed("a"), None);
        assert!(h.record(run("two"), 8, false).unwrap().is_empty());
        std::fs::remove_file(p).unwrap();
    }
}
