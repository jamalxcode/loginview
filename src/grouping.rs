//! Turns hundreds of processes into the apps and jobs a person would recognise.
use crate::procs::Proc;
use crate::startup::{Item, Kind};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub app: Option<String>,
    pub label: Option<String>,
    pub path: String,
    pub is_system: bool,
    pub procs: Vec<Proc>,
}

impl Group {
    pub fn memory(&self) -> u64 { self.procs.iter().map(|p| p.memory).sum() }
    pub fn cpu(&self) -> f64 { self.procs.iter().map(|p| p.cpu).sum() }
    /// Other people's programs running as part of this group.
    pub fn others(&self) -> Vec<&str> {
        let Some(app) = &self.app else { return vec![] };
        let mut v: Vec<&str> = self.procs.iter().map(|p| p.path.as_str()).filter(|p| !p.starts_with(app.as_str()) && !is_system_path(p)).collect();
        v.sort();
        v.dedup();
        v
    }
    pub fn paused(&self) -> bool { !self.procs.is_empty() && self.procs.iter().all(|p| p.paused) }
    pub fn since(&self) -> i64 { self.procs.iter().map(|p| p.epoch).min().unwrap_or(0) }
    pub fn runs_as_root(&self) -> bool { self.procs.iter().min_by_key(|p| (p.epoch, p.pid)).is_some_and(|p| p.uid == 0) }
}

pub fn outer_app(path: &str) -> Option<String> {
    let mut built = String::new();
    for c in path.split('/').filter(|c| !c.is_empty()) {
        built.push('/');
        built.push_str(c);
        if c.ends_with(".app") {
            return Some(built);
        }
    }
    None
}

pub fn app_name(app: &str) -> String {
    app.rsplit('/').next().unwrap_or(app).trim_end_matches(".app").to_string()
}

pub fn is_system_path(p: &str) -> bool {
    if !p.starts_with('/') {
        return true; // kernel-level names with no file path
    }
    !p.starts_with("/usr/local/")
        && ["/System/", "/usr/", "/bin/", "/sbin/", "/Library/Apple/"].iter().any(|s| p.starts_with(s))
}

/// Dot folders are hidden in Finder, and temp folders are an odd place to run from.
pub fn is_hidden(p: &str) -> bool {
    p.split('/').any(|c| c.starts_with('.')) || p.starts_with("/tmp/") || p.starts_with("/private/tmp/")
}

/// Stops an updated copy in a new version folder from looking like a new arrival.
pub fn stable(p: &str) -> String {
    let versioned = |c: &str| {
        let v = c.strip_prefix('v').unwrap_or(c);
        let dotted = v.contains('.') && v.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let hash = c.len() >= 12 && c.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        dotted || hash
    };
    p.split('/').map(|c| if versioned(c) { "*" } else { c }).collect::<Vec<_>>().join("/")
}

/// Startup items that belong to a running group.
pub fn items_for<'a>(g: &Group, items: &'a [Item]) -> Vec<&'a Item> {
    items.iter().filter(|i| {
        !matches!(i.kind, Kind::Leftover | Kind::Cron)
            && ((g.app.is_some() && g.app == i.app)
                || (g.label.is_some() && g.label == i.label)
                || i.program.as_ref().is_some_and(|p| g.procs.iter().any(|x| &x.path == p)))
    }).collect()
}

