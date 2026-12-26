//! Stop, pause, resume, turn off, uninstall, and undoing each of them.
use crate::grouping::Group;
use crate::history::{Removed, TurnedOff};
use crate::leftovers::Rules;
use crate::procs::{self, Proc};
use crate::startup::{Item, Kind};
use crate::{grouping, shell};
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSFileManager, NSString, NSURL};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What went wrong, in words for the person. Empty means it all worked.
pub type Problems = Vec<String>;

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
fn uid() -> u32 { unsafe { libc::getuid() } }

/// macOS itself, and this app, can never be signalled.
pub fn protected(g: &Group) -> bool {
    g.is_system || g.procs.iter().any(|p| p.pid <= 1 || p.pid == std::process::id() as i32)
}

const PATIENT: Duration = Duration::from_secs(180);

/// macOS shows its own password window. This app never sees the password.
pub(crate) fn as_admin(command: &str, reason: &str) -> Result<String, String> {
    let script = "on run argv\ndo shell script (item 1 of argv) with prompt (item 2 of argv) with administrator privileges\nend run";
    let r = shell::run("/usr/bin/osascript", &["-e", script, command, reason], PATIENT);
    if r.ok { Ok(r.out) }
    else if r.err.contains("-128") { Err("The administrator password was cancelled, so that part wasn’t changed.".into()) }
    else { Err(r.err.trim().to_string()) }
}

/// Without a `reason`, anything that needs an administrator is left alone instead of asking for one.
fn send(sig: i32, list: &[&Proc], reason: Option<&str>) -> Problems {
    let mut problems = vec![];
    let mut admin = vec![];
    for p in list.iter().filter(|p| procs::still_same(p)) {
        if unsafe { libc::kill(p.pid, sig) } == 0 { continue; }
        match std::io::Error::last_os_error() {
            e if e.raw_os_error() == Some(libc::EPERM) => admin.push(*p),
            e if e.raw_os_error() == Some(libc::ESRCH) => {}
            e => problems.push(format!("{}: {e}", p.path)),
        }
    }
    if let (false, Some(reason)) = (admin.is_empty(), reason) {
        // The password window can stay open a while, so each process is checked again as it is signalled.
        let cmds: Vec<String> = admin.iter().map(|p| format!(
            "[ \"$(LC_ALL=C /bin/ps -p {0} -o lstart= | /usr/bin/xargs)\" = {1} ] && /bin/kill -{sig} {0}", p.pid, shell::quote(&p.started))).collect();
        if let Err(e) = as_admin(&format!("{}; true", cmds.join("; ")), reason) { problems.push(e); }
    }
    problems
}

/// Asks politely first, so apps can offer to save. `force` ends it at once.
pub fn stop(g: &Group, force: bool) -> Problems { stop_with(g, force, Some(&format!("Login Control needs your permission to stop {}.", g.name))) }
/// For Keep Off, which works by itself and so must never raise a prompt.
pub fn stop_quietly(g: &Group) -> Problems { stop_with(g, false, None) }
fn stop_with(g: &Group, force: bool, why: Option<&str>) -> Problems {
    if protected(g) { return vec![format!("{} is protected.", g.name)]; }
    if !force {
        // A frozen process can't react to being asked to quit, so wake it first.
        let frozen: Vec<&Proc> = g.procs.iter().filter(|p| p.paused).collect();
        if !frozen.is_empty() { send(libc::SIGCONT, &frozen, why); }
        let mut asked = false;
        for p in g.procs.iter().filter(|p| procs::still_same(p)) {
            if let Some(r) = NSRunningApplication::runningApplicationWithProcessIdentifier(p.pid) {
                let bundle = r.bundleURL().and_then(|u| u.path()).map(|s| s.to_string());
                if bundle.is_some() && bundle == g.app { asked |= r.terminate(); }
            }
        }
        if asked { return vec![]; }
    }
    let list: Vec<&Proc> = g.procs.iter().rev().collect();
    send(if force { libc::SIGKILL } else { libc::SIGTERM }, &list, why)
}
pub fn pause(g: &Group) -> Problems {
    if protected(g) { return vec![format!("{} is protected.", g.name)]; }
    send(libc::SIGSTOP, &g.procs.iter().collect::<Vec<_>>(), Some(&format!("Login Control needs your permission to pause {}.", g.name)))
}
pub fn resume(g: &Group) -> Problems {
    send(libc::SIGCONT, &g.procs.iter().rev().collect::<Vec<_>>(), Some(&format!("Login Control needs your permission to resume {}.", g.name)))
}
pub fn alive(g: &Group) -> bool { g.procs.iter().any(procs::still_same) }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OffBy { Launchd, LoginList, SystemSettings, Nothing }

