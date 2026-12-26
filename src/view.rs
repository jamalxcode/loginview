//! What each list and the inspector say. No AppKit here, so wording and rules stay in one place.
use lccore::actions::{self, OffBy};
use lccore::grouping::{self, Group};
use lccore::history::History;
use lccore::insight::{self, Access, Checks, Local, Quick, Usage, Scan, Seal, Signs, Subject, Verdict};
use lccore::online::{Advice, Suggestion};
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
    /// None while it's being checked, and for things that have nothing to check.
    pub verdict: Option<Verdict>,
    /// True until its first verdict is ready.
    pub checking: bool,
    pub opened: Option<i64>,
    pub size: Option<u64>,
}

/// (identifier, title, width). The name takes whatever room is left.
pub const COLUMNS: [(&str, &str, f64); 11] = [
    ("name", "Name", 150.0), ("verdict", "Verdict", 74.0), ("kind", "Type", 132.0), ("maker", "Made By", 112.0), ("status", "Status", 56.0),
    ("opened", "Last Opened", 78.0), ("size", "On Disk", 58.0), ("memory", "Memory", 62.0), ("cpu", "% CPU", 46.0),
    ("notes", "Notes", 120.0), ("date", "Date", 110.0),
];
pub fn shows(s: Section, col: &str) -> bool {
    match s {
        Section::Running => !matches!(col, "kind" | "status" | "date"),
        Section::Startup => matches!(col, "name" | "verdict" | "kind" | "maker" | "status" | "notes" | "opened" | "size"),
        Section::New => matches!(col, "name" | "verdict" | "kind" | "maker" | "date"),
        Section::Undo => matches!(col, "name" | "kind" | "date"),
    }
}
pub fn date_title(s: Section) -> &'static str {
    match s { Section::New => "First Seen", _ => "Date" }
}

#[derive(Default)]
pub struct Data {
    pub groups: Vec<Group>,
    pub items: Vec<Item>,
    pub makers: HashMap<String, Maker>,
    /// By path, filled in by a background check.
    pub facts: HashMap<String, Quick>,
    /// By path, for the whole app a program belongs to.
    pub usage: HashMap<String, Usage>,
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

impl Data {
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
                let ran = ["app:", "job:", "path:"].iter().any(|p| id.starts_with(p));
                Row { id: id.clone(), name: a.name.clone(), icon: a.path.clone().unwrap_or_default(),
                      kind: if a.maker_changed { "Its maker changed" } else if a.setup_changed { "What it starts changed" } else if ran { "First seen running" } else { "Added to startup" }.into(),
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
        if matches!(s, Section::Running | Section::Startup | Section::New) {
            for r in &mut rows {
                if let Some(u) = whole(self, &r.id).and_then(|p| self.usage.get(&p)) {
                    (r.opened, r.size) = (u.opened, u.size);
                    if stale(u.opened, now).is_some() { r.notes = if r.notes.is_empty() { "Not opened lately".into() } else { format!("Not opened lately, {}", r.notes) }; }
                }
                let Some((v, why)) = self.verdict(h, &r.id) else { r.checking = subject(self, &r.id).is_some(); continue };
                r.verdict = Some(v);
                if v != Verdict::Trusted && h.familiar(&r.id) == Some(&why) { r.notes = if r.notes.is_empty() { "You know this".into() } else { format!("You know this, {}", r.notes) }; }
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
    let blank = |r: &Row| match key { "opened" => r.opened.is_none(), "size" => r.size.is_none(), _ => false };
    rows.sort_by(|a, b| {
        if blank(a) != blank(b) { return blank(a).cmp(&blank(b)); }
        let o = match key {
            "opened" => a.opened.cmp(&b.opened),
            "size" => a.size.cmp(&b.size),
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
        "memory" => r.memory.map(bytes).unwrap_or_default(),
        "cpu" => r.cpu.map(|c| format!("{c:.1}")).unwrap_or_default(),
        _ => r.date.map(date).unwrap_or_default(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { Stop, KeepOff, Pause, Resume, Force, Uninstall, TurnOff, Settings, Known, Reveal, TurnOn, PutBack, FullList, Online, Ask, Identify, Forget }
impl Act {
    pub const ALL: [Act; 17] = [Act::Stop, Act::KeepOff, Act::Pause, Act::Resume, Act::Force, Act::Uninstall, Act::TurnOff, Act::Settings,
                                Act::Known, Act::Reveal, Act::TurnOn, Act::PutBack, Act::FullList, Act::Online, Act::Ask, Act::Identify, Act::Forget];
    pub fn title(self) -> &'static str {
        match self {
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
    let i = d.items.iter().find(|i| i.id == id && !is_apple(i))?;
    let pids = d.running(i).map(|g| g.procs.iter().map(|p| p.pid).collect()).unwrap_or_default();
    Some(Subject { path: i.subject().filter(|p| p.starts_with('/'))?.to_string(), label: i.label.clone(), plist: i.plist.clone(), pids })
}

/// The startup items a row's "Open at login" switch stands for.
pub fn login_items<'a>(d: &'a Data, id: &str) -> Vec<&'a Item> {
    match d.groups.iter().find(|g| g.id == id) {
        Some(g) => grouping::items_for(g, &d.items),
        None => d.items.iter().filter(|i| i.id == id && i.kind != Kind::Leftover).collect(),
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
    let m = d.makers.get(id);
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
    if v != Verdict::Trusted { i.acts.push(if h.familiar(id) == Some(&why) && !h.is_new(id) { Act::Forget } else { Act::Known }); }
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
        admin.or(d.makers.get(id)).map(|m| match &m.team { Some(t) => (m.name.clone(), format!("Team {t}")), None => (m.name.clone(), String::new()) })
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
            _ => i.full("Last opened", "Not recorded", "macOS has no date for this. That doesn’t mean it’s unused.", Tone::Dim),
        }
        if let Some(a) = u.added { i.full("Installed", date(a), "When it was put where it is now. Updating or moving an app can reset this.", Tone::Plain); }
        if let Some(s) = u.size { i.full("On disk", bytes(s), "The app only. Uninstall also shows the other files it left.", Tone::Plain); }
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

    #[test]
    fn only_a_known_old_date_counts_as_not_opened_lately() {
        let mut d = Data { items: vec![item("a", Kind::Agent)], ..Default::default() };
        let now = actions::now() as i64;
        let mut look = |opened| {
            d.usage.insert("/Applications/Thing.app".into(), Usage { opened, added: None, size: Some(2048) });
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
