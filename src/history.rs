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
}

pub struct Sighting {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    /// None when the maker can't be read right now, for example because the file is gone.
    pub maker: Option<String>,
    pub verified: bool,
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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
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
            match (self.file.seen.get_mut(&s.id), s.maker) {
                (Some(old), Some(m)) if old.maker != m => {
                    old.maker = m;
                    old.verified = s.verified;
                    old.known = false;
                    old.maker_changed = true;
                    old.first_seen = now;
                    fresh.push(s.id);
                }
                (Some(_), _) => {}
                (None, m) => {
                    self.file.seen.insert(s.id.clone(), Seen {
                        name: s.name, path: s.path, maker: m.unwrap_or_default(), verified: s.verified,
                        first_seen: now, known: baseline || expected, maker_changed: false,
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
            if let Some(s) = self.file.seen.get_mut(i) { s.known = true; }
        }
        self.save()
    }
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
        Sighting { id: id.into(), name: id.into(), path: None, maker: Some(maker.into()), verified: true }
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
        std::fs::remove_file(p).unwrap();
    }
}
