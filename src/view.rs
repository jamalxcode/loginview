//! What each list and the inspector say. No AppKit here, so wording and rules stay in one place.
use lccore::actions::{self, OffBy};
use lccore::grouping::{self, Group};
use lccore::history::{History, Kept};
use lccore::insight::{self, Access, Checks, Local, Quick, Usage, Scan, Seal, Signs, Subject, Verdict};
use lccore::online::{Advice, Suggestion};
use lccore::maker::{Maker, Trust};
use lccore::extensions::Extension;
use lccore::load::Week;
use lccore::orphans::Orphan;
use lccore::startup::{Item, Kind};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section { Running, Startup, New, Worth, Apps, Leftovers, Extensions, Week, Undo }
pub const SECTIONS: [(Section, &str, &str); 9] = [
    (Section::Running, "Running Now", "bolt"),
    (Section::Startup, "Starts at Login", "power"),
    (Section::New, "Just Appeared", "sparkles"),
    (Section::Worth, "Worth Removing", "lightbulb"),
    (Section::Apps, "All Apps", "square.grid.2x2"),
    (Section::Leftovers, "Leftovers", "shippingbox"),
    (Section::Extensions, "Browser Extensions", "puzzlepiece.extension"),
    (Section::Week, "Past Week", "chart.bar"),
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
    /// None while it's being checked, and for things that have nothing to check.
    pub verdict: Option<Verdict>,
    /// True until its first verdict is ready.
    pub checking: bool,
    pub opened: Option<i64>,
    pub size: Option<u64>,
    pub peak: Option<u64>,
    /// How much of the time it was running, from 0 to 1.
    pub share: Option<f64>,
}

/// (identifier, title, width). The name takes whatever room is left.
pub const COLUMNS: [(&str, &str, f64); 13] = [
    ("name", "Name", 150.0), ("verdict", "Verdict", 74.0), ("kind", "Type", 132.0), ("maker", "Made By", 112.0), ("status", "Status", 56.0),
    ("opened", "Last Opened", 78.0), ("size", "On Disk", 58.0), ("memory", "Memory", 62.0), ("cpu", "% CPU", 46.0),
    ("peak", "Peak Memory", 100.0), ("share", "Time Running", 100.0),
    ("notes", "Notes", 120.0), ("date", "Date", 110.0),
];
pub fn shows(s: Section, col: &str) -> bool {
    match s {
        Section::Running => !matches!(col, "kind" | "status" | "date" | "peak" | "share"),
        Section::Startup => matches!(col, "name" | "verdict" | "kind" | "maker" | "status" | "notes" | "opened" | "size"),
        Section::New => matches!(col, "name" | "verdict" | "kind" | "maker" | "date"),
        Section::Worth => matches!(col, "name" | "notes" | "size"),
        Section::Apps => matches!(col, "name" | "verdict" | "maker" | "status" | "opened" | "size" | "notes"),
        Section::Leftovers => matches!(col, "name" | "size" | "date" | "notes"),
        Section::Extensions => matches!(col, "name" | "kind" | "status" | "notes"),
        Section::Week => matches!(col, "name" | "memory" | "cpu" | "peak" | "share"),
        Section::Undo => matches!(col, "name" | "kind" | "date"),
    }
}
/// Titles and widths that differ from the usual ones.
pub fn title(s: Section, col: &str) -> Option<&'static str> {
    Some(match (s, col) { (Section::New, "date") => "First Seen", (Section::Leftovers, "date") => "Last Changed", (_, "date") => "Date", (Section::Worth, "notes") => "Why", (Section::Extensions, "notes") => "What It Can Do", (_, "notes") => "Notes",
        (Section::Extensions, "kind") => "Browser", (_, "kind") => "Type", (Section::Week, "memory") => "Avg. Memory", (_, "memory") => "Memory", (Section::Week, "cpu") => "Avg. % CPU", (_, "cpu") => "% CPU", _ => return None })
}
pub fn width(s: Section, col: &str) -> f64 {
    match (s, col) { (Section::Worth, "notes") => 430.0, (Section::Extensions, "notes") => 330.0, (Section::Week, "memory" | "cpu") => 100.0, (Section::Undo, "kind") => 260.0, (Section::Leftovers, "notes") => 330.0, (Section::Apps, "opened") => 96.0, (Section::Apps | Section::Worth | Section::Leftovers, "size") => 78.0, _ => COLUMNS.iter().find(|c| c.0 == col).map_or(100.0, |c| c.2) }
}
/// How each list is sorted until the person picks something else.
pub fn order(s: Section) -> (&'static str, bool) {
    match s { Section::Running | Section::Startup | Section::New => ("verdict", true), Section::Apps => ("opened", true), Section::Worth | Section::Leftovers => ("size", false), Section::Undo => ("date", false), Section::Extensions => ("kind", true), Section::Week => ("cpu", false) }
}

/// An installed app, whether or not it's running.
#[derive(Clone, Debug, PartialEq)]
pub struct App { pub path: String, pub maker: Maker }
impl App {
    /// The same identifier it has while running, so both lists mean the same thing.
    pub fn id(&self) -> String { format!("app:{}", grouping::stable(&self.path)) }
}
/// Stands for every file that's safe to call a leftover, as one suggestion.
pub const ALL_LEFTOVERS: &str = "left:*";

#[derive(Default)]
pub struct Data {
    pub groups: Vec<Group>,
    pub items: Vec<Item>,
    pub makers: HashMap<String, Maker>,
    /// By path, filled in by a background check.
    pub facts: HashMap<String, Quick>,
    /// By path, for the whole app a program belongs to.
    pub usage: HashMap<String, Usage>,
    pub apps: Vec<App>,
    pub orphans: Vec<Orphan>,
    pub extensions: Vec<Extension>,
    pub weeks: Vec<Week>,
    /// Whether the apps and leftovers have been looked through yet.
    pub searched: bool,
    /// Where this app is, so it never offers to remove itself.
    pub own: Option<String>,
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

/// Two months. Long enough that a holiday doesn't make everything look unused.
const LATELY: i64 = 60 * 24 * 3600;
/// Days since it was opened, when that's long ago. Without a date there's no hint, because a guess could cost someone a useful app.
fn stale(opened: Option<i64>, now: i64) -> Option<i64> { opened.map(|o| now - o).filter(|d| *d > LATELY).map(|d| d / 86_400) }
/// The app a row belongs to, or its own file. A helper inside an app is as useful as the app itself.
pub fn whole(d: &Data, id: &str) -> Option<String> {
    let p = subject(d, id)?.path;
    Some(grouping::outer_app(&p).unwrap_or(p))
}

/// Half a year without writing a single file, for an app macOS has no date for.
const SILENT: i64 = 180 * 24 * 3600;
fn silent(u: &Usage, now: i64) -> Option<i64> { if u.opened.is_some() { return None; } u.traced.map(|t| now - t).filter(|d| *d > SILENT).map(|d| d / 86_400) }

/// Everything one removal covers.
#[derive(Clone, Debug, Default)]
pub struct Target { pub name: String, pub app: Option<String>, pub items: Vec<Item>, pub group: Option<Group>, pub orphans: Vec<Orphan> }

/// A browser's own icon says most about where an extension lives.
fn browser_app(name: &str) -> String { format!("/Applications/{name}.app") }
fn abilities(e: &Extension, new: bool) -> String {
    let mut n: Vec<String> = vec![];
    if new { n.push("New".into()); }
    if e.from_store == Some(false) { n.push("Not from a store".into()); }
    if e.every_site { n.push("Reads every website".into()); } else if !e.sites.is_empty() { n.push(format!("Reads {}", count(e.sites.len(), "website"))); }
    n.extend(e.powers.iter().map(|p| capital(p)));
    n.join(", ")
}
/// Seven days as small bars, so a pattern shows at a glance.
fn bars(days: &[Option<f64>; 7]) -> String {
    let top = days.iter().flatten().fold(1.0f64, |a, b| a.max(*b));
    days.iter().map(|d| match d { None => '·', Some(v) => ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][((v / top * 7.0).round() as usize).min(7)] }).collect()
}
fn percent(v: f64) -> String { if v > 0.0 && v < 0.1 { "under 0.1".into() } else { format!("{v:.1}") } }