pub fn off_by(i: &Item) -> OffBy {
    match i.kind {
        _ if i.label.as_ref().is_some_and(|l| l.starts_with("com.apple.")) => OffBy::Nothing,
        Kind::Agent | Kind::Helper | Kind::Daemon if i.label.is_some() => OffBy::Launchd,
        // Only a whole app is in the Open at Login list. An app inside another app manages itself.
        Kind::LoginApp if i.app.is_some() => OffBy::LoginList,
        Kind::Cron | Kind::Leftover => OffBy::Nothing,
        _ => OffBy::SystemSettings,
    }
}

fn launchctl(cmds: &[Vec<String>], admin: bool, reason: &str) -> Result<(), String> {
    if admin {
        let line: Vec<String> = cmds.iter().map(|c| format!("/bin/launchctl {}", c.iter().map(|a| shell::quote(a)).collect::<Vec<_>>().join(" "))).collect();
        return as_admin(&line.join("; "), reason).map(drop);
    }
    let mut last = Ok(());
    for c in cmds {
        let args: Vec<&str> = c.iter().map(String::as_str).collect();
        let r = shell::run("/bin/launchctl", &args, Duration::from_secs(20));
        last = if r.ok { Ok(()) } else { Err(r.err.trim().to_string()) };
    }
    last
}
fn domain(system: bool) -> String { if system { "system".into() } else { format!("gui/{}", uid()) } }
fn words(w: &[&str]) -> Vec<String> { w.iter().map(|s| s.to_string()).collect() }

fn system_events(script: &str, arg: &str) -> Result<String, String> {
    let r = shell::run("/usr/bin/osascript", &["-e", script, arg], PATIENT);
    if r.ok { Ok(r.out) }
    else if r.err.contains("-1743") { Err("macOS blocked this. Allow it in System Settings > Privacy & Security > Automation > Login Control > System Events.".into()) }
    else { Err(r.err.trim().to_string()) }
}

pub fn turn_off(i: &Item) -> Result<TurnedOff, String> {
    let system = i.kind == Kind::Daemon;
    let mut t = TurnedOff { name: i.name.clone(), label: None, plist: None, app: None, system_wide: system, date: now() };
    match off_by(i) {
        OffBy::Launchd => {
            let label = i.label.clone().unwrap_or_default();
            let target = format!("{}/{label}", domain(system));
            // bootout fails harmlessly when it isn't loaded. The last result, disable, is the one that counts.
            launchctl(&[words(&["bootout", &target]), words(&["disable", &target])], system,
                      &format!("Login Control needs your permission to turn off {}.", i.name))?;
            t.label = Some(label);
            t.plist = i.plist.clone();
        }
        OffBy::LoginList => {
            let app = i.app.clone().unwrap_or_default();
            let out = system_events("on run argv\ntell application \"System Events\"\nset n to count of (every login item whose path is (item 1 of argv))\nif n is 0 then return \"none\"\ndelete (every login item whose path is (item 1 of argv))\nend tell\nreturn \"ok\"\nend run", &app)?;
            if out.contains("none") { return Err(format!("{} manages this itself. Turn it off in System Settings.", i.name)); }
            t.app = Some(app);
        }
        _ => return Err(format!("Only System Settings can change {}.", i.name)),
    }
    Ok(t)
}

