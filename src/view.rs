//! What each list and the inspector say. No AppKit here, so wording and rules stay in one place.
use lccore::actions::{self, OffBy};
use lccore::grouping::{self, Group};
use lccore::history::History;
use lccore::maker::{Maker, Trust};
use lccore::startup::{Item, Kind};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section { Running, Startup, New, Undo }
pub const SECTIONS: [(Section, &str, &str); 4] = [
    (Section::Running, "Running Now", "bolt"),
    (Section::Startup, "Starts at Login", "power"),
    (Section::New, "Just Appeared", "sparkles"),
    (Section::Undo, "Off & Removed", "arrow.uturn.backward"),
];

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub kind: String,
    pub maker: String,
    pub status: String,
    pub notes: String,
    pub memory: Option<u64>,
    pub cpu: Option<f64>,
    pub date: Option<i64>,
}

/// (identifier, title, width). The name takes whatever room is left.
pub const COLUMNS: [(&str, &str, f64); 8] = [
    ("name", "Name", 180.0), ("kind", "Type", 150.0), ("maker", "Made By", 150.0), ("status", "Status", 70.0),
    ("notes", "Notes", 150.0), ("memory", "Memory", 88.0), ("cpu", "% CPU", 60.0), ("date", "Date", 110.0),
];
pub fn shows(s: Section, col: &str) -> bool {
    match s {
        Section::Running => !matches!(col, "kind" | "status"),
        Section::Startup => matches!(col, "name" | "kind" | "maker" | "status" | "notes"),
        Section::New => matches!(col, "name" | "kind" | "maker" | "date"),
        Section::Undo => matches!(col, "name" | "kind" | "date"),
    }
}
pub fn date_title(s: Section) -> &'static str {
    match s { Section::Running => "Running Since", Section::New => "First Seen", _ => "Date" }
}

#[derive(Default)]
pub struct Data {
    pub groups: Vec<Group>,
    pub items: Vec<Item>,
    pub makers: HashMap<String, Maker>,
}

pub fn bytes(b: u64) -> String {
    let m = b as f64 / 1_048_576.0;
    if m >= 1024.0 { format!("{:.1} GB", m / 1024.0) } else if m >= 10.0 { format!("{m:.0} MB") } else if m >= 1.0 { format!("{m:.1} MB") } else { format!("{} KB", b.div_ceil(1024)) }
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::LoginApp => "Opens at login",
        Kind::Helper => "Hidden login helper",
        Kind::Agent => "Background agent",
        Kind::Daemon => "System-wide service",
        Kind::Tasks => "Background tasks",
        Kind::Cron => "Scheduled command",
        Kind::Leftover => "Leftover helper file",
    }
}
pub fn is_apple(i: &Item) -> bool {
    i.label.as_ref().is_some_and(|l| l.starts_with("com.apple.")) || i.subject().is_some_and(grouping::is_system_path)
}

fn notes(new: bool, maker: Option<&Maker>, path: &str, root: bool) -> String {
    let mut n = vec![];
    if new { n.push("New"); }
    match maker.map(|m| m.trust) {
        Some(Trust::Unsigned | Trust::SelfSigned) => n.push("No verified maker"),
        Some(Trust::Missing) => n.push("File missing"),
        _ => {}
    }
    if grouping::is_hidden(path) { n.push("Hidden folder"); }
    if root { n.push("Full system access"); }
    n.join(", ")
}