/// What Keep Off would watch for a row: its identifier while running, and how to recognise its startup items.
/// A helper inside an app has none of its own, because keeping it off would mean keeping the whole app off.
pub fn guard(d: &Data, id: &str) -> Option<(String, Kept)> {
    let new = |name: &str, app: Option<String>, label: Option<String>| Kept { name: name.into(), app, label, since: actions::now(), times: 0, last: None };
    if let Some(g) = d.groups.iter().find(|g| g.id == id) { return (!actions::protected(g)).then(|| (g.id.clone(), new(&g.name, g.app.clone(), g.label.clone().filter(|_| g.app.is_none())))); }
    if let Some(i) = d.items.iter().find(|i| i.id == id && !is_apple(i)) {
        return match (i.kind, &i.app, &i.label) {
            (Kind::LoginApp, Some(a), _) => Some((format!("app:{}", grouping::stable(a)), new(&i.name, Some(a.clone()), None))),
            (Kind::Agent | Kind::Daemon, None, Some(l)) => Some((format!("job:{l}"), new(&i.name, None, Some(l.clone())))),
            _ => None,
        };
    }
    let a = d.app(id).filter(|a| d.own.as_deref() != Some(&a.path))?;
    Some((id.into(), new(&grouping::app_name(&a.path), Some(a.path.clone()), None)))
}
/// Startup items a rule covers that are switched on and can be switched off without asking anyone.
pub fn relapsed<'a>(d: &'a Data, k: &Kept) -> Vec<&'a Item> {
    d.items.iter().filter(|i| i.enabled && i.kind != Kind::Daemon && actions::off_by(i) == OffBy::Launchd
        && ((k.label.is_some() && i.label == k.label) || (k.app.is_some() && i.app == k.app))).collect()
}

impl Data {
    fn icon(&self, id: &str) -> String {
        self.groups.iter().find(|g| g.id == id).map(|g| g.app.clone().unwrap_or(g.path.clone())).or_else(|| self.app(id).map(|a| a.path.clone())).unwrap_or_default()
    }
    pub fn app(&self, id: &str) -> Option<&App> { self.apps.iter().find(|a| a.id() == id) }
    fn maker(&self, id: &str) -> Option<&Maker> { self.makers.get(id).or_else(|| self.app(id).map(|a| &a.maker)) }
    fn likely(&self) -> Vec<&Orphan> { let now = actions::now() as i64; self.orphans.iter().filter(|o| o.likely(now)).collect() }
    fn orphans_of(&self, id: &str) -> Vec<&Orphan> {
        if id == ALL_LEFTOVERS { return self.likely(); }
        id.strip_prefix("left:").map(|n| self.orphans.iter().filter(|o| o.name == n).collect()).unwrap_or_default()
    }
    /// Apple's own apps and this one stay.
    fn removable_app(&self, a: &App) -> bool { a.maker.trust != Trust::Apple && self.own.as_deref() != Some(&a.path) }
    pub fn target(&self, id: &str) -> Option<Target> {
        let orphans: Vec<Orphan> = self.orphans_of(id).into_iter().cloned().collect();
        if !orphans.is_empty() { return Some(Target { name: if orphans.len() == 1 { orphans[0].name.clone() } else { "Leftovers".into() }, orphans, ..Default::default() }); }
        if let Some(g) = self.groups.iter().find(|g| g.id == id) {
            if actions::protected(g) { return None; }
            return Some(Target { name: g.name.clone(), app: g.app.clone(), items: grouping::items_for(g, &self.items).into_iter().cloned().collect(), group: Some(g.clone()), orphans });
        }
        if let Some(i) = self.items.iter().find(|i| i.id == id && !is_apple(i) && i.kind != Kind::Cron) {
            let items = match &i.app { Some(_) => self.items.iter().filter(|x| x.app == i.app).cloned().collect(), None => vec![i.clone()] };
            return Some(Target { name: i.app.as_deref().map(grouping::app_name).unwrap_or(i.name.clone()), app: i.app.clone(), items, group: self.running(i).filter(|g| !actions::protected(g)).cloned(), orphans });
        }
        let a = self.app(id).filter(|a| self.removable_app(a))?;
        Some(Target { name: grouping::app_name(&a.path), app: Some(a.path.clone()), items: self.items.iter().filter(|i| i.app.as_ref() == Some(&a.path)).cloned().collect(), group: None, orphans })
    }
    /// What could go, each with a reason that can be checked. Nothing gets in on a missing date alone.
    pub fn worth(&self, h: &History, now: i64) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![];
        for a in self.apps.iter().filter(|a| self.removable_app(a)) {
            let id = a.id();
            let suspicious = self.verdict(h, &id).filter(|v| v.0 == Verdict::Suspicious).map(|v| format!("Suspicious: {}", v.1.trim_end_matches('.')));
            let running = self.groups.iter().any(|g| g.id == id);
            let starts = self.items.iter().any(|i| i.enabled && i.app.as_ref() == Some(&a.path));
            let Some(u) = self.usage.get(&a.path) else { if let Some(w) = suspicious { out.push((id, w)); } continue };
            let idle = stale(u.opened, now).map(|d| format!("Not opened for {d} days{}", if running { ", but still running" } else if starts { ", but still starts at login" } else { "" }))
                .or_else(|| silent(u, now).filter(|_| !running && !starts).map(|d| format!("No sign of use for {d} days")));
            if let Some(w) = suspicious.or(idle) { out.push((id, w)); }
        }
        let extra: Vec<&String> = self.groups.iter().filter(|g| !actions::protected(g)).map(|g| &g.id).chain(self.items.iter().filter(|i| !is_apple(i)).map(|i| &i.id)).collect();
        for id in extra {
            if out.iter().any(|o| o.0 == *id) { continue; }
            if let Some((Verdict::Suspicious, why)) = self.verdict(h, id) { out.push((id.clone(), format!("Suspicious: {}", why.trim_end_matches('.')))); }
        }
        let left = self.likely().len();
        if left > 0 { out.push((ALL_LEFTOVERS.into(), format!("Files of {left} apps that are gone, unchanged for a month or more"))); }
        out
    }
    pub fn verdict(&self, h: &History, id: &str) -> Option<(Verdict, String)> {
        let s = subject(self, id)?;
        Some(insight::judge(&signs(self, h, id, &s, self.facts.get(&s.path)?))).map(sentence)
    }
    /// Everything that is the same program as `id`: what runs, and what starts it.
    pub fn same(&self, id: &str) -> Vec<String> {
        let mut all = vec![id.to_string()];
        all.extend(login_items(self, id).iter().map(|i| i.id.clone()));
        all.extend(self.items.iter().find(|i| i.id == id).and_then(|i| self.running(i)).map(|g| g.id.clone()));
        // What a startup item started may have ended already, but it was still noticed under this name.
        all.extend(self.items.iter().find(|i| i.id == id).and_then(|i| i.label.as_ref()).map(|l| format!("job:{l}")));
        all.sort();
        all.dedup();
        all
    }
    pub fn running(&self, i: &Item) -> Option<&Group> {
        self.groups.iter().find(|g| !g.is_system && !grouping::items_for(g, std::slice::from_ref(i)).is_empty())
    }
    fn status(&self, i: &Item) -> &'static str {
        if !i.enabled { "Off" } else if self.running(i).is_some() { "Running" } else { "On" }
    }
    pub fn rows(&self, s: Section, h: &History, apple: bool, search: &str) -> Vec<Row> {
        let maker = |id: &str| self.makers.get(id).map(|m| m.name.clone()).unwrap_or_default();
        let now = actions::now() as i64;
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
                let ext = id.starts_with("ext:");
                let ran = ["app:", "job:", "path:"].iter().any(|p| id.starts_with(p));
                Row { id: id.clone(), name: a.name.clone(), icon: a.path.clone().unwrap_or_default(),
                      kind: if a.maker_changed { "Its maker changed" } else if a.setup_changed { "What it starts changed" } else if ext { "Added to a browser" } else if ran { "First seen running" } else { "Added to startup" }.into(),
                      maker: self.makers.get(id).map(|m| m.name.clone()).unwrap_or_else(|| a.maker.clone()),
                      date: Some(a.first_seen as i64), ..Default::default() }
            }).collect(),
            Section::Worth => self.worth(h, now).into_iter().map(|(id, why)| {
                let t = self.target(&id).unwrap_or_default();
                let icon = t.app.clone().or_else(|| t.items.first().and_then(|i| i.subject().map(str::to_string))).or_else(|| t.orphans.first().and_then(|o| o.files.first()).map(|f| f.0.clone())).unwrap_or_default();
                let size = if t.orphans.is_empty() { None } else { Some(t.orphans.iter().map(Orphan::size).sum()) };
                Row { id, name: t.name, icon, notes: why, size, ..Default::default() }
            }).collect(),
            Section::Apps => self.apps.iter().filter(|a| apple || !a.path.ends_with("/Safari.app")).map(|a| {
                let id = a.id();
                let g = self.groups.iter().find(|g| g.id == id);
                let on = self.items.iter().any(|i| i.enabled && i.app.as_ref() == Some(&a.path));
                Row { name: grouping::app_name(&a.path), icon: a.path.clone(), maker: a.maker.name.clone(), status: if g.is_some() { "Running" } else if on { "At login" } else { "" }.into(),
                      notes: notes(h.is_new(&id), Some(&a.maker), &a.path, false), memory: g.map(Group::memory), id, ..Default::default() }
            }).collect(),
            Section::Leftovers => self.orphans.iter().map(|o| {
                let why = if o.maker_here { "Another app here may still use it" } else if o.active(now) { "Changed this month, so check first" } else { "Its app is gone" };
                Row { id: format!("left:{}", o.name), name: o.name.clone(), icon: o.files.first().map(|f| f.0.clone()).unwrap_or_default(), date: o.changed, size: Some(o.size()).filter(|s| *s > 0),
                      notes: format!("{why}, {}{}", count(o.files.len(), "item"), if o.unknown_size() { ", some not measured" } else { "" }), ..Default::default() }
            }).collect(),
            Section::Extensions => self.extensions.iter().map(|e| Row {
                id: e.id.clone(), name: e.name.clone(), icon: browser_app(&e.browser), kind: e.browser.clone(), status: match e.on { Some(true) => "On", Some(false) => "Off", None => "" }.into(),
                notes: abilities(e, h.is_new(&e.id)), ..Default::default() }).collect(),
            Section::Week => self.weeks.iter().filter(|w| apple || !w.system).map(|w| Row {
                id: w.id.clone(), name: w.name.clone(), icon: self.icon(&w.id), memory: Some(w.memory), cpu: Some(w.cpu), peak: Some(w.peak), share: (!w.system).then_some(w.share), ..Default::default() }).collect(),
            Section::Undo => {
                let off = h.turned_off().iter().enumerate().map(|(n, t)| Row {
                    id: format!("off:{n}"), name: t.name.clone(), kind: "Turned off".into(), date: Some(t.date as i64),
                    icon: t.app.clone().or_else(|| t.plist.clone()).unwrap_or_default(), ..Default::default() });
                let gone = h.removed().iter().enumerate().map(|(n, r)| Row {
                    id: format!("gone:{n}"), name: r.name.clone(), date: Some(r.date as i64),
                    kind: format!("In the Trash, {}", count(r.files.len(), "item")),
                    icon: r.files.first().map(|f| f.1.clone()).unwrap_or_default(), ..Default::default() });
                let kept = h.kept().iter().map(|(id, k)| Row {
                    id: format!("keep:{id}"), name: k.name.clone(), icon: k.app.clone().unwrap_or_default(), date: Some(k.last.unwrap_or(k.since) as i64),
                    kind: if k.times == 0 { "Kept off".into() } else { format!("Kept off, stopped {}", count(k.times as usize, "time")) }, ..Default::default() });
                kept.chain(off).chain(gone).collect()
            }
        };
        if matches!(s, Section::Running | Section::Startup | Section::Apps) {
            for r in rows.iter_mut().filter(|r| h.kept().contains_key(&r.id) || guard(self, &r.id).is_some_and(|g| h.kept().contains_key(&g.0))) { r.notes = if r.notes.is_empty() { "Kept off".into() } else { format!("Kept off, {}", r.notes) }; }
        }
        if matches!(s, Section::Running | Section::Startup | Section::New | Section::Apps | Section::Worth) {
            for r in rows.iter_mut().filter(|r| !r.id.starts_with("left:")) {
                if let Some(u) = whole(self, &r.id).and_then(|p| self.usage.get(&p)) {
                    (r.opened, r.size) = (u.opened, u.size);
                    if s != Section::Worth && stale(u.opened, now).is_some() { r.notes = if r.notes.is_empty() { "Not opened lately".into() } else { format!("Not opened lately, {}", r.notes) }; }
                }
                let Some((v, why)) = self.verdict(h, &r.id) else { r.checking = subject(self, &r.id).is_some(); continue };
                r.verdict = Some(v);
                if s != Section::Worth && v != Verdict::Trusted && h.familiar(&r.id) == Some(&why) { r.notes = if r.notes.is_empty() { "You know this".into() } else { format!("You know this, {}", r.notes) }; }
            }
        }
        let q = search.to_lowercase();
        rows.retain(|r| q.is_empty() || [&r.name, &r.maker, &r.icon, &r.notes, &r.kind].iter().any(|t| t.to_lowercase().contains(&q)));
        rows
    }
}

