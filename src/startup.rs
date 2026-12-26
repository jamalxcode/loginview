//! Everything set to start by itself: the list behind System Settings, launchd files, cron, and leftovers.
use crate::{grouping, shell};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind { LoginApp, Helper, Agent, Daemon, Tasks, Cron, Leftover }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub label: Option<String>,
    pub plist: Option<String>,
    pub program: Option<String>,
    pub app: Option<String>,
    pub enabled: bool,
    pub always_restarts: bool,
    pub every_seconds: Option<i64>,
    pub developer: Option<String>,
}

impl Item {
    fn new(id: String, name: String, kind: Kind) -> Self {
        Item { id, name, kind, label: None, plist: None, program: None, app: None, enabled: true,
               always_restarts: false, every_seconds: None, developer: None }
    }
    /// What it runs and how often, to notice when that changes. An updated version folder doesn't count.
    pub fn setup(&self) -> Option<String> {
        Some(format!("{} restarts:{} every:{}", grouping::stable(self.program.as_deref()?), self.always_restarts, self.every_seconds.unwrap_or(0)))
    }
    pub fn subject(&self) -> Option<&str> { self.app.as_deref().or(self.program.as_deref()) }
}

fn tool(path: &str, args: &[&str]) -> shell::Output { shell::run(path, args, Duration::from_secs(60)) }

/// The full list behind System Settings > Login Items & Extensions.
/// macOS asks for an administrator every time, so this must only ever run when the person asks for it.
pub fn full_list(home: &str, uid: u32) -> Result<Vec<Item>, String> {
    let dump = shell::run("/usr/bin/sfltool", &["dumpbtm"], Duration::from_secs(180));
    let items = parse_btm(&dump.out, uid, home);
    if dump.ok && !items.is_empty() { Ok(items) } else { Err("macOS didn’t share the list. The administrator request may have been cancelled.".into()) }
}

/// Everything that can be read without asking for an administrator, plus `full`, the last full list if there is one.
pub fn scan(home: &str, uid: u32, full: &[Item]) -> Vec<Item> {
    let mut by_id: HashMap<String, Item> = HashMap::new();
    for (dir, kind) in [(format!("{home}/Library/LaunchAgents"), Kind::Agent), ("/Library/LaunchAgents".into(), Kind::Agent),
                        ("/Library/LaunchDaemons".into(), Kind::Daemon)] {
        for i in plists(&dir, kind) { by_id.insert(i.id.clone(), i); }
    }
    let loaded: HashSet<String> = tool("/bin/launchctl", &["list"]).out.lines().filter_map(|l| l.split('\t').nth(2).map(str::to_string)).collect();
    for i in ["/Applications".to_string(), format!("{home}/Applications")].iter().flat_map(|d| packed(d)) {
        let label = i.label.clone().unwrap_or_default();
        let known = if i.kind == Kind::Daemon { tool("/bin/launchctl", &["print", &format!("system/{label}")]).ok } else { loaded.contains(&label) };
        if known { by_id.insert(i.id.clone(), i); }
    }
    for i in full.iter().filter(|i| i.subject().is_none_or(|p| !p.starts_with('/') || std::path::Path::new(p).exists())) {
        let same = by_id.values_mut().find(|k| (i.plist.is_some() && k.plist == i.plist) || (i.label.is_some() && k.label == i.label));
        if let Some(k) = same {
            k.enabled &= i.enabled;
            k.developer = i.developer.clone();
        } else if i.plist.as_ref().is_none_or(|p| std::path::Path::new(p).exists()) {
            by_id.insert(i.id.clone(), i.clone());
        }
    }
    let disabled = |d: &str| parse_disabled(&tool("/bin/launchctl", &["print-disabled", d]).out);
    let (off, off_system) = (disabled(&format!("gui/{uid}")), disabled("system"));
    for i in by_id.values_mut() {
        let set = if i.kind == Kind::Daemon { &off_system } else { &off };
        if i.label.as_ref().is_some_and(|l| set.contains(l)) { i.enabled = false; }
    }
    for line in tool("/usr/bin/crontab", &["-l"]).out.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') { continue; }
        let id = format!("cron:{line}");
        by_id.insert(id.clone(), Item::new(id, line.into(), Kind::Cron));
    }
    let used: HashSet<String> = by_id.values().filter_map(|i| i.program.clone()).collect();
    for f in names("/Library/PrivilegedHelperTools") {
        let p = format!("/Library/PrivilegedHelperTools/{f}");
        if used.contains(&p) { continue; }
        let id = format!("left:{p}");
        let mut i = Item::new(id.clone(), f, Kind::Leftover);
        i.program = Some(p);
        i.enabled = false;
        by_id.insert(id, i);
    }
    let mut items: Vec<Item> = by_id.into_values().collect();
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