impl Data {
    pub fn running(&self, i: &Item) -> Option<&Group> {
        self.groups.iter().find(|g| !g.is_system && !grouping::items_for(g, std::slice::from_ref(i)).is_empty())
    }
    fn status(&self, i: &Item) -> &'static str {
        if !i.enabled { "Off" } else if self.running(i).is_some() { "Running" } else { "On" }
    }
    pub fn rows(&self, s: Section, h: &History, apple: bool, search: &str) -> Vec<Row> {
        let maker = |id: &str| self.makers.get(id).map(|m| m.name.clone()).unwrap_or_default();
        let mut rows: Vec<Row> = match s {
            Section::Running => self.groups.iter().filter(|g| apple || !g.is_system).map(|g| {
                let path = g.app.as_ref().unwrap_or(&g.path);
                let mut note = if g.is_system { "Part of macOS".into() } else { notes(h.is_new(&g.id), self.makers.get(&g.id), path, g.runs_as_root()) };
                if g.paused() { note = if note.is_empty() { "Paused".into() } else { format!("Paused, {note}") }; }
                Row { id: g.id.clone(), name: g.name.clone(), icon: path.clone(), maker: if g.is_system { "Apple".into() } else { maker(&g.id) },
                      notes: note, memory: Some(g.memory()), cpu: Some(g.cpu()), date: Some(g.since()), ..Default::default() }
            }).collect(),
            Section::Startup => self.items.iter().filter(|i| apple || !is_apple(i)).map(|i| {
                let path = i.subject().unwrap_or("");
                Row { id: i.id.clone(), name: i.name.clone(), icon: path.into(), kind: kind_name(i.kind).into(), maker: maker(&i.id),
                      status: self.status(i).into(), notes: notes(h.is_new(&i.id), self.makers.get(&i.id), path, i.kind == Kind::Daemon), ..Default::default() }
            }).collect(),
            Section::New => h.arrivals().into_iter().map(|(id, a)| {
                let ran = ["app:", "job:", "path:"].iter().any(|p| id.starts_with(p));
                Row { id: id.clone(), name: a.name.clone(), icon: a.path.clone().unwrap_or_default(),
                      kind: if a.maker_changed { "Its maker changed" } else if ran { "First seen running" } else { "Added to startup" }.into(),
                      maker: self.makers.get(id).map(|m| m.name.clone()).unwrap_or_else(|| a.maker.clone()),
                      date: Some(a.first_seen as i64), ..Default::default() }
            }).collect(),
            Section::Undo => {
                let off = h.turned_off().iter().enumerate().map(|(n, t)| Row {
                    id: format!("off:{n}"), name: t.name.clone(), kind: "Turned off".into(), date: Some(t.date as i64),
                    icon: t.app.clone().or_else(|| t.plist.clone()).unwrap_or_default(), ..Default::default() });
                let gone = h.removed().iter().enumerate().map(|(n, r)| Row {
                    id: format!("gone:{n}"), name: r.name.clone(), date: Some(r.date as i64),
                    kind: format!("In the Trash, {}", count(r.files.len(), "item")),
                    icon: r.files.first().map(|f| f.1.clone()).unwrap_or_default(), ..Default::default() });
                off.chain(gone).collect()
            }
        };
        let q = search.to_lowercase();
        rows.retain(|r| q.is_empty() || [&r.name, &r.maker, &r.icon, &r.notes, &r.kind].iter().any(|t| t.to_lowercase().contains(&q)));
        rows
    }
}

pub fn count(n: usize, what: &str) -> String {
    match (n, what) { (1, w) => format!("1 {w}"), (n, "process") => format!("{n} processes"), (n, w) => format!("{n} {w}s") }
}