/// For something that was turned off elsewhere, so there is no saved entry.
pub fn as_turned_off(i: &Item) -> TurnedOff {
    let list = off_by(i) == OffBy::LoginList;
    TurnedOff { name: i.name.clone(), label: i.label.clone().filter(|_| !list), plist: i.plist.clone().filter(|_| !list), app: i.app.clone().filter(|_| list), system_wide: i.kind == Kind::Daemon, date: now() }
}

pub fn turn_on(t: &TurnedOff) -> Result<(), String> {
    if let Some(app) = &t.app {
        return system_events("on run argv\ntell application \"System Events\" to make new login item at end with properties {path:(item 1 of argv), hidden:false}\nend run", app).map(drop);
    }
    let label = t.label.as_deref().ok_or("There is nothing to turn on.")?;
    let d = domain(t.system_wide);
    let mut cmds = vec![words(&["enable", &format!("{d}/{label}")])];
    if let Some(p) = t.plist.as_deref().filter(|p| Path::new(p).exists()) { cmds.push(words(&["bootstrap", &d, p])); }
    launchctl(&cmds, t.system_wide, &format!("Login Control needs your permission to turn {} back on.", t.name))
}

/// Must not run on the main thread: Finder may need to show its own password window meanwhile.
pub fn trash(paths: &[String], name: &str, rules: &Rules) -> (Problems, Removed) {
    let mut problems = vec![];
    let mut files = vec![];
    let mut hard = vec![];
    for p in paths {
        if !rules.removable(p) {
            problems.push(format!("Left alone, because it’s outside the folders this app may touch: {p}"));
            continue;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(p));
        let mut to = None;
        match NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, Some(&mut to)) {
            Ok(()) => files.push((p.clone(), to.and_then(|u| u.path()).map(|s| s.to_string()).unwrap_or_default())),
            Err(_) => hard.push(p.clone()),
        }
    }
    if !hard.is_empty() {
        let urls: Vec<_> = hard.iter().map(|p| NSURL::fileURLWithPath(&NSString::from_str(p))).collect();
        let (tx, rx) = mpsc::channel();
        let done = block2::RcBlock::new(move |map: std::ptr::NonNull<NSDictionary<NSURL, NSURL>>, err: *mut NSError| {
            let map = unsafe { map.as_ref() };
            let (keys, vals) = map.to_vecs();
            let moved: Vec<(String, String)> = keys.iter().zip(vals.iter())
                .filter_map(|(a, b)| Some((a.path()?.to_string(), b.path()?.to_string()))).collect();
            let _ = tx.send((moved, unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string())));
        });
        NSWorkspace::sharedWorkspace().recycleURLs_completionHandler(&NSArray::from_retained_slice(&urls), Some(&done));
        let (moved, err) = rx.recv_timeout(PATIENT).unwrap_or_default();
        files.extend(moved);
        for p in hard.iter().filter(|p| Path::new(p).symlink_metadata().is_ok()) {
            problems.push(format!("Couldn’t move {p}: {}", err.as_deref().unwrap_or("macOS refused")));
        }
    }
    (problems, Removed { name: name.into(), date: now(), files })
}

/// Moves things from the Trash to where they were. Returns what is still left to put back.
pub fn put_back(r: &Removed) -> (Problems, Removed) {
    let mut problems = vec![];
    let mut rest = Removed { files: vec![], ..r.clone() };
    for (from, to) in &r.files {
        if Path::new(to).symlink_metadata().is_err() {
            problems.push(format!("No longer in the Trash: {from}"));
        } else if Path::new(from).symlink_metadata().is_ok() {
            problems.push(format!("Something is already at {from}"));
            rest.files.push((from.clone(), to.clone()));
        } else if let Err(e) = std::fs::rename(to, from) {
            problems.push(format!("Couldn’t put back {from}. Use Put Back in the Trash instead. ({e})"));
            rest.files.push((from.clone(), to.clone()));
        }
    }
    (problems, rest)
}

