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
    if std::env::args().any(|a| a == "--extensions") {
        for e in lccore::extensions::find(&home) { println!("EXT {} | {} | on {:?} | store {:?} | all sites {} | {:?} | {} sites | {:?}", e.browser, e.name, e.on, e.from_store, e.every_site, e.powers, e.sites.len(), e.installed); }
    }
    if std::env::args().any(|a| a == "--orphans") {
        let r = lccore::leftovers::Rules::new(&home);
        let labels: Vec<String> = startup::scan(&home, unsafe { libc::getuid() }, &[]).into_iter().filter_map(|i| i.label).collect();
        let t = std::time::Instant::now();
        let here = lccore::orphans::Installed::find(&r, &labels);
        let now = lccore::actions::now();
        for o in lccore::orphans::find(&r, &here, insight::catalog::saved(&std::env::var("LC_CATALOG_HOME").unwrap_or(home.clone())).as_deref(), false) {
            println!("ORPHAN {} | {} files | {} MB | {} days | maker here: {} | likely: {}", o.name, o.files.len(), o.size() >> 20, o.changed.map_or(-1, |c| (now as i64 - c) / 86_400), o.maker_here, o.likely(now as i64));
        }
        println!("{} apps, {} identifiers, {:.1?}", lccore::orphans::apps(&r).len(), here.ids.len(), t.elapsed());
    }
}