pub fn sort(rows: &mut [Row], key: &str, up: bool) {
    let none = |_: i64| String::new();
    rows.sort_by(|a, b| {
        let o = match key {
            "memory" => a.memory.cmp(&b.memory),
            "cpu" => a.cpu.partial_cmp(&b.cpu).unwrap_or(std::cmp::Ordering::Equal),
            "date" => a.date.cmp(&b.date),
            _ => cell(a, key, &none).to_lowercase().cmp(&cell(b, key, &none).to_lowercase()),
        };
        (if up { o } else { o.reverse() }).then_with(|| a.id.cmp(&b.id))
    });
}
pub fn cell(r: &Row, key: &str, date: &dyn Fn(i64) -> String) -> String {
    match key {
        "name" => r.name.clone(),
        "kind" => r.kind.clone(),
        "maker" => r.maker.clone(),
        "status" => r.status.clone(),
        "notes" => r.notes.clone(),
        "memory" => r.memory.map(bytes).unwrap_or_default(),
        "cpu" => r.cpu.map(|c| format!("{c:.1}")).unwrap_or_default(),
        _ => r.date.map(date).unwrap_or_default(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { Stop, KeepOff, Pause, Resume, Force, Uninstall, TurnOff, Settings, Known, Reveal, TurnOn, PutBack, FullList }
impl Act {
    pub const ALL: [Act; 13] = [Act::Stop, Act::KeepOff, Act::Pause, Act::Resume, Act::Force, Act::Uninstall, Act::TurnOff,
                                Act::Settings, Act::Known, Act::Reveal, Act::TurnOn, Act::PutBack, Act::FullList];
    pub fn title(self) -> &'static str {
        match self {
            Act::Stop => "Stop",
            Act::KeepOff => "Stop and Keep Off",
            Act::Pause => "Pause…",
            Act::Resume => "Resume",
            Act::Force => "Force Stop…",
            Act::Uninstall => "Uninstall…",
            Act::TurnOff => "Don’t Start Automatically",
            Act::Settings => "Open System Settings",
            Act::Known => "I Recognise This",
            Act::Reveal => "Show in Finder",
            Act::TurnOn => "Turn On",
            Act::PutBack => "Put Back",
            Act::FullList => "Get Full List…",
        }
    }
    pub fn help(self) -> &'static str {
        match self {
            Act::Stop => "Asks it to quit. It may start again by itself.",
            Act::KeepOff => "Quits it and turns off what starts it. You can undo this.",
            Act::Pause => "Freezes it in place until you resume it.",
            Act::Resume => "Continues from where it was frozen.",
            Act::Force => "Ends it at once. Unsaved work is lost.",
            Act::Uninstall => "Lists its files first. Nothing moves until you agree.",
            Act::TurnOff => "You can turn it back on later.",
            Act::Settings => "Opens Login Items & Extensions.",
            Act::Known => "Stops marking it as new.",
            Act::Reveal => "",
            Act::TurnOn => "If it doesn’t start right away, it will at the next login.",
            Act::PutBack => "Moves its files back from the Trash.",
            Act::FullList => "macOS asks for Touch ID or your password each time.",
        }
    }
}

#[derive(Default, PartialEq, Debug)]
pub struct Info {
    pub title: String,
    pub facts: Vec<(&'static str, String)>,
    pub note: String,
    pub acts: Vec<Act>,
    pub path: Option<String>,
}

/// What the inspector says in Starts at Login when nothing is selected.
pub fn full_list_info(h: &History, date: &dyn Fn(i64) -> String) -> Info {
    Info {
        title: "Full List".into(),
        facts: vec![("Last loaded", h.full().map_or("Never".into(), |f| date(f.0 as i64)))],
        note: "Background agents and helpers are always up to date. The apps in Open at Login only show after you load the full list from macOS.".into(),
        acts: vec![Act::FullList, Act::Settings],
        path: None,
    }
}

pub fn info(d: &Data, h: &History, id: &str, date: &dyn Fn(i64) -> String) -> Option<Info> {
    let maker = |id: &str| d.makers.get(id).map(|m| match &m.team { Some(t) => format!("{} ({t})", m.name), None => m.name.clone() });
    let mut i = Info::default();
    if let Some(g) = d.groups.iter().find(|g| g.id == id) {
        i.title = g.name.clone();
        i.path = Some(g.app.clone().unwrap_or_else(|| g.path.clone()));
        i.facts.push(("Made by", if g.is_system { "Apple".into() } else { maker(id).unwrap_or_default() }));
        i.facts.push(("Running since", date(g.since())));
        i.facts.push(("Using", format!("{}, {}", bytes(g.memory()), count(g.procs.len(), "process"))));
        let others = g.others();
        if !others.is_empty() {
            let mut t = others.iter().take(8).copied().collect::<Vec<_>>().join("\n");
            if others.len() > 8 { t += &format!("\nand {} more", others.len() - 8); }
            i.facts.push(("Also running under it", t));
        }
        let starts = grouping::items_for(g, &d.items);
        let on: Vec<&str> = starts.iter().filter(|s| s.enabled).map(|s| kind_name(s.kind)).collect();
        i.facts.push(("Starts by itself", if starts.is_empty() && h.full().is_none() { "Not that I can see. Get the full list in Starts at Login to be sure.".into() } else if starts.is_empty() { "No".into() } else if on.is_empty() { "Turned off".into() } else { on.join("\n") }));
        if actions::protected(g) {
            i.note = if g.is_system { "This is part of macOS, so it’s locked." } else { "This is Login Control itself." }.into();
        } else {
            i.acts.push(Act::Stop);
            if !actions::switchable(g, &d.items).is_empty() { i.acts.push(Act::KeepOff); }
            i.acts.push(if g.procs.iter().any(|p| p.paused) { Act::Resume } else { Act::Pause });
            i.acts.extend([Act::Force, Act::Uninstall]);
        }
    } else if let Some(s) = d.items.iter().find(|s| s.id == id) {
        i.title = s.name.clone();
        i.path = s.plist.clone().or_else(|| s.subject().map(str::to_string));
        i.facts.push(("Type", kind_name(s.kind).into()));
        if let Some(m) = maker(id) { i.facts.push(("Made by", m)); }
        if let Some(a) = &s.app { i.facts.push(("Belongs to", grouping::app_name(a))); }
        i.facts.push(("Status", match d.status(s) { "On" => "On, not running now", "Running" => "On and running", x => x }.into()));
        if s.always_restarts { i.facts.push(("If it stops", "Can restart by itself".into())); }
        if let Some(n) = s.every_seconds { i.facts.push(("Runs every", if n % 60 == 0 { format!("{} min", n / 60) } else { format!("{n} sec") })); }
        if is_apple(s) {
            i.note = "This is part of macOS, so it’s locked.".into();
        } else {
            match actions::off_by(s) {
                OffBy::Launchd | OffBy::LoginList if s.enabled => i.acts.push(Act::TurnOff),
                OffBy::SystemSettings => i.note = "macOS only lets you change this one in System Settings.".into(),
                OffBy::Nothing if s.kind == Kind::Cron => i.note = "This is a line in your crontab. Edit it with “crontab -e” in Terminal.".into(),
                OffBy::Nothing => i.note = "I can’t see anything that still uses this file.".into(),
                _ => {}
            }
            if s.kind != Kind::Cron { i.acts.push(Act::Uninstall); }
            if !matches!(s.kind, Kind::Cron | Kind::Leftover) { i.acts.push(Act::Settings); }
        }
    } else if let Some((_, a)) = h.arrivals().into_iter().find(|(k, _)| *k == id) {
        i.title = a.name.clone();
        i.path = a.path.clone();
        i.facts.push(("Made by", a.maker.clone()));
        i.note = "It isn’t running or set to start right now.".into();
    } else if let Some(t) = id.strip_prefix("off:").and_then(|n| h.turned_off().get(n.parse::<usize>().ok()?)) {
        i.title = t.name.clone();
        i.path = t.app.clone().or_else(|| t.plist.clone());
        i.facts.push(("Turned off", date(t.date as i64)));
        i.acts.push(Act::TurnOn);
    } else if let Some(r) = id.strip_prefix("gone:").and_then(|n| h.removed().get(n.parse::<usize>().ok()?)) {
        i.title = r.name.clone();
        i.facts.push(("Removed", date(r.date as i64)));
        i.facts.push(("Files", r.files.iter().map(|f| f.0.clone()).collect::<Vec<_>>().join("\n")));
        i.acts.push(Act::PutBack);
    } else {
        return None;
    }
    if let Some(s) = h.first_seen(id) { i.facts.push(("First seen here", date(s as i64))); }
    if let Some(p) = i.path.clone() {
        i.facts.push(("Where", p));
        i.acts.push(Act::Reveal);
    }
    if h.is_new(id) { i.acts.insert(0, Act::Known); }
    Some(i)
}
