use lccore::{grouping, insight, maker, procs, startup};

fn main() {
    let home = std::env::var("HOME").expect("HOME");
    let uid = unsafe { libc::getuid() };
    let t = std::time::Instant::now();
    let scan = startup::scan(&home, uid, &[]);
    let ps = procs::all();
    let groups = grouping::group(&ps, &startup::jobs(), &home, &maker::same);
    println!("{} processes, {} groups, {:.1?}", ps.len(), groups.len(), t.elapsed());
    for g in groups.iter().filter(|g| !g.is_system) {
        println!("RUN  {} | {} MB | {} | root:{} | {}", g.name, g.memory() / 1_048_576, g.procs.len(), g.runs_as_root(), g.app.as_ref().unwrap_or(&g.path));
        if std::env::args().any(|a| a == "--look") {
            let s = insight::Subject { path: g.app.clone().unwrap_or(g.path.clone()), label: g.label.clone(), plist: None, pids: g.procs.iter().map(|p| p.pid).collect() };
            let t = std::time::Instant::now();
            println!("LOOK {:.1?} {:?}", t.elapsed(), insight::look(&s, &home));
        }
    }
    for i in &scan {
        if std::env::args().any(|a| a == "--look") && let Some(p) = i.subject() {
            let s = insight::Subject { path: p.into(), label: i.label.clone(), plist: i.plist.clone(), pids: vec![] };
            println!("LOOK {:?}", insight::look(&s, &home));
        }
        println!("BOOT {:?} | {} | on:{} | {:?} | {:?}", i.kind, i.name, i.enabled, i.label, i.subject());
    }
}