/// Login helpers and services packed inside the apps in a folder.
fn packed(dir: &str) -> Vec<Item> {
    let mut out = vec![];
    for app in names(dir).into_iter().filter(|n| n.ends_with(".app")).map(|n| format!("{dir}/{n}")) {
        let lib = format!("{app}/Contents/Library");
        for f in names(&format!("{lib}/LoginItems")) {
            let path = format!("{lib}/LoginItems/{f}");
            let id = plist::Value::from_file(format!("{path}/Contents/Info.plist")).ok()
                .and_then(|v| v.as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(str::to_string));
            let Some(label) = id else { continue };
            let mut i = Item::new(format!("btm:4.{label}"), f.trim_end_matches(".app").into(), Kind::Helper);
            (i.label, i.program, i.app) = (Some(label), Some(path), Some(app.clone()));
            out.push(i);
        }
        for (sub, kind) in [("LaunchAgents", Kind::Agent), ("LaunchDaemons", Kind::Daemon)] {
            for mut i in plists(&format!("{lib}/{sub}"), kind) {
                i.name = grouping::app_name(&app);
                // Paths in here are relative to the app.
                let inside = plist::Value::from_file(i.plist.as_deref().unwrap_or("")).ok()
                    .and_then(|v| v.as_dictionary()?.get("BundleProgram")?.as_string().map(|p| format!("{app}/{p}")));
                i.program = inside.or(i.program);
                i.app = Some(app.clone());
                out.push(i);
            }
        }
    }
    out
}

/// Process number to launchd label, for the user's own session.
pub fn jobs() -> HashMap<i32, String> {
    tool("/bin/launchctl", &["list"]).out.lines().filter_map(|l| {
        let mut f = l.splitn(3, '\t');
        let pid = f.next()?.parse().ok()?;
        f.next()?;
        Some((pid, f.next()?.to_string()))
    }).collect()
}

fn names(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect()
}

pub(crate) fn parse_disabled(text: &str) -> HashSet<String> {
    text.lines().filter(|l| l.ends_with("=> disabled") || l.ends_with("=> true"))
        .filter_map(|l| l.split('"').nth(1).map(str::to_string)).collect()
}

fn plists(dir: &str, kind: Kind) -> Vec<Item> {
    names(dir).into_iter().filter(|f| f.ends_with(".plist")).map(|f| {
        let path = format!("{dir}/{f}");
        let d = plist::Value::from_file(&path).ok().and_then(|v| v.into_dictionary()).unwrap_or_default();
        let text = |k: &str| d.get(k).and_then(|v| v.as_string()).map(str::to_string);
        let args: Vec<String> = d.get("ProgramArguments").and_then(|v| v.as_array()).into_iter().flatten()
            .filter_map(|v| v.as_string().map(str::to_string)).collect();
        let mut program = text("Program").or_else(|| args.first().cloned());
        // "open -a /Applications/X.app" is really about X.app.
        if program.as_deref() == Some("/usr/bin/open") {
            program = args.iter().find(|a| a.contains(".app")).cloned().or(program);
        }
        let label = text("Label").unwrap_or_else(|| f.trim_end_matches(".plist").to_string());
        let mut i = Item::new(format!("plist:{path}"), label.clone(), kind);
        i.app = program.as_deref().and_then(grouping::outer_app);
        if let Some(a) = &i.app { i.name = grouping::app_name(a); }
        i.label = Some(label);
        i.plist = Some(path);
        i.program = program;
        i.enabled = !d.get("Disabled").and_then(|v| v.as_boolean()).unwrap_or(false);
        i.always_restarts = d.get("KeepAlive").is_some_and(|v| v.as_boolean().unwrap_or(v.as_dictionary().is_some()));
        i.every_seconds = d.get("StartInterval").and_then(|v| v.as_signed_integer());
        i
    }).collect()
}