pub fn count(n: usize, what: &str) -> String {
    match (n, what) { (1, w) => format!("1 {w}"), (n, "process") => format!("{n} processes"), (n, w) => format!("{n} {w}s") }
}

/// Suspicious first, then what isn't known, then what is still being checked.
fn rank(r: &Row) -> u8 {
    match r.verdict { Some(Verdict::Suspicious) => 0, Some(Verdict::Unknown) => 1, None => 2, Some(Verdict::Trusted) => 3 }
}
pub fn sort(rows: &mut [Row], key: &str, up: bool) {
    if key == "verdict" {
        // Names don't change, so rows stay where they are while memory goes up and down.
        sort(rows, "name", true);
        rows.sort_by_key(|r| if up { rank(r) } else { 3 - rank(r) });
        return;
    }
    let none = |_: i64| String::new();
    // What isn't known goes last either way, so it can't pass for the oldest or the smallest.
    let blank = |r: &Row| match key { "opened" => r.opened.is_none(), "size" => r.size.is_none(), "share" => r.share.is_none(), _ => false };
    rows.sort_by(|a, b| {
        if blank(a) != blank(b) { return blank(a).cmp(&blank(b)); }
        let o = match key {
            "opened" => a.opened.cmp(&b.opened),
            "size" => a.size.cmp(&b.size),
            "peak" => a.peak.cmp(&b.peak),
            "share" => a.share.partial_cmp(&b.share).unwrap_or(std::cmp::Ordering::Equal),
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
        "verdict" => r.verdict.map(|v| format!("{v:?}")).unwrap_or_else(|| if r.checking { "Checking…".into() } else { String::new() }),
        "opened" => r.opened.map(date).unwrap_or_default(),
        "size" => r.size.map(bytes).unwrap_or_default(),
        "maker" => r.maker.clone(),
        "status" => r.status.clone(),
        "notes" => r.notes.clone(),
        "peak" => r.peak.map(bytes).unwrap_or_default(),
        "share" => r.share.map(|s| format!("{:.0}%", s * 100.0)).unwrap_or_default(),
        "memory" => r.memory.map(bytes).unwrap_or_default(),
        "cpu" => r.cpu.map(|c| format!("{c:.1}")).unwrap_or_default(),
        _ => r.date.map(date).unwrap_or_default(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { Guard, Allow, Browser, Discard, Names, Stop, KeepOff, Pause, Resume, Force, Uninstall, TurnOff, Settings, Known, Reveal, TurnOn, PutBack, FullList, Online, Ask, Identify, Forget }
impl Act {
    pub const ALL: [Act; 22] = [Act::Guard, Act::Allow, Act::Browser, Act::Discard, Act::Names, Act::Stop, Act::KeepOff, Act::Pause, Act::Resume, Act::Force, Act::Uninstall, Act::TurnOff, Act::Settings,
                                Act::Known, Act::Reveal, Act::TurnOn, Act::PutBack, Act::FullList, Act::Online, Act::Ask, Act::Identify, Act::Forget];
    pub fn title(self) -> &'static str {
        match self {
            Act::Guard => "Keep Off",
            Act::Allow => "Stop Keeping It Off",
            Act::Browser => "Manage in Browser",
            Act::Discard => "Move to Trash…",
            Act::Names => "Get App List…",
            Act::Stop => "Stop",
            Act::KeepOff => "Stop and Don’t Open at Login",
            Act::Pause => "Pause…",
            Act::Resume => "Resume",
            Act::Force => "Force Stop…",
            Act::Uninstall => "Uninstall…",
            Act::TurnOff => "Don’t Open at Login",
            Act::Settings => "Login Items Settings",
            Act::Known => "I Know This",
            Act::Reveal => "Show in Finder",
            Act::TurnOn => "Open at Login",
            Act::PutBack => "Put Back",
            Act::FullList => "Get Full List…",
            Act::Online => "Check Online",
            Act::Ask => "Ask Claude…",
            Act::Identify => "Read Its Maker…",
            Act::Forget => "Remove “I Know This”",
        }
    }
    pub fn help(self) -> &'static str {
        match self {
            Act::Guard => "Stops it now, and again whenever it comes back. It stays installed.",
            Act::Allow => "Lets it run again. It isn’t started for you.",
            Act::Browser => "Opens the browser’s own page for this extension, where you can turn it off or remove it.",
            Act::Discard => "Lists the files first. Nothing moves until you agree.",
            Act::Names => "Downloads Homebrew’s public list of Mac apps. Nothing about your Mac is sent.",
            Act::Stop => "Asks it to quit. It stays installed.",
            Act::KeepOff => "Quits it and turns off what starts it. It stays installed, and you can turn it back on.",
            Act::Pause => "Freezes it in place until you resume it.",
            Act::Resume => "Continues from where it was frozen.",
            Act::Force => "Ends it at once. Unsaved work is lost. It stays installed.",
            Act::Uninstall => "Lists its files first. Nothing moves until you agree.",
            Act::TurnOff => "It stays installed, and you can turn this back on.",
            Act::Settings => "Opens Login Items & Extensions in System Settings.",
            Act::Known => "Labels it so you remember you’ve checked it. It stays in the list, and the label goes if its maker, signature or setup changes.",
            Act::Reveal => "Shows its file in Finder.",
            Act::TurnOn => "Starts by itself again, at the next login if not right away.",
            Act::PutBack => "Moves its files back from the Trash.",
            Act::FullList => "macOS asks for Touch ID or your password each time.",
            Act::Online => "Looks up what it does, who runs the servers it uses and, with your key, whether virus scanners know it.",
            Act::Ask => "Shows you what will be sent first. Needs your own Claude key.",
            Act::Forget => "Takes the label off again.",
            Act::Identify => "macOS asks for Touch ID or your password once. Nothing is changed.",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Tone { #[default] Plain, Good, Warn, Bad, Dim }

/// One line in the inspector. `tip` holds the longer story.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Fact { pub label: &'static str, pub value: String, pub tip: String, pub tone: Tone }

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Switch { pub on: bool, pub usable: bool, pub caption: String }

#[derive(Default, PartialEq, Debug)]
pub struct Info {
    pub title: String,
    pub verdict: Option<(Verdict, String)>,
    pub about: String,
    pub login: Option<Switch>,
    pub guard: Option<Switch>,
    /// Stop and its relatives. They stay visible, greyed out, when nothing is running.
    pub run: Vec<Act>,
    pub running: bool,
    pub run_note: String,
    pub facts: Vec<Fact>,
    pub advice: String,
    pub note: String,
    pub acts: Vec<Act>,
    /// Shown last and apart, because it removes something.
    pub remove: Vec<Act>,
    /// Offered in menus only, because the switch covers it here.
    pub menu: Vec<Act>,
    pub path: Option<String>,
}
impl Info {
    fn fact(&mut self, label: &'static str, value: impl Into<String>) { self.full(label, value, "", Tone::Plain); }
    fn full(&mut self, label: &'static str, value: impl Into<String>, tip: impl Into<String>, tone: Tone) {
        let value = value.into();
        if !value.is_empty() { self.facts.push(Fact { label, value, tip: tip.into(), tone }); }
    }
    pub fn offers(&self, a: Act) -> bool { (self.running && self.run.contains(&a)) || [&self.acts, &self.remove, &self.menu].iter().any(|l| l.contains(&a)) }
    /// What Ask Claude sends, word for word. The home folder's name stays out of it.
    pub fn findings(&self, home: &str) -> String {
        let mut t = format!("Program: {}\n", self.title);
        if let Some((v, why)) = &self.verdict { t += &format!("Login Control’s own view: {v:?}. {why}\n"); }
        if !self.about.is_empty() { t += &format!("Description from a public app catalog: {}\n", self.about); }
        if let Some(l) = &self.login { t += &format!("Opens at login: {}\n", if l.on { "yes" } else { "not that is known" }); }
        for f in &self.facts { t += &format!("{}: {}{}\n", f.label, f.value.replace('\n', ", "), if f.tip.is_empty() { String::new() } else { format!(" ({})", f.tip.replace('\n', ", ")) }); }
        if home.is_empty() { t } else { t.replace(home, "~") }
    }
}

/// Everything found out about the selected program.
#[derive(Clone, Debug, PartialEq)]
pub struct Insight { pub local: Local, pub checks: Checks, pub advice: Option<Advice> }

/// What the inspector says when several things are selected.
pub fn several(d: &Data, h: &History, ids: &[String]) -> Info {
    let targets: Vec<Target> = ids.iter().filter_map(|i| d.target(i)).collect();
    let mut i = Info { title: format!("{} selected", count(ids.len(), "item")), ..Default::default() };
    let mut paths: Vec<String> = targets.iter().filter_map(|t| t.app.clone()).collect();
    paths.sort();
    paths.dedup();
    let known: Vec<u64> = paths.iter().filter_map(|p| d.usage.get(p)?.size).chain(targets.iter().flat_map(|t| &t.orphans).map(Orphan::size)).collect();
    if !known.is_empty() { i.full("On disk", bytes(known.iter().sum()), "Without the other files they keep. Uninstall shows those too, with the full total.", Tone::Plain); }
    let groups = running(d, ids);
    if !groups.is_empty() { i.full("Uses", format!("{}, {} running", bytes(groups.iter().map(|g| g.memory()).sum()), groups.len()), "", Tone::Plain); }
    if ids.iter().any(|i| d.groups.iter().any(|g| g.id == *i) || d.items.iter().any(|x| x.id == *i) || d.app(i).is_some()) {
        i.running = !groups.is_empty();
        i.run = vec![Act::Stop];
        i.run_note = if i.running { "Stopping keeps them installed.".into() } else { "None of them is running.".into() };
        if ids.iter().flat_map(|i| login_items(d, i)).any(|x| x.enabled && can_switch(x)) { i.acts.push(Act::TurnOff); }
    }
    if ids.iter().filter_map(|i| guard(d, i)).any(|g| !h.kept().contains_key(&g.0)) { i.acts.push(Act::Guard); }
    if ids.iter().any(|i| h.is_new(i)) { i.acts.push(Act::Known); }
    if !targets.is_empty() { i.remove.push(if targets.iter().all(|t| !t.orphans.is_empty()) { Act::Discard } else { Act::Uninstall }); }
    if targets.len() < ids.len() && !targets.is_empty() { i.note = format!("{} can’t be removed here and will be left alone.", count(ids.len() - targets.len(), "item")); }
    i
}
/// What runs for these rows, each once, without the parts nobody may stop.
pub fn running(d: &Data, ids: &[String]) -> Vec<Group> {
    let mut out: Vec<Group> = vec![];
    for id in ids {
        let g = d.groups.iter().find(|g| g.id == *id).or_else(|| d.items.iter().find(|i| i.id == *id).and_then(|i| d.running(i)));
        if let Some(g) = g.filter(|g| !actions::protected(g)) && !out.iter().any(|o| o.id == g.id) { out.push(g.clone()); }
    }
    out
}

/// What the inspector says in Starts at Login when nothing is selected.
pub fn full_list_info(h: &History, date: &dyn Fn(i64) -> String) -> Info {
    let mut i = Info { title: "Full List".into(), acts: vec![Act::FullList, Act::Settings],
        note: "Background agents and helpers are always up to date. The apps in Open at Login only show after you load the full list from macOS.".into(), ..Default::default() };
    i.fact("Last loaded", h.full().map_or("Never".into(), |f| date(f.0 as i64)));
    i
}

/// The program behind a row, for the checks. Parts of macOS and things that are gone have none.
pub fn subject(d: &Data, id: &str) -> Option<Subject> {
    if let Some(g) = d.groups.iter().find(|g| g.id == id && !g.is_system) {
        // This app has no business giving itself a verdict.
        if actions::protected(g) { return None; }
        let script = g.app.is_none().then(|| d.items.iter().find(|i| g.label.is_some() && i.label == g.label)).flatten();
        let path = g.app.clone().or_else(|| script.and_then(|i| i.program.clone())).unwrap_or_else(|| g.path.clone());
        return Some(Subject { path, label: g.label.clone(), plist: script.and_then(|i| i.plist.clone()), pids: g.procs.iter().map(|p| p.pid).collect() });
    }
    if let Some(a) = d.app(id) {
        if d.own.as_deref() == Some(&a.path) { return None; }
        return Some(Subject { path: a.path.clone(), label: None, plist: None, pids: vec![] });
    }
    let i = d.items.iter().find(|i| i.id == id && !is_apple(i))?;
    let pids = d.running(i).map(|g| g.procs.iter().map(|p| p.pid).collect()).unwrap_or_default();
    Some(Subject { path: i.subject().filter(|p| p.starts_with('/'))?.to_string(), label: i.label.clone(), plist: i.plist.clone(), pids })
}

/// The startup items a row's "Open at login" switch stands for.
pub fn login_items<'a>(d: &'a Data, id: &str) -> Vec<&'a Item> {
    match d.groups.iter().find(|g| g.id == id) {
        Some(g) => grouping::items_for(g, &d.items),
        None => { let app = d.app(id).map(|a| &a.path); d.items.iter().filter(|i| i.kind != Kind::Leftover && (i.id == id || (app.is_some() && i.app.as_ref() == app))).collect() }
    }
}
pub fn can_switch(i: &Item) -> bool { matches!(actions::off_by(i), OffBy::Launchd | OffBy::LoginList) }

fn switch(d: &Data, h: &History, id: &str) -> Switch {
    let items = login_items(d, id);
    let on = items.iter().any(|i| i.enabled);
    let usable = items.iter().any(|i| can_switch(i) && (i.enabled || !on));
    let caption = if items.iter().any(|i| i.kind == Kind::Cron) { "This is a line in your crontab. Edit it with “crontab -e” in Terminal." }
        else if items.is_empty() && h.full().is_none() { "Not that I can see. Get the full list in Starts at Login to be sure." }
        else if items.is_empty() { "It isn’t set to open at login." }
        else if !usable { "Only System Settings can change this one. It stays installed either way." }
        else if items.iter().any(|i| i.kind == Kind::Daemon) { "Turning this off keeps it installed. macOS asks for an administrator." }
        else if on { "Turning this off keeps it installed." }
        else { "It’s off, and still installed." };
    Switch { on, usable, caption: caption.into() }
}

fn list(all: &[String], most: usize) -> String {
    if all.len() <= most { all.join(", ") } else { format!("{} and {} more", all[..most].join(", "), all.len() - most) }
}
fn capital(s: &str) -> String { let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }

fn signs(d: &Data, h: &History, id: &str, s: &Subject, q: &Quick) -> Signs {
    let m = d.maker(id);
    let names: Vec<&str> = [s.path.rsplit('/').next(), s.label.as_deref(), q.bundle_id.as_deref()].into_iter().flatten().collect();
    Signs {
        seal: q.seal, hidden: grouping::is_hidden(&s.path), starts: !login_items(d, id).is_empty(),
        apple_name: m.is_some_and(|m| insight::poses_as_apple(&names, m)), random: names.iter().any(|n| insight::looks_random(n)),
        changed: h.changed(id), scan: q.scan,
    }
}
fn sentence(j: (Verdict, Vec<String>)) -> (Verdict, String) { (j.0, format!("{}.", capital(&j.1.join(", ")))) }

/// Adds the verdict and the checks. Everything here came from this Mac or from an earlier click.
fn add_insight(i: &mut Info, x: &Insight, s: &Subject, d: &Data, h: &History, id: &str, date: &dyn Fn(i64) -> String) {
    let (l, c) = (&x.local, &x.checks);
    let items = login_items(d, id);
    let leftover = d.items.iter().any(|i| i.id == id && i.kind == Kind::Leftover);
    let signs = signs(d, h, id, s, &Quick { seal: l.seal, bundle_id: l.bundle_id.clone(), scan: c.scan });
    let (v, why) = sentence(insight::judge(&signs));
    // Only what was seen running or starting is remembered, so only that can carry the label.
    if v != Verdict::Trusted && h.first_seen(id).is_some() { i.acts.push(if h.familiar(id) == Some(&why) && !h.is_new(id) { Act::Forget } else { Act::Known }); }
    i.verdict = Some((v, why));

    if let Some(a) = &l.about { i.about = a.text.clone(); }
    if let Some(o) = &l.owner {
        let (is, tip) = match (&o.installed, o.sure) {
            (Some(_), true) => ("still installed", "Named by Homebrew’s public app catalog."),
            (None, true) => ("not installed now", "Named by Homebrew’s public app catalog. I looked in your Applications folders."),
            (Some(_), false) => ("still installed", "A guess from its identifier. Check Online looks it up."),
            (None, false) => ("no such app found", "A guess from its identifier. Check Online looks it up."),
        };
        i.full("Belongs to", format!("{}{}, {is}", if o.sure { "" } else { "Probably " }, o.name), tip, Tone::Plain);
        if !o.about.is_empty() { i.about = format!("A helper of {}: {}", o.name, o.about); }
        if leftover {
            i.note = if o.installed.is_some() { format!("{} is still installed and may need this file, so it’s better to keep it.", o.name) }
                else if o.sure { format!("{} isn’t installed and nothing starts this file, so it looks safe to remove. Reinstalling {} would normally put it back.", o.name, o.name) }
                else { "Nothing starts this file, and I found no app it belongs to. It’s probably a leftover.".into() };
        }
    }
    let (apple, tone, tip) = match l.seal {
        Seal::Apple => ("Made by Apple", Tone::Good, ""),
        Seal::AppStore => ("App Store, signature intact", Tone::Good, ""),
        Seal::Notarized => ("Scanned, signature intact", Tone::Good, "Apple’s automatic scan found no known malware when the maker submitted it."),
        Seal::NotNotarized => ("Signed, not scanned", Tone::Warn, "The maker is known to Apple, but this version wasn’t submitted for Apple’s malware scan."),
        Seal::SelfSigned => ("Signed by itself only", Tone::Warn, "Anyone can do this, so it says nothing about who made it."),
        Seal::Unsigned => ("No maker’s signature", Tone::Warn, "Normal for apps you built yourself and for some free tools."),
        Seal::FilesChanged => ("Some files changed", Tone::Warn, "The program itself is intact, but files next to it changed after it was signed. Some apps do this to themselves."),
        Seal::Broken => ("Changed after signing", Tone::Bad, "The program no longer matches its maker’s signature."),
        Seal::Revoked => ("Revoked by Apple", Tone::Bad, "Apple withdrew the maker’s certificate, often because of malware."),
        Seal::Missing => ("File is missing", Tone::Warn, ""),
        Seal::Unreadable => ("Needs an administrator", Tone::Dim, "Only administrators may read this file."),
    };
    i.full("Apple’s check", apple, tip, tone);
    match c.scan {
        Some(Scan::Known { bad: 0, total }) => i.full("Virus scan", format!("Clean, 0 of {total}"), format!("VirusTotal, checked {}", date(c.at as i64)), Tone::Good),
        Some(Scan::Known { bad, total }) => i.full("Virus scan", format!("{bad} of {total} flag it"), format!("VirusTotal, checked {}", date(c.at as i64)), if bad >= 3 { Tone::Bad } else { Tone::Warn }),
        Some(Scan::NeverSeen) => i.full("Virus scan", "Not known there", "VirusTotal has never seen this exact file. That’s common for new versions and home-made apps.", Tone::Dim),
        None => i.full("Virus scan", "Not checked", "Add a free VirusTotal key in Settings, then choose Check Online.", Tone::Dim),
    }
    match &l.origin {
        Some((how, when)) => i.full("Came from", how.clone(), when.map(|w| format!("On {}", date(w))).unwrap_or_default(), Tone::Plain),
        None => i.full("Came from", "Not recorded", "macOS only notes this for downloads. Apps that were built here, or installed by an installer, have no note.", Tone::Dim),
    }
    match &l.access {
        Access::Granted(g) if g.is_empty() => i.full("Can access", "Nothing you allowed", "", Tone::Plain),
        Access::Granted(g) => i.full("Can access", capital(&list(g, 3)), g.join("\n"), if g.iter().any(|a| matches!(a.as_str(), "keystrokes" | "screen recording" | "all your files")) { Tone::Warn } else { Tone::Plain }),
        Access::Locked => {
            let ask: Vec<String> = l.could_ask.iter().map(|s| s.to_string()).collect();
            let value = if ask.is_empty() { "Not checked".to_string() } else { format!("May ask for {}", list(&ask, 2)) };
            i.full("Can access", value, format!("{}To see what you’ve allowed, give Login Control Full Disk Access in its Settings.", if ask.is_empty() { String::new() } else { format!("It could ask for: {}.\n", ask.join(", ")) }), Tone::Dim);
        }
    }
    let who: Vec<String> = { let mut w: Vec<String> = l.servers.iter().filter_map(|s| c.owners.get(s).cloned()).collect(); w.sort(); w.dedup(); w };
    let tip = l.servers.iter().map(|s| c.owners.get(s).map_or(s.to_string(), |o| format!("{s}, {o}"))).collect::<Vec<_>>().join("\n");
    let root = d.groups.iter().any(|g| g.runs_as_root() && g.procs.iter().any(|p| s.pids.contains(&p.pid)));
    if s.pids.is_empty() { i.full("Talks to", "Not running", "", Tone::Dim); }
    else if root && l.servers.is_empty() { i.full("Talks to", "Can’t be seen", "macOS hides the connections of system-wide services.", Tone::Dim); }
    else if l.servers.is_empty() { i.full("Talks to", "No servers now", "", Tone::Plain); }
    else if who.is_empty() { i.full("Talks to", count(l.servers.len(), "server"), format!("{tip}\nCheck Online looks up who runs them."), Tone::Plain); }
    else { i.full("Talks to", list(&who, 2), tip, Tone::Plain); }

    let mut odd = vec![];
    if signs.apple_name { odd.push("uses Apple’s name".to_string()); }
    if signs.hidden { odd.push("runs from a hidden folder".into()); }
    if items.iter().any(|i| i.always_restarts && i.enabled) { odd.push("restarts if you stop it".into()); }
    if root { odd.push("full system access".into()); }
    if signs.random { odd.push("random-looking name".into()); }
    let tone = if v == Verdict::Suspicious && !odd.is_empty() { Tone::Bad } else if odd.is_empty() { Tone::Plain } else { Tone::Warn };
    i.full("Behaviour", if odd.is_empty() { "Nothing unusual".into() } else { capital(&odd.join(", ")) }, "", tone);
    match h.changed(id) {
        Some(c) => i.full("Changed", capital(c), "Since Login Control first saw it. Choose I Know This if you expected it.", Tone::Warn),
        None => i.full("Changed", "Same maker and setup", "Since Login Control first saw it.", Tone::Plain),
    }
    if let Some(v) = &l.version { i.fact("Version", v.clone()); }
    if l.owner.is_some() && let Some(f) = l.file_date { i.fact("File date", date(f)); }
    if let Some(a) = &x.advice {
        let s = match a.suggestion { Suggestion::Keep => "Keep it", Suggestion::StopOpeningAtLogin => "Stop it opening at login", Suggestion::Pause => "Pause it", Suggestion::Remove => "Remove it", Suggestion::LookCloser => "Look closer first" };
        i.advice = format!("{s}. {} {}", a.what, a.why);
    }
    if l.seal == Seal::Unreadable { i.acts.push(Act::Identify); }
    i.acts.extend([Act::Online, Act::Ask]);
}

pub fn info(d: &Data, h: &History, id: &str, x: Option<&Insight>, date: &dyn Fn(i64) -> String) -> Option<Info> {
    let maker = |id: &str| {
        let admin = x.and_then(|x| x.checks.admin.as_ref()).map(|a| &a.maker);
        admin.or(d.maker(id)).map(|m| match &m.team { Some(t) => (m.name.clone(), format!("Team {t}")), None => (m.name.clone(), String::new()) })
    };
    let mut i = Info::default();
    let controls = |i: &mut Info, g: Option<&Group>| {
        i.running = g.is_some();
        let paused = g.is_some_and(|g| g.procs.iter().any(|p| p.paused));
        i.run = vec![Act::Stop, if paused { Act::Resume } else { Act::Pause }, Act::Force];
        i.run_note = match g { Some(_) => "Stopping keeps it installed.".into(), None => "It isn’t running now, so there is nothing to stop.".to_string() };
        let l = switch(d, h, id);
        if l.usable { i.menu.push(if l.on { Act::TurnOff } else { Act::TurnOn }); }
        if l.usable && l.on && g.is_some() { i.menu.push(Act::KeepOff); }
        if !l.usable && login_items(d, id).iter().any(|i| i.kind != Kind::Cron) { i.acts.push(Act::Settings); }
        i.login = Some(l);
        if let Some((key, _)) = guard(d, id) {
            let on = h.kept().contains_key(&key);
            let admin = g.is_some_and(Group::runs_as_root) || d.items.iter().any(|x| x.id == id && x.kind == Kind::Daemon);
            let caption = match (on, admin) {
                (_, true) => "It has full system access, so stopping it needs your approval. You’ll be told whenever it comes back, with a Stop button.",
                (true, _) => "It’s stopped whenever it comes back, even if you open it, and you’re told. This works while Login Control is open.",
                (false, _) => "Stops it now and whenever it comes back, while Login Control is open.",
            };
            i.guard = Some(Switch { on, usable: true, caption: caption.into() });
            i.menu.push(if on { Act::Allow } else { Act::Guard });
            if on && let Some(l) = &mut i.login && !l.on { (l.usable, l.caption) = (false, "Turn off Keep it off first.".into()); }
        }
    };
    if let Some(g) = d.groups.iter().find(|g| g.id == id) {
        i.title = g.name.clone();
        i.path = Some(g.app.clone().unwrap_or_else(|| g.path.clone()));
        let (m, t) = if g.is_system { ("Apple".into(), String::new()) } else { maker(id).unwrap_or_default() };
        i.full("Made by", m, t, Tone::Plain);
        if actions::protected(g) {
            i.note = if g.is_system { "This is part of macOS, so it’s locked." } else { "This is Login Control itself." }.into();
        } else {
            controls(&mut i, Some(g));
            i.remove.push(Act::Uninstall);
            if let (Some(x), Some(s)) = (x, subject(d, id)) { add_insight(&mut i, x, &s, d, h, id, date); }
        }
        i.full("Uses", format!("{}, {}", bytes(g.memory()), count(g.procs.len(), "process")), format!("Running since {}", date(g.since())), Tone::Plain);
        let others: Vec<String> = g.others().iter().map(|o| o.rsplit('/').next().unwrap_or(o).to_string()).collect();
        i.full("Also runs", list(&others, 3), g.others().join("\n"), Tone::Plain);
    } else if let Some(s) = d.items.iter().find(|s| s.id == id) {
        i.title = s.name.clone();
        i.path = s.plist.clone().or_else(|| s.subject().map(str::to_string));
        i.fact("Type", kind_name(s.kind));
        if let Some((m, t)) = maker(id) { i.full("Made by", m, t, Tone::Plain); }
        if let Some(a) = &s.app { i.fact("Belongs to", grouping::app_name(a)); }
        if let Some(n) = s.every_seconds { i.fact("Runs every", if n % 60 == 0 { format!("{} min", n / 60) } else { format!("{n} sec") }); }
        if is_apple(s) {
            i.note = "This is part of macOS, so it’s locked.".into();
        } else {
            if s.kind == Kind::Leftover { i.note = "I can’t see anything that still uses this file.".into(); }
            else { controls(&mut i, d.running(s).filter(|g| !actions::protected(g))); }
            if s.kind != Kind::Cron { i.remove.push(Act::Uninstall); }
            if let (Some(x), Some(s)) = (x, subject(d, id)) { add_insight(&mut i, x, &s, d, h, id, date); }
        }
    } else if let Some(a) = d.app(id) {
        i.title = grouping::app_name(&a.path);
        i.path = Some(a.path.clone());
        if let Some((m, t)) = maker(id) { i.full("Made by", m, t, Tone::Plain); }
        if d.own.as_deref() == Some(&a.path) { i.note = "This is Login Control itself.".into(); }
        else {
            controls(&mut i, None);
            if d.removable_app(a) { i.remove.push(Act::Uninstall); } else { i.note = "Apple made this, so Login Control won’t remove it. You can drag it to the Trash in Finder.".into(); }
            if let (Some(x), Some(s)) = (x, subject(d, id)) { add_insight(&mut i, x, &s, d, h, id, date); }
        }
    } else if id.starts_with("left:") && !d.orphans_of(id).is_empty() {
        let all = d.orphans_of(id);
        let now = actions::now() as i64;
        i.title = if id == ALL_LEFTOVERS { "Leftovers".into() } else { all[0].name.clone() };
        let files: Vec<&(String, Option<u64>)> = all.iter().flat_map(|o| &o.files).collect();
        if id == ALL_LEFTOVERS {
            i.note = "Files that apps left behind after they were deleted. Nothing has changed them for at least a month, and none of their makers has another app here. Open Leftovers to go through them one by one.".into();
            i.full("Apps", list(&all.iter().map(|o| o.name.clone()).collect::<Vec<_>>(), 6), all.iter().map(|o| o.name.clone()).collect::<Vec<_>>().join("\n"), Tone::Plain);
        } else {
            let o = all[0];
            i.note = if o.maker_here { "Its app isn’t here, but other apps can share these files, so removing them is a guess.".into() }
                else if o.active(now) { "Its app isn’t here, but something changed these files in the last month. Check what uses them before you remove them.".into() }
                else { "Its app isn’t here, and nothing has changed these files for at least a month.".into() };
            if let Some(f) = &o.from { i.full("Belonged to", f.clone(), "Named by Homebrew’s public app list.", Tone::Plain); }
            i.path = o.files.first().map(|f| f.0.clone());
            if let Some(c) = o.changed { i.fact("Last changed", date(c)); }
        }
        let size: u64 = files.iter().filter_map(|f| f.1).sum();
        let hidden = files.iter().filter(|f| f.1.is_none()).count();
        i.full("On disk", if hidden == 0 { bytes(size) } else { format!("{} or more", bytes(size)) }, if hidden == 0 { String::new() } else { format!("{} in closed folders can’t be measured. Full Disk Access in Settings allows that.", count(hidden, "item")) }, Tone::Plain);
        i.full("Files", files.iter().take(5).map(|f| f.0.clone()).chain((files.len() > 5).then(|| format!("and {} more", files.len() - 5))).collect::<Vec<_>>().join("\n"), files.iter().map(|f| f.0.clone()).collect::<Vec<_>>().join("\n"), Tone::Plain);
        i.remove.push(Act::Discard);
        if i.path.is_some() { i.acts.push(Act::Reveal); }
        return Some(i);
    } else if let Some(e) = d.extensions.iter().find(|e| e.id == id) {
        i.title = e.name.clone();
        i.about = e.about.clone();
        i.fact("Browser", if e.profile.is_empty() || e.profile == "Default" { e.browser.clone() } else { format!("{}, profile {}", e.browser, e.profile) });
        match e.on { Some(on) => i.fact("Turned on", if on { "Yes" } else { "No" }), None => i.full("Turned on", "Can’t be seen", "The browser keeps this to itself.", Tone::Dim) }
        match e.from_store {
            _ if e.bundled => i.fact("Came from", "The browser itself"),
            Some(true) => i.fact("Came from", "The browser’s store"),
            Some(false) => i.full("Came from", "Not from a store", "Nobody reviewed it. That’s normal only for extensions you’re making yourself.", Tone::Warn),
            None => i.fact("Came from", grouping::outer_app(&e.path).map(|a| format!("Comes with {}", grouping::app_name(&a))).unwrap_or_default()),
        }
        if e.every_site { i.full("Websites", "Every website", "It can read and change what you see on every page, including what you type. Ad blockers and password managers need this too.", Tone::Warn); }
        else { i.full("Websites", list(&e.sites, 4), e.sites.join("\n"), Tone::Plain); }
        i.full("It can also", capital(&e.powers.join(", ")), "", Tone::Plain);
        i.fact("Version", e.version.clone());
        if let Some(t) = e.installed { i.fact("Installed", date(t)); }
        i.note = if e.browser == "Safari" { "Turn it off in Safari’s settings, under Extensions. To remove it, uninstall the app it comes with.".into() }
            else { format!("Only {} can turn it off or remove it for good. Removed files would come back.", e.browser) };
        i.acts.push(Act::Browser);
        i.path = Some(e.path.clone());
    } else if let Some((key, k)) = id.strip_prefix("keep:").and_then(|n| h.kept().get_key_value(n)) {
        i.title = k.name.clone();
        i.path = k.app.clone();
        i.note = "It’s stopped whenever it comes back, and you’re told. This works while Login Control is open.".into();
        i.fact("Kept off since", date(k.since as i64));
        i.fact("Stopped", if k.times == 0 { "Never, it hasn’t come back".into() } else { count(k.times as usize, "time") });
        if let Some(l) = k.last { i.fact("Last stopped", date(l as i64)); }
        i.fact("Identifier", key.split_once(':').map_or("", |k| k.1));
        i.acts.push(Act::Allow);
    } else if let Some(w) = d.weeks.iter().find(|w| w.id == id) {
        i.title = w.name.clone();
        i.note = "It isn’t running now.".into();
    } else if let Some((_, a)) = h.arrivals().into_iter().find(|(k, _)| *k == id) {
        i.title = a.name.clone();
        i.path = a.path.clone();
        i.fact("Made by", a.maker.clone());
        i.note = "It isn’t running or set to start right now.".into();
    } else if let Some(t) = id.strip_prefix("off:").and_then(|n| h.turned_off().get(n.parse::<usize>().ok()?)) {
        i.title = t.name.clone();
        i.path = t.app.clone().or_else(|| t.plist.clone());
        i.fact("Turned off", date(t.date as i64));
        i.note = "It’s still installed.".into();
        i.acts.push(Act::TurnOn);
    } else if let Some(r) = id.strip_prefix("gone:").and_then(|n| h.removed().get(n.parse::<usize>().ok()?)) {
        i.title = r.name.clone();
        i.fact("Removed", date(r.date as i64));
        i.fact("Files", r.files.iter().map(|f| f.0.clone()).collect::<Vec<_>>().join("\n"));
        i.acts.push(Act::PutBack);
    } else {
        return None;
    }
    if let Some(u) = whole(d, id).and_then(|p| d.usage.get(&p)) {
        const TIP: &str = "From macOS. It can miss apps that open by themselves or stay open for weeks, so check before you remove something.";
        match (u.opened, stale(u.opened, actions::now() as i64)) {
            (Some(o), Some(days)) => {
                i.full("Last opened", format!("{}, {days} days ago", date(o)), TIP, Tone::Warn);
                if i.note.is_empty() { i.note = format!("You haven’t opened this for {days} days. If you no longer need it, turn off Open at login or uninstall it."); }
            }
            (Some(o), None) => i.full("Last opened", date(o), TIP, Tone::Plain),
            _ if u.traced.is_some() => {
                i.full("Last opened", "Not recorded", "macOS has no date for this. That doesn’t mean it’s unused.", Tone::Dim);
                let quiet = silent(u, actions::now() as i64);
                i.full("Last active", date(u.traced.unwrap_or(0)), "When it last wrote its own settings or caches. Most apps do that each time they open.", if quiet.is_some() { Tone::Warn } else { Tone::Plain });
                if let Some(days) = quiet && !i.running && i.note.is_empty() { i.note = format!("I see no sign that this was used in the last {days} days. If you no longer need it, uninstall it."); }
            }
            _ => i.full("Last opened", "Not recorded", "macOS has no date for this. That doesn’t mean it’s unused.", Tone::Dim),
        }
        if let Some(a) = u.added { i.full("Installed", date(a), "When it was put where it is now. Updating or moving an app can reset this.", Tone::Plain); }
        if let Some(s) = u.size { i.full("On disk", bytes(s), "The app only. Uninstall also shows the other files it left.", Tone::Plain); }
    }
    if let Some(w) = d.weeks.iter().find(|w| w.id == id) {
        let days = ["6 days ago", "5 days ago", "4 days ago", "3 days ago", "2 days ago", "Yesterday", "Last 24 hours"];
        let tip = days.iter().zip(&w.days).map(|(n, v)| format!("{n}: {}", v.map_or("not watched".into(), |v| format!("{}% CPU", percent(v))))).collect::<Vec<_>>().join("\n");
        i.full("Past week", format!("{}  {}% CPU", bars(&w.days), percent(w.cpu)), format!("Average over the time Login Control was open. 100% is one processor core.\n{tip}"), Tone::Plain);
        i.full("", format!("{} on average, {} at most", bytes(w.memory), bytes(w.peak)), "Memory while it was running.", Tone::Plain);
    }
    if let Some(s) = h.first_seen(id) { i.fact("First seen", date(s as i64)); }
    if let Some(p) = i.path.clone() {
        i.fact("Where", p);
        i.acts.push(Act::Reveal);
    }
    if h.is_new(id) && !i.acts.contains(&Act::Known) { i.acts.insert(0, Act::Known); }
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lccore::insight::{Admin, Owner};
    use lccore::procs::Proc;

    fn item(id: &str, kind: Kind) -> Item {
        serde_json::from_value(serde_json::json!({"id": id, "name": "Thing", "kind": kind, "label": "com.thing.agent", "plist": null, "program": "/Applications/Thing.app/x",
            "app": "/Applications/Thing.app", "enabled": true, "always_restarts": false, "every_seconds": null, "developer": null})).unwrap()
    }
    fn local(seal: Seal) -> Local {
        Local { seal, version: None, bundle_id: None, origin: None, file_date: None, access: Access::Locked, could_ask: vec![], servers: vec![], owner: None, about: None }
    }
    fn history() -> History { History::open("/nope/history.json".into(), 1) }
    fn day(_: i64) -> String { "a day".into() }

    #[test]
    fn stop_and_the_login_switch_show_on_every_startup_item() {
        let mut d = Data { items: vec![item("a", Kind::Agent)], ..Default::default() };
        let i = info(&d, &history(), "a", None, &day).unwrap();
        assert_eq!(i.run, [Act::Stop, Act::Pause, Act::Force]);
        assert!(!i.running && !i.offers(Act::Stop) && i.offers(Act::TurnOff) && i.offers(Act::Uninstall));
        let s = i.login.unwrap();
        assert!(s.on && s.usable && s.caption.contains("keeps it installed"));

        d.items[0].enabled = false;
        let p = Proc { pid: 77, ppid: 1, uid: 501, started: "x".into(), epoch: 1, paused: false, path: "/Applications/Thing.app/x".into(), cpu: 0.0, memory: 1 };
        d.groups = vec![Group { id: "app:t".into(), name: "Thing".into(), app: Some("/Applications/Thing.app".into()), label: None, path: p.path.clone(), is_system: false, procs: vec![p] }];
        for id in ["a", "app:t"] {
            let i = info(&d, &history(), id, None, &day).unwrap();
            assert!(i.running && i.offers(Act::Stop) && i.offers(Act::TurnOn) && !i.offers(Act::TurnOff), "{id}");
        }
        d.items[0] = Item { enabled: true, ..item("b", Kind::Tasks) };
        let i = info(&d, &history(), "b", None, &day).unwrap();
        assert!(!i.login.unwrap().usable && i.acts.contains(&Act::Settings));
    }

    #[test]
    fn a_leftover_says_whose_it_was_and_whether_it_can_go() {
        let mut s = item("left:x", Kind::Leftover);
        (s.app, s.program, s.enabled) = (None, Some("/Library/PrivilegedHelperTools/com.thing.agent".into()), false);
        let d = Data { items: vec![s], ..Default::default() };
        let mut l = local(Seal::Unreadable);
        l.owner = Some(Owner { name: "Thing".into(), installed: None, about: "Does things".into(), sure: true });
        let mut x = Insight { local: l, checks: Checks::default(), advice: None };
        let i = info(&d, &history(), "left:x", Some(&x), &day).unwrap();
        assert!(i.note.contains("looks safe to remove") && i.about.contains("Does things") && i.offers(Act::Identify) && i.login.is_none());
        assert_eq!(i.verdict.unwrap().0, Verdict::Unknown);
        x.local.owner.as_mut().unwrap().installed = Some("/Applications/Thing.app".into());
        x.local.seal = Seal::Notarized;
        x.checks.admin = Some(Admin { maker: Maker { trust: Trust::Identified, name: "Thing Inc".into(), team: None }, seal: Seal::Notarized, sha256: String::new() });
        let i = info(&d, &history(), "left:x", Some(&x), &day).unwrap();
        assert!(i.note.contains("better to keep it") && !i.offers(Act::Identify));
        assert!(i.facts.iter().any(|f| f.label == "Made by" && f.value == "Thing Inc"));
    }

    #[test]
    fn nothing_is_ever_hidden_and_the_known_label_goes_when_things_change() {
        let mut d = Data { items: vec![item("a", Kind::Agent)], ..Default::default() };
        let p = std::env::temp_dir().join(format!("lc-view-{}.json", std::process::id()));
        let mut h = History::open(p.clone(), 1);
        h.record(vec![lccore::history::Sighting { id: "a".into(), name: "a".into(), path: None, maker: None, verified: false, setup: None }], 1, false).unwrap();
        let fact = |seal| Quick { seal, bundle_id: None, scan: None };
        let row = |d: &Data, h: &History| d.rows(Section::Startup, h, false, "").remove(0);
        assert!(row(&d, &h).verdict.is_none() && row(&d, &h).checking);
        d.facts.insert("/Applications/Thing.app".into(), fact(Seal::Notarized));
        assert_eq!(row(&d, &h).verdict, Some(Verdict::Trusted)); // Still in the list.
        d.facts.insert("/Applications/Thing.app".into(), fact(Seal::Unsigned));
        assert!(!row(&d, &h).notes.contains("You know this"));
        h.set_familiar("a", d.verdict(&h, "a").map(|v| v.1)).unwrap();
        assert!(row(&d, &h).notes.contains("You know this"));
        d.facts.insert("/Applications/Thing.app".into(), fact(Seal::Broken));
        let r = row(&d, &h);
        assert!(!r.notes.contains("You know this") && r.verdict == Some(Verdict::Suspicious));
        std::fs::remove_file(p).unwrap();
    }

    fn app(path: &str, trust: Trust) -> App { App { path: path.into(), maker: Maker { trust, name: "Maker".into(), team: None } } }
    #[test]
    fn keep_off_covers_a_job_or_a_whole_app_but_never_a_part_of_one() {
        let mut job = item("job", Kind::Agent);
        (job.app, job.program) = (None, Some("/x/tool".into()));
        let mut d = Data { items: vec![item("helper", Kind::Agent), item("login", Kind::LoginApp), job], ..Default::default() };
        assert!(guard(&d, "helper").is_none());
        assert_eq!(guard(&d, "login").unwrap().0, "app:/Applications/Thing.app");
        let (id, k) = guard(&d, "job").unwrap();
        assert_eq!((id.as_str(), relapsed(&d, &k).len()), ("job:com.thing.agent", 2));
        d.items[2].enabled = false;
        d.items[0].label = Some("other".into());
        d.items[1].label = None;
        assert!(relapsed(&d, &k).is_empty());
        // System-wide ones need an administrator, so nothing touches them by itself.
        (d.items[2].enabled, d.items[2].kind) = (true, Kind::Daemon);
        assert!(relapsed(&d, &k).is_empty());
        let mut h = History::open(std::env::temp_dir().join(format!("lc-keep-{}.json", std::process::id())), 1);
        h.keep_off(&id, k).unwrap();
        let i = info(&d, &h, "job", None, &|_| "a day".into()).unwrap();
        assert!(i.guard.as_ref().unwrap().on && i.offers(Act::Allow) && !i.offers(Act::Guard));
        assert!(d.rows(Section::Startup, &h, false, "").iter().any(|r| r.id == "job" && r.notes.contains("Kept off")));
        assert_eq!(d.rows(Section::Undo, &h, false, "")[0].kind, "Kept off");
    }
    #[test]
    fn suggests_only_with_a_reason_and_never_apple_or_itself() {
        let now = actions::now() as i64;
        let day = 86_400;
        let mut d = Data { apps: vec![app("/Applications/Old.app", Trust::Identified), app("/Applications/Quiet.app", Trust::Identified), app("/Applications/Undated.app", Trust::Identified),
            app("/Applications/Fresh.app", Trust::Identified), app("/Applications/Fruit.app", Trust::Apple), app("/Applications/Me.app", Trust::Identified)], own: Some("/Applications/Me.app".into()), ..Default::default() };
        let old = Usage { opened: Some(now - 100 * day), ..Default::default() };
        for (n, u) in [("Old", old), ("Quiet", Usage { traced: Some(now - 400 * day), ..Default::default() }), ("Undated", Usage::default()),
                       ("Fresh", Usage { opened: Some(now - day), traced: Some(now - 400 * day), ..Default::default() }), ("Fruit", old), ("Me", old)] { d.usage.insert(format!("/Applications/{n}.app"), u); }
        let o = |name: &str, age: i64, maker_here| Orphan { name: name.into(), files: vec![(format!("/x/{name}"), Some(10))], changed: Some(now - age * day), from: None, maker_here };
        d.orphans = vec![o("gone", 90, false), o("busy", 3, false), o("shared", 90, true)];
        let w = d.worth(&history(), now);
        assert_eq!(w.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["app:/Applications/Old.app", "app:/Applications/Quiet.app", ALL_LEFTOVERS]);
        assert_eq!(w[0].1, "Not opened for 100 days");
        assert_eq!(d.target(ALL_LEFTOVERS).unwrap().orphans.len(), 1);
        assert!(d.target("app:/Applications/Fruit.app").is_none() && d.target("app:/Applications/Me.app").is_none());
        // Everything is still listed, whatever the suggestions say.
        assert_eq!((d.rows(Section::Apps, &history(), false, "").len(), d.rows(Section::Leftovers, &history(), false, "").len()), (6, 3));
        let i = info(&d, &history(), "app:/Applications/Old.app", None, &|_| "a day".into()).unwrap();
        assert!(!i.running && i.offers(Act::Uninstall) && i.note.contains("100 days"));
        let s = several(&d, &history(), &["app:/Applications/Old.app".into(), "left:gone".into(), "app:/Applications/Fruit.app".into()]);
        assert!(s.offers(Act::Uninstall) && !s.offers(Act::Stop) && s.note.starts_with("1 item can’t"));
    }
    #[test]
    fn only_a_known_old_date_counts_as_not_opened_lately() {
        let mut d = Data { items: vec![item("a", Kind::Agent)], ..Default::default() };
        let now = actions::now() as i64;
        let mut look = |opened| {
            d.usage.insert("/Applications/Thing.app".into(), Usage { opened, added: None, size: Some(2048), traced: None });
            (d.rows(Section::Startup, &history(), false, "").remove(0).notes, info(&d, &history(), "a", None, &day).unwrap())
        };
        let (n, i) = look(Some(now - 90 * 86_400));
        assert!(n.contains("Not opened lately") && i.note.contains("90 days") && i.offers(Act::Uninstall));
        for o in [None, Some(now - 86_400)] { let (n, i) = look(o); assert!(!n.contains("lately") && i.note.is_empty()); }
        let r = |id: &str, opened| Row { id: id.into(), opened, ..Default::default() };
        let mut rows = vec![r("none", None), r("new", Some(9)), r("old", Some(1))];
        for (up, want) in [(true, ["old", "new", "none"]), (false, ["new", "old", "none"])] {
            sort(&mut rows, "opened", up);
            assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), want);
        }
    }

    #[test]
    fn findings_leave_out_the_home_folder() {
        let mut i = Info { title: "Thing".into(), ..Default::default() };
        i.fact("Where", "/Users/me/Thing.app");
        assert!(i.findings("/Users/me").contains("Where: ~/Thing.app"));
        assert!(!i.findings("/Users/me").contains("/Users/me"));
    }
}