/// `jobs` maps process numbers to launchd labels.
pub fn group(procs: &[Proc], jobs: &HashMap<i32, String>, home: &str, same_maker: &dyn Fn(&str, &str) -> bool) -> Vec<Group> {
    let by_pid: HashMap<i32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let user_apps = format!("{home}/Applications/");
    let real_app = |p: &Proc| if is_system_path(&p.path) { None } else { outer_app(&p.path) };
    let installed = |a: &String| a.starts_with("/Applications/") || a.starts_with(&user_apps);

    let mut groups: HashMap<String, Group> = HashMap::new();
    for p in procs {
        // Helpers and scripts belong to whatever started them.
        let (mut app, mut label) = (None, None);
        let mut cur = Some(p);
        // A separate app from another maker must not hide inside the app that launched it.
        let stranger = |a: &str| real_app(p).is_some_and(|own| own != a && !same_maker(&own, a));
        for _ in 0..12 {
            let Some(c) = cur.filter(|c| c.pid > 1) else { break };
            if let Some(a) = real_app(c).filter(installed) {
                if stranger(&a) { break; }
                app = Some(a);
                break;
            }
            if let Some(j) = jobs.get(&c.pid).filter(|j| !j.starts_with("com.apple.") && !j.starts_with("application.")) {
                label = Some(j.clone());
                break;
            }
            cur = by_pid.get(&c.ppid).copied();
        }
        if app.is_none() {
            app = real_app(p);
        }
        let is_system = app.is_none() && label.is_none() && is_system_path(&p.path);
        let id = match (&app, &label) {
            (Some(a), _) => format!("app:{}", stable(a)),
            (None, Some(l)) => format!("job:{l}"),
            _ => format!("path:{}", stable(&p.path)),
        };
        let name = app.as_deref().map(app_name).or_else(|| label.clone())
            .unwrap_or_else(|| p.path.rsplit('/').next().unwrap_or(&p.path).to_string());
        groups.entry(id.clone())
            .or_insert_with(|| Group { id, name, app, label, path: p.path.clone(), is_system, procs: vec![] })
            .procs.push(p.clone());
    }
    let mut out: Vec<Group> = groups.into_values().collect();
    for g in &mut out {
        if let Some(own) = g.procs.iter().find(|p| !is_system_path(&p.path)) {
            g.path = own.path.clone();
        }
        if g.label.is_none() {
            g.label = g.procs.iter().filter_map(|p| jobs.get(&p.pid)).find(|j| !j.starts_with("application.")).cloned();
        }
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.memory()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(pid: i32, ppid: i32, path: &str) -> Proc {
        Proc { pid, ppid, uid: 501, started: String::new(), epoch: 0, paused: false, path: path.into(), cpu: 0.0, memory: 0 }
    }
    #[test]
    fn scripts_belong_to_their_job() {
        let jobs = HashMap::from([(10, "my.runner".to_string())]);
        let g = group(&[p(10, 1, "/bin/bash"), p(11, 10, "/Users/x/node"), p(12, 1, "/usr/libexec/t")], &jobs, "/Users/x", &|_, _| false);
        let r = g.iter().find(|g| g.id == "job:my.runner").unwrap();
        assert_eq!(r.procs.len(), 2);
        assert!(!r.is_system);
        assert!(g.iter().find(|g| g.path == "/usr/libexec/t").unwrap().is_system);
    }
    #[test]
    fn helpers_join_their_app() {
        let g = group(&[p(10, 1, "/Applications/A.app/Contents/MacOS/A"), p(11, 10, "/Users/x/tool")], &HashMap::new(), "/Users/x", &|_, _| false);
        assert_eq!((g.len(), g[0].name.as_str()), (1, "A"));
    }
    #[test]
    fn a_strangers_app_does_not_hide_in_its_launcher() {
        let list = [p(10, 1, "/Applications/A.app/Contents/MacOS/A"), p(11, 10, "/Users/x/Odd.app/Contents/MacOS/Odd")];
        assert_eq!(group(&list, &HashMap::new(), "/Users/x", &|_, _| false).len(), 2);
        assert_eq!(group(&list, &HashMap::new(), "/Users/x", &|_, _| true).len(), 1);
    }
    #[test]
    fn version_folders_are_not_new() {
        assert_eq!(stable("/a/145.2.7632/U.app"), stable("/a/146.0.1/U.app"));
        assert_ne!(stable("/a/One/U.app"), stable("/a/Two/U.app"));
    }
}