/// Reads the text of `sfltool dumpbtm`, the list behind System Settings > Login Items & Extensions.
pub fn parse_btm(text: &str, uid: u32, home: &str) -> Vec<Item> {
    let mut recs: Vec<HashMap<&str, &str>> = vec![];
    let mut ours = false;
    let mut open = false;
    for line in text.lines().map(str::trim) {
        if let Some(r) = line.strip_prefix("Records for UID ") {
            let n: i64 = r.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            ours = n <= 0 || n == i64::from(uid);
            open = false;
        } else if line.strip_prefix('#').and_then(|l| l.strip_suffix(':')).is_some_and(|n| n.parse::<u32>().is_ok()) {
            open = ours;
            if open { recs.push(HashMap::new()); }
        } else if let (true, Some((k, v)), Some(r)) = (open, line.split_once(": "), recs.last_mut()) {
            if v != "(null)" { r.entry(k).or_insert(v); }
        }
    }
    let own = format!("/Users/{uid}/");
    let fix = |u: &str| {
        let u = u.strip_prefix("file://").unwrap_or(u).replace("%20", " ");
        let u = u.strip_prefix(&own).map(|r| format!("{home}/{r}")).unwrap_or(u);
        u.trim_end_matches('/').to_string()
    };
    let parents: HashMap<&str, String> = recs.iter()
        .filter_map(|r| Some((*r.get("Identifier")?, fix(r.get("URL")?)))).filter(|(_, u)| u.starts_with('/')).collect();

    recs.iter().filter_map(|r| {
        let (ident, disp) = (*r.get("Identifier")?, *r.get("Disposition")?);
        let parent = r.get("Parent Identifier").and_then(|p| parents.get(p)).cloned();
        let absolute = |k: &str| {
            let p = fix(r.get(k)?);
            if p.starts_with('/') { Some(p) } else { parent.as_ref().map(|b| format!("{b}/{p}")) }
        };
        let tail = ident.split_once('.').map_or(ident, |t| t.1).to_string();
        let kind = match r.get("Type")?.split(" (").next()? {
            // An app marked disabled is only a container for its helpers.
            "app" if disp.starts_with("[enabled") => Kind::LoginApp,
            "login item" => Kind::Helper,
            "agent" | "legacy agent" => Kind::Agent,
            "daemon" | "legacy daemon" => Kind::Daemon,
            "background tasks" | "background app refresh" => Kind::Tasks,
            _ => return None,
        };
        let mut i = Item::new(format!("btm:{ident}"), r.get("Name").map_or(tail.clone(), |n| n.to_string()), kind);
        let url = absolute("URL");
        match kind {
            Kind::LoginApp => i.app = url,
            Kind::Helper => { i.label = Some(tail); i.app = parent.clone().or(url.clone()); i.program = url; }
            Kind::Agent | Kind::Daemon => { i.label = Some(tail); i.plist = url; i.program = absolute("Executable Path"); i.app = parent.clone(); }
            _ => i.app = parent.clone(),
        }
        i.app = i.app.as_deref().and_then(grouping::outer_app);
        i.enabled = disp.starts_with("[enabled, allowed");
        i.developer = r.get("Developer Name").map(|s| s.to_string());
        Some(i)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_system_settings_list() {
        let text = "Records for UID 501 : X\n #1:\n Name: Host\n Type: app (0x2)\n Disposition: [disabled, allowed, not notified] (0x2)\n Identifier: 2.com.host\n URL: /Applications/Host.app\n Embedded Item Identifiers:\n #1: 4.com.host.helper\n\
 #2:\n Name: Helper\n Type: login item (0x4)\n Disposition: [enabled, allowed, notified] (0xb)\n Identifier: 4.com.host.helper\n URL: Contents/Library/LoginItems/Helper.app\n Parent Identifier: 2.com.host\n\
 #3:\n Name: Blocked\n Type: legacy agent (0x10008)\n Disposition: [enabled, disallowed, notified] (0x9)\n Identifier: 8.com.blocked\n URL: /Users/501/Library/LaunchAgents/com.blocked.plist\n\
Records for UID 502 : Y\n #1:\n Name: Other\n Type: app (0x2)\n Disposition: [enabled, allowed, notified] (0xb)\n Identifier: 2.other\n URL: /Applications/Other.app\n";
        let items = parse_btm(text, 501, "/Users/me");
        assert_eq!(items.len(), 2);
        let h = items.iter().find(|i| i.name == "Helper").unwrap();
        assert_eq!(h.app.as_deref(), Some("/Applications/Host.app"));
        assert_eq!(h.label.as_deref(), Some("com.host.helper"));
        assert!(h.enabled);
        let b = items.iter().find(|i| i.name == "Blocked").unwrap();
        assert!(!b.enabled);
        assert_eq!(b.plist.as_deref(), Some("/Users/me/Library/LaunchAgents/com.blocked.plist"));
    }
    #[test]
    fn reads_disabled_labels() {
        let s = parse_disabled("\t\t\"a.b\" => disabled\n\t\t\"c.d\" => enabled\n");
        assert!(s.contains("a.b") && !s.contains("c.d"));
    }
}
