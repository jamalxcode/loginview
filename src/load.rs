//! A week of memory and processor use, by the hour. It only covers the time Login Control was open.
use crate::grouping::Group;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const HOURS: u64 = 7 * 24;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Hour { n: u32, cpu: f64, memory: f64, peak: u64 }
#[derive(Clone, Default, Serialize, Deserialize)]
struct Track { name: String, system: bool, hours: BTreeMap<u64, Hour> }
#[derive(Default, Serialize, Deserialize)]
pub struct Load { watched: BTreeMap<u64, u32>, tracks: BTreeMap<String, Track> }

/// What one app used over the week.
#[derive(Clone, Debug, PartialEq)]
pub struct Week {
    pub id: String,
    pub name: String,
    pub system: bool,
    /// Averaged over all the time watched, so an app that rarely runs scores low.
    pub cpu: f64,
    /// Averaged over the time it was running.
    pub memory: u64,
    pub peak: u64,
    /// How much of the time watched it was running, from 0 to 1.
    pub share: f64,
    /// Average processor use for each of the last seven days, today last. None when nothing was watched that day.
    pub days: [Option<f64>; 7],
}

impl Load {
    pub fn open(home: &str) -> Self { std::fs::read(file(home)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn save(&self, home: &str) { if let Ok(b) = serde_json::to_vec(self) { let _ = crate::insight::write(home, "load.json", &b); } }
    pub fn add(&mut self, groups: &[Group], now: u64) {
        let h = now / 3600;
        *self.watched.entry(h).or_default() += 1;
        for g in groups {
            let (cpu, memory) = (g.cpu(), g.memory());
            // Hundreds of parts of macOS sit idle. Leaving those out keeps the file small and changes the averages by next to nothing.
            if g.is_system && cpu < 1.0 { continue; }
            let t = self.tracks.entry(g.id.clone()).or_default();
            (t.name, t.system) = (g.name.clone(), g.is_system);
            let x = t.hours.entry(h).or_default();
            x.n += 1;
            x.cpu += cpu;
            x.memory += memory as f64;
            x.peak = x.peak.max(memory);
        }
        let old = h.saturating_sub(HOURS);
        self.watched.retain(|k, _| *k > old);
        for t in self.tracks.values_mut() { t.hours.retain(|k, _| *k > old); }
        self.tracks.retain(|_, t| !t.hours.is_empty());
    }
    pub fn weeks(&self, now: u64) -> Vec<Week> {
        let all: u32 = self.watched.values().sum();
        let h = now / 3600;
        self.tracks.iter().map(|(id, t)| {
            let n: u32 = t.hours.values().map(|x| x.n).sum();
            let days = std::array::from_fn(|d| {
                // Days counted back from this hour, so they don't depend on the time zone.
                let inside = |k: &u64| (h.saturating_sub(*k) / 24) as usize == 6 - d;
                let w: u32 = self.watched.iter().filter(|(k, _)| inside(k)).map(|x| x.1).sum();
                (w > 0).then(|| t.hours.iter().filter(|(k, _)| inside(k)).map(|x| x.1.cpu).sum::<f64>() / w as f64)
            });
            Week { id: id.clone(), name: t.name.clone(), system: t.system, cpu: t.hours.values().map(|x| x.cpu).sum::<f64>() / all.max(1) as f64,
                   memory: (t.hours.values().map(|x| x.memory).sum::<f64>() / n.max(1) as f64) as u64, peak: t.hours.values().map(|x| x.peak).max().unwrap_or(0), share: n as f64 / all.max(1) as f64, days }
        }).collect()
    }
    /// Hours in which anything was recorded.
    pub fn hours(&self) -> usize { self.watched.len() }
}
fn file(home: &str) -> std::path::PathBuf { std::path::PathBuf::from(home).join("Library/Application Support/Login Control/load.json") }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::Proc;
    fn g(id: &str, cpu: f64, memory: u64) -> Group {
        Group { id: id.into(), name: id.into(), app: None, label: None, path: String::new(), is_system: false,
                procs: vec![Proc { pid: 9, ppid: 1, uid: 501, started: String::new(), epoch: 0, paused: false, path: "/x".into(), cpu, memory }] }
    }
    #[test]
    fn averages_over_the_time_watched_and_forgets_after_a_week() {
        let mut l = Load::default();
        let t = 1_000 * 3600;
        l.add(&[g("busy", 50.0, 100), g("rare", 80.0, 10)], t);
        l.add(&[g("busy", 30.0, 300)], t + 25 * 3600);
        let w = l.weeks(t + 25 * 3600);
        let of = |id: &str| w.iter().find(|w| w.id == id).unwrap();
        assert_eq!((of("busy").cpu, of("busy").memory, of("busy").peak, of("busy").share), (40.0, 200, 300, 1.0));
        assert_eq!((of("rare").cpu, of("rare").memory, of("rare").share), (40.0, 10, 0.5));
        assert_eq!((of("busy").days[6], of("busy").days[5], of("busy").days[4]), (Some(30.0), Some(50.0), None));
        l.add(&[g("busy", 1.0, 1)], t + 170 * 3600);
        assert!(!l.weeks(t + 170 * 3600).iter().any(|w| w.id == "rare"));
        assert_eq!(l.hours(), 2);
    }
}