/// Startup items that this app itself can switch off for a group.
pub fn switchable<'a>(g: &Group, items: &'a [Item]) -> Vec<&'a Item> {
    grouping::items_for(g, items).into_iter().filter(|i| i.enabled && matches!(off_by(i), OffBy::Launchd | OffBy::LoginList)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leftovers::tests::fake;
    use std::process::{Child, Command};

    /// Signals in these tests only ever go to a `sleep` started here.
    fn dummy() -> (Child, Group) {
        let c = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let p = procs::one(c.id() as i32).unwrap();
        let g = Group { id: "t".into(), name: "dummy".into(), app: None, label: None, path: p.path.clone(), is_system: false, procs: vec![p] };
        (c, g)
    }
    #[test]
    fn pause_resume_stop() {
        let (mut c, g) = dummy();
        let paused = || procs::one(g.procs[0].pid).unwrap().paused;
        let wait = || std::thread::sleep(Duration::from_millis(150));
        assert!(pause(&g).is_empty()); wait(); assert!(paused());
        assert!(resume(&g).is_empty()); wait(); assert!(!paused());
        assert!(stop(&g, false).is_empty());
        assert!(!c.wait().unwrap().success());
        assert!(!alive(&g));
    }
    #[test]
    fn never_signals_a_reused_number_macos_or_itself() {
        let (mut c, mut g) = dummy();
        let real = g.procs[0].started.clone();
        g.procs[0].started = "Fri Jan 1 00:00:00 2021".into();
        stop(&g, true);
        std::thread::sleep(Duration::from_millis(150));
        assert!(c.try_wait().unwrap().is_none());
        g.procs[0].started = real;
        g.is_system = true;
        assert!(!stop(&g, true).is_empty());
        g.is_system = false;
        g.procs.push(procs::one(std::process::id() as i32).unwrap());
        assert!(!pause(&g).is_empty());
        assert!(c.try_wait().unwrap().is_none());
        c.kill().unwrap();
        c.wait().unwrap();
    }
    #[test]
    fn trash_then_put_back() {
        let (t, rules) = fake("trash");
        let app = format!("{t}/Applications/Dummy.app");
        let (p, r) = trash(&[app.clone(), format!("{t}/home/Documents/Dummy")], "Dummy", &rules);
        assert_eq!((p.len(), r.files.len()), (1, 1), "{p:?}");
        assert!(!Path::new(&app).exists());
        let (p, rest) = put_back(&r);
        assert!(p.is_empty() && rest.files.is_empty(), "{p:?}");
        assert!(Path::new(&format!("{app}/Contents/Info.plist")).exists());
        assert!(Path::new(&format!("{t}/home/Documents/Dummy")).exists());
        std::fs::remove_dir_all(t).unwrap();
    }
    /// Loads a pretend agent into launchd, so it only runs when asked for: cargo test -- --ignored
    #[test]
    #[ignore]
    fn turn_off_then_on_a_real_agent() {
        let label = "com.logincontrol.selftest";
        let path = std::env::temp_dir().join(format!("{label}.plist")).to_str().unwrap().to_string();
        std::fs::write(&path, format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>/bin/sleep</string><string>90</string></array><key>KeepAlive</key><true/></dict></plist>")).unwrap();
        let loaded = || crate::startup::jobs().values().any(|l| l == label);
        let settle = || std::thread::sleep(Duration::from_millis(1500));
        launchctl(&[words(&["bootstrap", &domain(false), &path])], false, "").unwrap();
        settle(); assert!(loaded());
        let item: Item = serde_json::from_value(serde_json::json!({"id": "x", "name": "Self test", "kind": "Agent", "label": label, "plist": path,
            "program": null, "app": null, "enabled": true, "always_restarts": true, "every_seconds": null, "developer": null})).unwrap();
        let off = turn_off(&item).unwrap();
        settle(); assert!(!loaded(), "it must stay stopped even though it restarts itself");
        turn_on(&off).unwrap();
        settle(); assert!(loaded());
        launchctl(&[words(&["bootout", &format!("{}/{label}", domain(false))])], false, "").unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
