//! Native AppKit front end: sidebar, table, inspector, toolbar, menu bar and alerts.
//! Everything here runs on the main thread. Scans and actions run on worker threads and report back.
use crate::view::{self, Act, COLUMNS, Data, Info, Row, SECTIONS, Section};
use dispatch2::DispatchQueue;
use lccore::actions::{self, Problems};
use lccore::grouping::{self, Group};
use lccore::history::{History, Sighting, TurnedOff};
use lccore::leftovers::{Leftover, Rules};
use lccore::startup::{self, Item, Kind};
use lccore::{maker, procs, update};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

thread_local!(static APP: OnceCell<Retained<Controller>> = const { OnceCell::new() });
static BUSY: AtomicBool = AtomicBool::new(false);
static RESCAN: AtomicBool = AtomicBool::new(true);
/// The last full list the person asked for, shared with the watching thread.
static FULL: Mutex<Vec<Item>> = Mutex::new(Vec::new());
/// Set while the first full list is on its way in, so it doesn't count as a wave of new arrivals.
static EXPECTED: AtomicBool = AtomicBool::new(false);

fn ns(s: &str) -> Retained<NSString> { NSString::from_str(s) }
fn home() -> String { std::env::var("HOME").unwrap_or_default() }
fn rules() -> Rules {
    #[allow(unused_mut)]
    let mut r = Rules::new(&home());
    #[cfg(debug_assertions)]
    r.app_folders.extend(std::env::var("LC_APPS")); // A folder of pretend apps, for testing.
    r
}
/// Short enough for a column: day, month and time, in the person's own format.
fn date_short(t: i64) -> String {
    thread_local!(static F: Retained<NSDateFormatter> = {
        let f = NSDateFormatter::new();
        f.setLocalizedDateFormatFromTemplate(&ns("dMMMjmm"));
        f
    });
    F.with(|f| f.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(t as f64)).to_string())
}
fn date_text(t: i64) -> String {
    let d = NSDate::dateWithTimeIntervalSince1970(t as f64);
    NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(&d, NSDateFormatterStyle::MediumStyle, NSDateFormatterStyle::ShortStyle).to_string()
}
/// Runs `f` with the controller on the main thread, from any thread.
fn on_main(f: impl FnOnce(&Controller) + Send + 'static) {
    DispatchQueue::main().exec_async(move || APP.with(|a| if let Some(c) = a.get() { f(c) }));
}

struct Views {
    window: Retained<NSWindow>,
    sidebar: Retained<NSTableView>,
    table: Retained<NSTableView>,
    details: Retained<NSStackView>,
    empty: Retained<NSTextField>,
    status: Retained<NSStatusItem>,
}

pub struct Ivars {
    views: OnceCell<Views>,
    data: RefCell<Data>,
    history: RefCell<History>,
    rows: RefCell<Vec<Row>>,
    section: Cell<Section>,
    selected: RefCell<Option<String>>,
    shown: RefCell<Option<Info>>,
    search: RefCell<String>,
    apple: Cell<bool>,
    filling: Cell<bool>,
    scanned: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LCController"]
    #[ivars = Ivars]
    pub struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_launch(&self, _n: &NSNotification) { self.launch(); }
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn stay_open(&self, _a: &NSApplication) -> bool { false }
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _a: &NSApplication, _v: bool) -> bool { self.show_window(); true }
    }

    unsafe impl NSTableViewDataSource for Controller {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, t: &NSTableView) -> NSInteger {
            if self.is_sidebar(t) { SECTIONS.len() as NSInteger } else { self.ivars().rows.borrow().len() as NSInteger }
        }
        #[unsafe(method(tableView:sortDescriptorsDidChange:))]
        fn resort(&self, _t: &NSTableView, _old: &NSArray<NSSortDescriptor>) { self.reload(); }
    }

    unsafe impl NSControlTextEditingDelegate for Controller {}

    unsafe impl NSTableViewDelegate for Controller {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(&self, t: &NSTableView, col: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> { self.make_cell(t, col, row as usize) }
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn picked(&self, n: &NSNotification) {
            if self.ivars().filling.get() { return; }
            let Some(v) = self.ivars().views.get() else { return };
            if n.object().is_some_and(|o| Retained::as_ptr(&o).cast::<NSTableView>() == Retained::as_ptr(&v.sidebar)) {
                if let Some(s) = SECTIONS.get(v.sidebar.selectedRow() as usize) { self.go(s.0); }
            } else {
                let id = self.ivars().rows.borrow().get(v.table.selectedRow() as usize).map(|r| r.id.clone());
                *self.ivars().selected.borrow_mut() = id;
                self.refresh_details();
            }
        }
    }

    unsafe impl NSToolbarDelegate for Controller {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn toolbar_item(&self, _t: &NSToolbar, id: &NSString, _f: bool) -> Option<Retained<NSToolbarItem>> { self.make_toolbar_item(id) }
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn toolbar_default(&self, _t: &NSToolbar) -> Retained<NSArray<NSString>> { toolbar_ids() }
        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn toolbar_allowed(&self, _t: &NSToolbar) -> Retained<NSArray<NSString>> { toolbar_ids() }
    }

    unsafe impl NSMenuDelegate for Controller {
        #[unsafe(method(menuNeedsUpdate:))]
        fn fill_menu(&self, m: &NSMenu) { self.fill_status_menu(m); }
    }

    unsafe impl NSMenuItemValidation for Controller {
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, m: &NSMenuItem) -> bool { self.menu_item_ok(m) }
    }

    impl Controller {
        #[unsafe(method(act:))]
        fn act(&self, sender: &NSObject) {
            let tag: NSInteger = unsafe { msg_send![sender, tag] };
            if let Some(a) = Act::ALL.get(tag as usize) { self.perform(*a); }
        }
        #[unsafe(method(goTo:))]
        fn go_to(&self, m: &NSMenuItem) {
            self.show_window();
            if let (Some(v), true) = (self.ivars().views.get(), (m.tag() as usize) < SECTIONS.len()) {
                v.sidebar.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(m.tag() as usize), false);
            }
        }
        #[unsafe(method(rescan:))]
        fn rescan(&self, _s: Option<&AnyObject>) { RESCAN.store(true, Ordering::SeqCst); }
        #[unsafe(method(toggleApple:))]
        fn toggle_apple(&self, _s: Option<&AnyObject>) { self.ivars().apple.set(!self.ivars().apple.get()); self.reload(); }
        #[unsafe(method(knowAll:))]
        fn know_all(&self, _s: Option<&AnyObject>) {
            let ids: Vec<String> = self.ivars().history.borrow().arrivals().iter().map(|a| a.0.clone()).collect();
            self.know(&ids);
        }
        #[unsafe(method(searched:))]
        fn searched(&self, f: &NSSearchField) { *self.ivars().search.borrow_mut() = f.stringValue().to_string(); self.reload(); }
        #[unsafe(method(find:))]
        fn find(&self, _s: Option<&AnyObject>) {
            let Some(v) = self.ivars().views.get() else { return };
            for i in v.window.toolbar().map(|t| t.items().to_vec()).unwrap_or_default() {
                if let Ok(s) = i.downcast::<NSSearchToolbarItem>() { s.beginSearchInteraction(); }
            }
        }
        #[unsafe(method(checkForUpdates:))]
        fn check_for_updates(&self, _s: Option<&AnyObject>) { self.look_for_update(); }
        #[unsafe(method(openWindow:))]
        fn open_window(&self, _s: Option<&AnyObject>) { self.show_window(); }
    }
);

fn toolbar_ids() -> Retained<NSArray<NSString>> {
    unsafe {
        NSArray::from_slice(&[NSToolbarToggleSidebarItemIdentifier, NSToolbarSidebarTrackingSeparatorItemIdentifier, NSToolbarFlexibleSpaceItemIdentifier,
            &*ns("rescan"), &*ns("search"), NSToolbarInspectorTrackingSeparatorItemIdentifier, NSToolbarFlexibleSpaceItemIdentifier, NSToolbarToggleInspectorItemIdentifier])
    }
}

fn label(text: &str, font: &NSFont, color: &NSColor, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&ns(text), mtm);
    l.setFont(Some(font));
    l.setTextColor(Some(color));
    l.setSelectable(true);
    l
}
fn pin(child: &NSView, parent: &NSView, inset: f64) {
    child.setTranslatesAutoresizingMaskIntoConstraints(false);
    parent.addSubview(child);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        child.leadingAnchor().constraintEqualToAnchor_constant(&parent.leadingAnchor(), inset),
        child.trailingAnchor().constraintEqualToAnchor_constant(&parent.trailingAnchor(), -inset),
        child.topAnchor().constraintEqualToAnchor_constant(&parent.topAnchor(), inset),
        child.bottomAnchor().constraintEqualToAnchor_constant(&parent.bottomAnchor(), -inset),
    ]));
}
fn scroller(doc: &NSView, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let s = NSScrollView::new(mtm);
    s.setDocumentView(Some(doc));
    s.setHasVerticalScroller(true);
    s.setAutohidesScrollers(true);
    s
}
fn stack(mtm: MainThreadMarker, spacing: f64) -> Retained<NSStackView> {
    let s = NSStackView::new(mtm);
    s.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    s.setAlignment(NSLayoutAttribute::Leading);
    s.setSpacing(spacing);
    s
}
fn controller_for(view: &NSView, mtm: MainThreadMarker) -> Retained<NSViewController> {
    let c = NSViewController::new(mtm);
    c.setView(view);
    c
}

// A plain NSView draws from the bottom up. Scrolling text should start at the top.
define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "LCTopView"]
    struct TopView;
    impl TopView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
    }
);
impl TopView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> { let this = Self::alloc(mtm).set_ivars(()); unsafe { msg_send![super(this), init] } }
}

/// A scroll view whose stack is as wide as the pane and grows downwards.
fn top_scroll(s: &NSStackView, inset: f64, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let doc = TopView::new(mtm);
    pin(s, &doc, inset);
    let scroll = scroller(&doc, mtm);
    scroll.setDrawsBackground(false);
    doc.setTranslatesAutoresizingMaskIntoConstraints(false);
    let clip = scroll.contentView();
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        doc.leadingAnchor().constraintEqualToAnchor(&clip.leadingAnchor()),
        doc.trailingAnchor().constraintEqualToAnchor(&clip.trailingAnchor()),
        doc.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
    ]));
    scroll
}

impl Controller {
    fn create(mtm: MainThreadMarker) -> Retained<Self> {
        let path = std::path::PathBuf::from(home()).join("Library/Application Support/Login Control/history.json");
        #[cfg(debug_assertions)]
        let path = std::env::var_os("LC_HISTORY").map_or(path, Into::into);
        let this = Self::alloc(mtm).set_ivars(Ivars {
            views: OnceCell::new(), data: RefCell::default(), history: RefCell::new(History::open(path, actions::now())), rows: RefCell::default(),
            section: Cell::new(Section::Running), selected: RefCell::default(), shown: RefCell::default(), search: RefCell::default(),
            apple: Cell::new(false), filling: Cell::new(false), scanned: Cell::new(false),
        });
        unsafe { msg_send![super(this), init] }
    }
    fn menu_item_ok(&self, m: &NSMenuItem) -> bool {
        let action = m.action();
        if action == Some(sel!(act:)) {
            let busy = BUSY.load(Ordering::SeqCst);
            let shown = self.ivars().shown.borrow();
            let a = Act::ALL.get(m.tag() as usize);
            if a == Some(&Act::FullList) { return !busy; }
            return a.is_some_and(|a| shown.as_ref().is_some_and(|i| i.acts.contains(a)) && (!busy || matches!(a, Act::Reveal | Act::Settings | Act::Known)));
        }
        if action == Some(sel!(toggleApple:)) {
            m.setState(if self.ivars().apple.get() { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        if action == Some(sel!(checkForUpdates:)) { return !BUSY.load(Ordering::SeqCst); }
        if action == Some(sel!(knowAll:)) { return !self.ivars().history.borrow().arrivals().is_empty(); }
        true
    }
    fn is_sidebar(&self, t: &NSTableView) -> bool { t.tag() == 1 }

    // MARK: Building the window

    fn launch(&self) {
        let mtm = self.mtm();
        self.build_menus(mtm);

        let sidebar = NSTableView::new(mtm);
        sidebar.setTag(1);
        sidebar.setStyle(NSTableViewStyle::SourceList);
        sidebar.setHeaderView(None);
        sidebar.setAllowsEmptySelection(false);
        sidebar.setRowSizeStyle(NSTableViewRowSizeStyle::Default);
        sidebar.addTableColumn(&NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns("section")));
        let side_scroll = scroller(&sidebar, mtm);
        side_scroll.setDrawsBackground(false);

        let table = NSTableView::new(mtm);
        table.setStyle(NSTableViewStyle::Inset);
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setRowHeight(24.0);
        table.setAllowsMultipleSelection(false);
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle);
        for (id, title, width) in COLUMNS {
            let c = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns(id));
            c.setTitle(&ns(title));
            c.setWidth(width);
            c.setMinWidth(50.0);
            // Numbers and dates are most useful biggest or newest first.
            let up = !matches!(id, "memory" | "cpu" | "date");
            c.setSortDescriptorPrototype(Some(&NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&ns(id)), up)));
            if matches!(id, "memory" | "cpu") { c.headerCell().setAlignment(NSTextAlignment::Right); }
            table.addTableColumn(&c);
        }
        unsafe { table.setMenu(Some(&self.item_menu(mtm))) };
        let content = NSView::new(mtm);
        let table_scroll = scroller(&table, mtm);
        table_scroll.setHasHorizontalScroller(true);
        pin(&table_scroll, &content, 0.0);
        let empty = label("", &NSFont::systemFontOfSize(13.0), &NSColor::secondaryLabelColor(), mtm);
        empty.setAlignment(NSTextAlignment::Center);
        empty.setSelectable(false);
        empty.setTranslatesAutoresizingMaskIntoConstraints(false);
        content.addSubview(&empty);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            empty.centerXAnchor().constraintEqualToAnchor(&content.centerXAnchor()),
            empty.centerYAnchor().constraintEqualToAnchor(&content.centerYAnchor()),
            empty.widthAnchor().constraintLessThanOrEqualToConstant(320.0),
        ]));

        let details = stack(mtm, 10.0);
        let detail_scroll = top_scroll(&details, 16.0, mtm);

        let split = NSSplitViewController::new(mtm);
        let left = NSSplitViewItem::sidebarWithViewController(&controller_for(&side_scroll, mtm));
        left.setMinimumThickness(190.0);
        left.setMaximumThickness(280.0);
        let middle = NSSplitViewItem::splitViewItemWithViewController(&controller_for(&content, mtm));
        middle.setMinimumThickness(420.0);
        let right = NSSplitViewItem::inspectorWithViewController(&controller_for(&detail_scroll, mtm));
        right.setMinimumThickness(270.0);
        right.setMaximumThickness(420.0);
        for i in [&left, &middle, &right] { split.addSplitViewItem(i); }

        let mask = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
        let size = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1340.0, 760.0));
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), size, mask, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns("Running Now"));
        window.setContentViewController(Some(&split));
        window.setContentSize(size.size);
        window.setContentMinSize(NSSize::new(960.0, 480.0));
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
        let bar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), &ns("LoginControlToolbar"));
        bar.setDelegate(Some(ProtocolObject::from_ref(self)));
        bar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        window.setToolbar(Some(&bar));
        window.center();
        window.setFrameAutosaveName(&ns("LoginControlWindow"));

        let status = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        status.setMenu(Some(&menu));

        let _ = self.ivars().views.set(Views { window, sidebar, table, details, empty, status });
        let v = self.ivars().views.get().expect("just set");
        unsafe {
            for t in [&v.sidebar, &v.table] {
                t.setDataSource(Some(ProtocolObject::from_ref(self)));
                t.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
        }
        v.table.setSortDescriptors(&NSArray::from_retained_slice(&[NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&ns("memory")), false)]));
        v.sidebar.reloadData();
        v.sidebar.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
        self.go(Section::Running);
        self.update_status();
        self.show_window();
        self.fit_columns(v);
        if let Some(p) = self.ivars().history.borrow_mut().load_problem.take() { on_main(move |c| c.tell("History was reset", &p)); }
        *FULL.lock().unwrap() = self.ivars().history.borrow().full().map(|f| f.1.clone()).unwrap_or_default();
        start_watching();
        #[cfg(debug_assertions)]
        rehearse();
    }

    fn show_window(&self) {
        if let Some(v) = self.ivars().views.get() { v.window.makeKeyAndOrderFront(None); }
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
    }

    fn add(&self, m: &NSMenu, title: &str, action: Option<Sel>, key: &str, mine: bool) -> Retained<NSMenuItem> {
        let i = unsafe { m.addItemWithTitle_action_keyEquivalent(&ns(title), action, &ns(key)) };
        if mine { unsafe { i.setTarget(Some(self)) }; }
        i
    }
    fn add_act(&self, m: &NSMenu, a: Act, key: &str) -> Retained<NSMenuItem> {
        let i = self.add(m, a.title(), Some(sel!(act:)), key, true);
        i.setTag(Act::ALL.iter().position(|x| *x == a).unwrap_or(99) as NSInteger);
        i
    }
    fn item_menu(&self, mtm: MainThreadMarker) -> Retained<NSMenu> {
        let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("Item"));
        self.add_act(&m, Act::Stop, "");
        self.add_act(&m, Act::KeepOff, "");
        self.add_act(&m, Act::Pause, "p").setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        self.add_act(&m, Act::Resume, "r").setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        self.add_act(&m, Act::Force, "");
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::TurnOff, "");
        self.add_act(&m, Act::TurnOn, "");
        self.add_act(&m, Act::Settings, "");
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::Known, "k");
        self.add_act(&m, Act::Reveal, "o").setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::PutBack, "");
        self.add_act(&m, Act::Uninstall, "\u{8}");
        m
    }
    fn build_menus(&self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        let bar = NSMenu::new(mtm);
        let sub = |title: &str| {
            let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(title));
            let i = NSMenuItem::new(mtm);
            i.setSubmenu(Some(&m));
            bar.addItem(&i);
            m
        };
        let line = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));
        let m = sub("Login Control");
        self.add(&m, "About Login Control", Some(sel!(orderFrontStandardAboutPanel:)), "", false);
        self.add(&m, "Check for Updates…", Some(sel!(checkForUpdates:)), "", true);
        line(&m);
        self.add(&m, "Hide Login Control", Some(sel!(hide:)), "h", false);
        self.add(&m, "Hide Others", Some(sel!(hideOtherApplications:)), "h", false).setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        self.add(&m, "Show All", Some(sel!(unhideAllApplications:)), "", false);
        line(&m);
        self.add(&m, "Quit Login Control", Some(sel!(terminate:)), "q", false);
        let m = sub("File");
        self.add(&m, "Open Main Window", Some(sel!(openWindow:)), "0", true);
        self.add(&m, "Close Window", Some(sel!(performClose:)), "w", false);
        let m = sub("Edit");
        self.add(&m, "Cut", Some(sel!(cut:)), "x", false);
        self.add(&m, "Copy", Some(sel!(copy:)), "c", false);
        self.add(&m, "Paste", Some(sel!(paste:)), "v", false);
        self.add(&m, "Select All", Some(sel!(selectAll:)), "a", false);
        line(&m);
        self.add(&m, "Find", Some(sel!(find:)), "f", true);
        let m = sub("View");
        for (n, s) in SECTIONS.iter().enumerate() { self.add(&m, s.1, Some(sel!(goTo:)), &(n + 1).to_string(), true).setTag(n as NSInteger); }
        line(&m);
        self.add(&m, "Check Again", Some(sel!(rescan:)), "r", true);
        self.add_act(&m, Act::FullList, "");
        self.add(&m, "Show Parts of macOS", Some(sel!(toggleApple:)), "", true);
        self.add(&m, "I Recognise Everything New", Some(sel!(knowAll:)), "", true);
        line(&m);
        self.add(&m, "Toggle Sidebar", Some(sel!(toggleSidebar:)), "s", false).setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
        self.add(&m, "Toggle Inspector", Some(sel!(toggleInspector:)), "i", false).setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
        let i = NSMenuItem::new(mtm);
        i.setSubmenu(Some(&self.item_menu(mtm)));
        bar.addItem(&i);
        let m = sub("Window");
        self.add(&m, "Minimize", Some(sel!(performMiniaturize:)), "m", false);
        self.add(&m, "Zoom", Some(sel!(performZoom:)), "", false);
        app.setWindowsMenu(Some(&m));
        app.setHelpMenu(Some(&sub("Help")));
        app.setMainMenu(Some(&bar));
    }

    fn make_toolbar_item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let mtm = self.mtm();
        match id.to_string().as_str() {
            "rescan" => {
                let i = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm), id);
                i.setLabel(&ns("Check Again"));
                i.setToolTip(Some(&ns("Check again")));
                i.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("arrow.clockwise"), Some(&ns("Check again"))).as_deref());
                i.setBordered(true);
                unsafe { i.setTarget(Some(self)); i.setAction(Some(sel!(rescan:))); }
                Some(i)
            }
            "search" => {
                let i = NSSearchToolbarItem::initWithItemIdentifier(NSSearchToolbarItem::alloc(mtm), id);
                let f = i.searchField();
                unsafe { f.setTarget(Some(self)); f.setAction(Some(sel!(searched:))); }
                Some(i.into_super())
            }
            _ => None, // The rest are Apple's own standard items.
        }
    }

    fn make_cell(&self, t: &NSTableView, col: Option<&NSTableColumn>, row: usize) -> Option<Retained<NSView>> {
        let mtm = self.mtm();
        let key = col?.identifier();
        let k = key.to_string();
        let side = self.is_sidebar(t);
        let pictured = side || k == "name";
        let reused = unsafe { t.makeViewWithIdentifier_owner(&key, None) }.and_then(|v| v.downcast::<NSTableCellView>().ok());
        let cell = reused.unwrap_or_else(|| {
            let c = NSTableCellView::new(mtm);
            c.setIdentifier(Some(&key));
            let text = NSTextField::labelWithString(&ns(""), mtm);
            text.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            text.setTranslatesAutoresizingMaskIntoConstraints(false);
            c.addSubview(&text);
            let mut rules = vec![text.centerYAnchor().constraintEqualToAnchor(&c.centerYAnchor()),
                                 text.trailingAnchor().constraintEqualToAnchor_constant(&c.trailingAnchor(), -2.0)];
            if pictured {
                let i = NSImageView::new(mtm);
                i.setTranslatesAutoresizingMaskIntoConstraints(false);
                c.addSubview(&i);
                rules.extend([i.leadingAnchor().constraintEqualToAnchor_constant(&c.leadingAnchor(), 2.0), i.centerYAnchor().constraintEqualToAnchor(&c.centerYAnchor()),
                              i.widthAnchor().constraintEqualToConstant(18.0), i.heightAnchor().constraintEqualToConstant(18.0),
                              text.leadingAnchor().constraintEqualToAnchor_constant(&i.trailingAnchor(), 6.0)]);
                unsafe { c.setImageView(Some(&i)) };
            } else {
                rules.push(text.leadingAnchor().constraintEqualToAnchor_constant(&c.leadingAnchor(), 2.0));
            }
            if matches!(k.as_str(), "memory" | "cpu") {
                text.setAlignment(NSTextAlignment::Right);
                text.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(NSFont::systemFontSize(), unsafe { NSFontWeightRegular })));
            }
            unsafe { c.setTextField(Some(&text)) };
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&rules));
            c
        });
        let (text, image) = if side {
            let s = SECTIONS.get(row)?;
            let n = if s.0 == Section::New { self.ivars().history.borrow().arrivals().len() } else { 0 };
            (if n > 0 { format!("{} ({n})", s.1) } else { s.1.into() }, NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(s.2), None))
        } else {
            let rows = self.ivars().rows.borrow();
            let r = rows.get(row)?;
            (view::cell(r, &k, &date_short), pictured.then(|| NSWorkspace::sharedWorkspace().iconForFile(&ns(&r.icon))))
        };
        if let Some(f) = unsafe { cell.textField() } { f.setStringValue(&ns(&text)); f.setToolTip(Some(&ns(&text))); }
        if let Some(i) = unsafe { cell.imageView() } { i.setImage(image.as_deref()); }
        Some(cell.into_super())
    }

    fn fill_status_menu(&self, m: &NSMenu) {
        let mtm = self.mtm();
        m.removeAllItems();
        let names: Vec<String> = self.ivars().history.borrow().arrivals().iter().take(8).map(|a| a.1.name.clone()).collect();
        if names.is_empty() { self.add(m, "Nothing New in the Background", None, "", false); }
        for n in names { self.add(m, &format!("New: {n}"), Some(sel!(goTo:)), "", true).setTag(2); }
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add(m, "Open Login Control", Some(sel!(openWindow:)), "", true);
        self.add(m, "Quit and Stop Watching", Some(sel!(terminate:)), "", false);
    }
    fn update_status(&self) {
        let Some(b) = self.ivars().views.get().and_then(|v| v.status.button(self.mtm())) else { return };
        let n = self.ivars().history.borrow().arrivals().len();
        let text = if n == 0 { "Login Control: nothing new".to_string() } else { format!("Login Control: {n} new") };
        b.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("eye"), Some(&ns(&text))).as_deref());
        b.setImagePosition(NSCellImagePosition::ImageLeading);
        b.setTitle(&ns(&if n == 0 { String::new() } else { n.to_string() }));
        b.setToolTip(Some(&ns(&text)));
    }

    // MARK: Lists and details

    fn go(&self, s: Section) {
        let Some(v) = self.ivars().views.get() else { return };
        self.ivars().section.set(s);
        *self.ivars().selected.borrow_mut() = None;
        v.window.setTitle(&ns(SECTIONS.iter().find(|x| x.0 == s).map_or("", |x| x.1)));
        for c in v.table.tableColumns().to_vec() {
            let id = c.identifier().to_string();
            c.setHidden(!view::shows(s, &id));
            if id == "date" { c.setTitle(&ns(view::date_title(s))); }
            if let Some(x) = COLUMNS.iter().find(|x| x.0 == id) { c.setWidth(x.2); }
        }
        self.fit_columns(v);
        self.reload();
    }

    fn fit_columns(&self, v: &Views) {
        let Some(clip) = v.table.enclosingScrollView().map(|s| s.contentSize().width) else { return };
        let shown: Vec<_> = v.table.tableColumns().to_vec().into_iter().filter(|c| !c.isHidden()).collect();
        let gap = v.table.intercellSpacing().width;
        let rest: f64 = shown.iter().skip(1).map(|c| c.width() + gap).sum();
        // 36 is the margin the inset table style leaves around its rows.
        if let Some(name) = shown.first() { name.setWidth((clip - rest - gap - 36.0).max(150.0)); }
    }

    fn reload(&self) {
        let Some(v) = self.ivars().views.get() else { return };
        let iv = self.ivars();
        let s = iv.section.get();
        let mut rows = iv.data.borrow().rows(s, &iv.history.borrow(), iv.apple.get(), &iv.search.borrow());
        let order = v.table.sortDescriptors().to_vec().into_iter().filter_map(|d| Some((d.key()?.to_string(), d.ascending()))).find(|(k, _)| view::shows(s, k));
        let (key, up) = order.unwrap_or(match s { Section::Running => ("memory".into(), false), Section::Startup => ("name".into(), true), _ => ("date".into(), false) });
        view::sort(&mut rows, &key, up);

        let total = rows.len();
        let memory: u64 = rows.iter().filter_map(|r| r.memory).sum();
        let mut sub = view::count(total, "item");
        if s == Section::Running { sub += &format!(", {} of memory", view::bytes(memory)); }
        if s == Section::Startup && iv.history.borrow().full().is_none() { sub += ", Open at Login list not loaded"; }
        let hint = if total > 0 { String::new() } else if !iv.scanned.get() { sub = "Checking…".into(); "Looking at what runs on this Mac…".into() }
            else if !iv.search.borrow().is_empty() { "No matches".into() }
            else { match s {
                Section::New => format!("Nothing new.\nWatching since {}. Anything that shows up later appears here.", iv.history.borrow().began().map(|b| date_text(b as i64)).unwrap_or_default()),
                Section::Undo => "What you turn off or uninstall is kept here, so you can undo it.".into(),
                _ => "Nothing to show".into(),
            } };
        if BUSY.load(Ordering::SeqCst) { sub = "Working…".into(); }
        v.window.setSubtitle(&ns(&sub));
        v.empty.setStringValue(&ns(&hint));

        let want = iv.selected.borrow().clone();
        let index = want.and_then(|w| rows.iter().position(|r| r.id == w));
        *iv.rows.borrow_mut() = rows;
        iv.filling.set(true);
        v.table.reloadData();
        match index {
            Some(i) => v.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(i), false),
            None => unsafe { v.table.deselectAll(None) },
        }
        iv.filling.set(false);
        self.refresh_details();
    }

    fn refresh_details(&self) {
        let Some(v) = self.ivars().views.get() else { return };
        let iv = self.ivars();
        let id = iv.selected.borrow().clone();
        let new = match id {
            Some(id) => view::info(&iv.data.borrow(), &iv.history.borrow(), &id, &date_text),
            None if iv.section.get() == Section::Startup => Some(view::full_list_info(&iv.history.borrow(), &date_text)),
            None => None,
        };
        // Rebuilding on every refresh would fight with someone selecting text or using the buttons.
        if *iv.shown.borrow() == new && !v.details.arrangedSubviews().is_empty() { return; }
        let mtm = self.mtm();
        for s in v.details.arrangedSubviews().to_vec() { s.removeFromSuperview(); }
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let normal = NSFont::systemFontOfSize(NSFont::systemFontSize());
        let (first, second) = (NSColor::labelColor(), NSColor::secondaryLabelColor());
        let put = |s: &NSStackView, view: &NSView| s.addArrangedSubview(view);
        match &new {
            None => put(&v.details, &label("Select something to see what it is and what you can do with it.", &normal, &second, mtm)),
            Some(i) => {
                put(&v.details, &label(&i.title, &NSFont::boldSystemFontOfSize(17.0), &first, mtm));
                for (k, t) in &i.facts {
                    let pair = stack(mtm, 1.0);
                    put(&pair, &label(k, &small, &second, mtm));
                    // Long paths have no spaces, so allow a break after each slash.
                    let t = if t.contains('/') { t.replace('/', "/\u{200B}") } else { t.clone() };
                    put(&pair, &label(&t, &normal, &first, mtm));
                    put(&v.details, &pair);
                }
                if !i.note.is_empty() { put(&v.details, &label(&i.note, &normal, &second, mtm)); }
                for a in &i.acts {
                    let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(a.title()), Some(self), Some(sel!(act:)), mtm) };
                    b.setTag(Act::ALL.iter().position(|x| x == a).unwrap_or(99) as NSInteger);
                    if matches!(a, Act::Force | Act::Uninstall) { b.setHasDestructiveAction(true); }
                    let pair = stack(mtm, 2.0);
                    put(&pair, &b);
                    if !a.help().is_empty() { put(&pair, &label(a.help(), &small, &second, mtm)); }
                    put(&v.details, &pair);
                }
            }
        }
        *iv.shown.borrow_mut() = new;
    }

    fn know(&self, ids: &[String]) {
        let r = self.ivars().history.borrow_mut().mark_known(ids);
        self.saved(r);
        self.after_history();
    }
    fn after_history(&self) {
        self.update_status();
        if let Some(v) = self.ivars().views.get() {
            v.sidebar.reloadDataForRowIndexes_columnIndexes(&NSIndexSet::indexSetWithIndex(2), &NSIndexSet::indexSetWithIndex(0));
        }
        self.reload();
    }
    fn note_login(&self, t: &TurnedOff, on: bool) {
        let Some(app) = &t.app else { return };
        let r = self.ivars().history.borrow_mut().note_login_app(app, on);
        self.saved(r);
        *FULL.lock().unwrap() = self.ivars().history.borrow().full().map(|f| f.1.clone()).unwrap_or_default();
    }
    fn saved(&self, r: std::io::Result<()>) {
        if let Err(e) = r { on_main(move |c| c.tell("Couldn’t save the history", &e.to_string())); }
    }

    // MARK: Alerts

    fn alert(&self, title: &str, text: &str, go: Option<(&str, bool)>) -> Retained<NSAlert> {
        let a = NSAlert::new(self.mtm());
        a.setMessageText(&ns(title));
        a.setInformativeText(&ns(text));
        match go {
            None => { a.addButtonWithTitle(&ns("OK")); }
            Some((t, danger)) => {
                let b = a.addButtonWithTitle(&ns(t));
                let cancel = a.addButtonWithTitle(&ns("Cancel"));
                if danger {
                    // Return must not trigger something that loses work.
                    a.setAlertStyle(NSAlertStyle::Warning);
                    b.setHasDestructiveAction(true);
                    b.setKeyEquivalent(&ns(""));
                    cancel.setKeyEquivalent(&ns("\u{1b}"));
                }
            }
        }
        a
    }
    fn sheet(&self, a: &NSAlert, then: impl Fn() + 'static) {
        let Some(v) = self.ivars().views.get() else { return };
        self.show_window();
        let done = block2::RcBlock::new(move |r: NSModalResponse| if r == NSAlertFirstButtonReturn { then() });
        a.beginSheetModalForWindow_completionHandler(&v.window, Some(&done));
    }
    fn tell(&self, title: &str, text: &str) { self.sheet(&self.alert(title, text, None), || {}); }

    // MARK: Updating

    fn look_for_update(&self) {
        begin(|| {
            let r = update::latest();
            on_main(move |c| match r {
                Ok(Some(r)) if update::is_newer(&r.version, update::VERSION) => c.offer_update(r),
                Ok(Some(_)) => c.tell("You’re up to date", &format!("Login Control {} is the newest version.", update::VERSION)),
                Ok(None) => c.tell("No updates yet", "No version has been published on GitHub so far."),
                Err(e) => c.tell("Couldn’t check for updates", &e),
            });
        });
    }
    fn offer_update(&self, r: update::Release) {
        // Long notes would push the buttons off the screen.
        let notes: String = r.notes.chars().take(600).collect();
        let text = format!("You have {}. This downloads {} from GitHub and reopens Login Control. The old version goes to the Trash.\n\n{notes}", update::VERSION, view::bytes(r.size));
        let a = self.alert(&format!("Login Control {} is available", r.version), text.trim(), Some(("Install and Reopen", false)));
        self.sheet(&a, move || {
            let r = r.clone();
            begin(move || {
                let done = update::this_app().and_then(|app| update::install(&r, &app).map(|()| app));
                on_main(move |c| match done {
                    Ok(app) => match update::reopen_after_quit(&app) {
                        Ok(()) => NSApplication::sharedApplication(c.mtm()).terminate(None),
                        Err(_) => c.tell("The update is installed", "Quit Login Control and open it again to use it."),
                    },
                    Err(e) => c.tell("The update wasn’t installed", &e),
                });
            });
        });
    }

    // MARK: Doing things

    fn perform(&self, a: Act) {
        let iv = self.ivars();
        let id = iv.selected.borrow().clone().unwrap_or_default();
        let group = iv.data.borrow().groups.iter().find(|g| g.id == id).cloned();
        let item = iv.data.borrow().items.iter().find(|i| i.id == id).cloned();
        match a {
            Act::Reveal => {
                if let Some(p) = iv.shown.borrow().as_ref().and_then(|i| i.path.clone()) {
                    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[NSURL::fileURLWithPath(&ns(&p))]));
                }
            }
            Act::Settings => {
                if let Some(u) = NSURL::URLWithString(&ns("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")) { NSWorkspace::sharedWorkspace().openURL(&u); }
            }
            Act::Known => self.know(&[id]),
            Act::FullList => begin(|| {
                #[cfg(debug_assertions)]
                let r = std::env::var("LC_BTM").map(|f| Ok(startup::parse_btm(&std::fs::read_to_string(f).unwrap_or_default(), 501, &home())))
                    .unwrap_or_else(|_| startup::full_list(&home(), unsafe { libc::getuid() }));
                #[cfg(not(debug_assertions))]
                let r = startup::full_list(&home(), unsafe { libc::getuid() });
                on_main(move |c| match r {
                    Ok(items) => {
                        *FULL.lock().unwrap() = items.clone();
                        let r = c.ivars().history.borrow_mut().set_full(items, actions::now());
                        match r { Ok(first) => EXPECTED.store(first, Ordering::SeqCst), Err(e) => c.saved(Err(e)) }
                        RESCAN.store(true, Ordering::SeqCst);
                        c.reload();
                    }
                    Err(e) => c.tell("The full list didn’t load", &e),
                });
            }),
            Act::Stop => if let Some(g) = group { work(move || (actions::stop(&g, false), vec![])) },
            Act::Resume => if let Some(g) = group { work(move || (actions::resume(&g), vec![])) },
            Act::Pause => if let Some(g) = group {
                let text = if g.runs_as_root() { "It has full system access. Pausing something like a VPN can cut off your internet until you resume it." }
                           else { "Its windows and menus will freeze until you resume it." };
                let al = self.alert(&format!("Pause “{}”?", g.name), text, Some(("Pause", false)));
                self.sheet(&al, move || { let g = g.clone(); work(move || (actions::pause(&g), vec![])) });
            },
            Act::Force => if let Some(g) = group {
                let al = self.alert(&format!("Force “{}” to stop?", g.name), "Any unsaved work in it will be lost.", Some(("Force Stop", true)));
                self.sheet(&al, move || { let g = g.clone(); work(move || (actions::stop(&g, true), vec![])) });
            },
            Act::KeepOff => if let Some(g) = group {
                let items: Vec<Item> = actions::switchable(&g, &iv.data.borrow().items).into_iter().cloned().collect();
                work(move || {
                    let (mut p, off) = turn_all_off(&items);
                    p.extend(actions::stop(&g, false));
                    (p, off)
                });
            },
            Act::TurnOff => if let Some(i) = item { work(move || turn_all_off(&[i])) },
            Act::TurnOn => {
                let t = id.strip_prefix("off:").and_then(|n| iv.history.borrow().turned_off().get(n.parse::<usize>().ok()?).cloned());
                if let Some(t) = t {
                    begin(move || {
                        let r = actions::turn_on(&t);
                        on_main(move |c| {
                            match r {
                                Ok(()) => {
                                    let s = c.ivars().history.borrow_mut().drop_off(&t);
                                    c.saved(s);
                                    c.note_login(&t, true);
                                }
                                Err(e) => c.tell("Couldn’t turn it on", &e),
                            }
                            c.after_history();
                        });
                    });
                }
            }
            Act::PutBack => {
                let r = id.strip_prefix("gone:").and_then(|n| iv.history.borrow().removed().get(n.parse::<usize>().ok()?).cloned());
                if let Some(r) = r {
                    begin(move || {
                        let (p, rest) = actions::put_back(&r);
                        on_main(move |c| {
                            let s = c.ivars().history.borrow_mut().update_removed(&r, rest);
                            c.saved(s);
                            if p.is_empty() { c.tell(&format!("“{}” is back", r.name), "If it used to start by itself, turn that on again in this list."); }
                            else { c.tell("Not everything could be put back", &p.join("\n")); }
                            c.after_history();
                        });
                    });
                }
            }
            Act::Uninstall => {
                let d = iv.data.borrow();
                let (name, app, items, group) = match (group, item) {
                    (Some(g), _) => (g.name.clone(), g.app.clone(), grouping::items_for(&g, &d.items).into_iter().cloned().collect::<Vec<_>>(), Some(g)),
                    (_, Some(i)) => {
                        let items = match &i.app { Some(_) => d.items.iter().filter(|x| x.app == i.app).cloned().collect(), None => vec![i.clone()] };
                        (i.app.as_deref().map(grouping::app_name).unwrap_or(i.name.clone()), i.app.clone(), items, d.running(&i).cloned())
                    }
                    _ => return,
                };
                drop(d);
                begin(move || {
                    let files = rules().find(app.as_deref(), &name, &items);
                    on_main(move |c| c.confirm_uninstall(name, files, items, group));
                });
            }
        }
    }

    fn confirm_uninstall(&self, name: String, files: Vec<Leftover>, items: Vec<Item>, group: Option<Group>) {
        let mtm = self.mtm();
        if files.is_empty() {
            return self.tell(&format!("I can’t remove “{name}” safely"), "Its files are outside the folders this app may touch. Use Show in Finder to look at them yourself.");
        }
        let list = stack(mtm, 8.0);
        let mut boxes = vec![];
        let short = home();
        for f in &files {
            let (folder, name_of) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
            let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns(name_of), None, None, mtm) };
            b.setState(if f.certain { NSControlStateValueOn } else { NSControlStateValueOff });
            b.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
            b.setToolTip(Some(&ns(&f.path)));
            b.widthAnchor().constraintEqualToConstant(420.0).setActive(true);
            let pair = stack(mtm, 1.0);
            pair.addArrangedSubview(&b);
            pair.addArrangedSubview(&label(&format!("{}, {}. In {}", f.why, view::bytes(f.size), folder.replacen(&short, "~", 1)), &NSFont::systemFontOfSize(NSFont::smallSystemFontSize()), &NSColor::secondaryLabelColor(), mtm));
            list.addArrangedSubview(&pair);
            boxes.push(b);
        }
        let scroll = top_scroll(&list, 10.0, mtm);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(460.0, 230.0)));
        let a = self.alert(&format!("Uninstall “{name}”?"),
            "Ticked items move to the Trash, and you can put them back. Unticked items only might belong to it, so check them first. It will be stopped before anything moves.",
            Some(("Move to Trash", true)));
        a.setAccessoryView(Some(&scroll));
        self.sheet(&a, move || {
            let paths: Vec<String> = files.iter().zip(&boxes).filter(|(_, b)| b.state() == NSControlStateValueOn).map(|(f, _)| f.path.clone()).collect();
            if paths.is_empty() { return; }
            let (name, items, group) = (name.clone(), items.clone(), group.clone());
            begin(move || uninstall(name, paths, items, group));
        });
    }
}

// MARK: Worker threads

/// Runs one action at a time, away from the main thread, then checks the Mac again.
fn begin(f: impl FnOnce() + Send + 'static) {
    if BUSY.swap(true, Ordering::SeqCst) { return; }
    on_main(|c| c.reload());
    std::thread::spawn(move || {
        f();
        std::thread::sleep(Duration::from_millis(500));
        BUSY.store(false, Ordering::SeqCst);
        RESCAN.store(true, Ordering::SeqCst);
    });
}
fn work(f: impl FnOnce() -> (Problems, Vec<TurnedOff>) + Send + 'static) {
    begin(move || {
        let (p, off) = f();
        on_main(move |c| finish(c, p, off));
    });
}
fn finish(c: &Controller, p: Problems, off: Vec<TurnedOff>) {
    for t in off {
        c.note_login(&t, false);
        let r = c.ivars().history.borrow_mut().add_off(t);
        c.saved(r);
    }
    if !p.is_empty() { c.tell("That didn’t fully work", &p.join("\n")); }
    c.after_history();
}
fn turn_all_off(items: &[Item]) -> (Problems, Vec<TurnedOff>) {
    let (mut problems, mut off) = (vec![], vec![]);
    for i in items { match actions::turn_off(i) { Ok(t) => off.push(t), Err(e) => problems.push(e) } }
    (problems, off)
}
fn uninstall(name: String, paths: Vec<String>, items: Vec<Item>, group: Option<Group>) {
    // Turn off first, otherwise macOS could restart it halfway through.
    let on: Vec<Item> = items.into_iter().filter(|i| i.enabled && matches!(actions::off_by(i), actions::OffBy::Launchd | actions::OffBy::LoginList)).collect();
    let (mut problems, off) = turn_all_off(&on);
    // A login item that can't be switched off goes away with its app, so only system-wide failures matter here.
    problems.retain(|_| on.iter().any(|i| i.kind == Kind::Daemon));
    let mut alive = false;
    if let Some(g) = &group {
        problems.extend(actions::stop(g, false));
        for _ in 0..20 {
            alive = actions::alive(g);
            if !alive { break; }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let removed = if alive {
        problems.push(format!("“{name}” is still running, maybe asking you to save something. Nothing was moved to the Trash. Close it or use Force Stop, then try again."));
        None
    } else {
        let (p, r) = actions::trash(&paths, &name, &rules());
        problems.extend(p);
        Some(r).filter(|r| !r.files.is_empty())
    };
    on_main(move |c| {
        if let Some(r) = removed { let s = c.ivars().history.borrow_mut().add_removed(r); c.saved(s); }
        finish(c, problems, off);
    });
}

fn start_watching() {
    std::thread::spawn(|| {
        let (home, uid) = (home(), unsafe { libc::getuid() });
        let mut items: Vec<Item> = vec![];
        let mut tick = 0u32;
        loop {
            // What starts at login changes rarely and is slower to read, so it's checked every few minutes or on request.
            let full = RESCAN.swap(false, Ordering::SeqCst) || tick >= 60;
            let scan = full.then(|| {
                let known = FULL.lock().unwrap().clone();
                (startup::scan(&home, uid, &known), EXPECTED.swap(false, Ordering::SeqCst))
            });
            if full { tick = 0; }
            if let Some(s) = &scan { items = s.0.clone(); }
            let groups = grouping::group(&procs::all(), &startup::jobs(), &home, &maker::same);
            let mut makers = HashMap::new();
            for g in groups.iter().filter(|g| !g.is_system) {
                // A job run by a shared tool such as node is judged by its own script, not by who made node.
                let script = g.app.is_none().then(|| items.iter().find(|i| g.label.is_some() && i.label == g.label)).flatten().and_then(|i| i.program.clone());
                makers.insert(g.id.clone(), maker::of(script.as_deref().or(g.app.as_deref()).unwrap_or(&g.path)));
            }
            for i in &items { if let Some(s) = i.subject() { makers.insert(i.id.clone(), maker::of(s)); } }
            on_main(move |c| c.receive(groups, scan, makers));
            for _ in 0..10 {
                if RESCAN.load(Ordering::SeqCst) { break; }
                std::thread::sleep(Duration::from_millis(500));
            }
            tick += 1;
        }
    });
}

impl Controller {
    fn receive(&self, groups: Vec<Group>, scan: Option<(Vec<Item>, bool)>, makers: HashMap<String, maker::Maker>) {
        let iv = self.ivars();
        let mut expected = false;
        {
            let mut d = iv.data.borrow_mut();
            d.groups = groups;
            d.makers = makers;
            if let Some((i, e)) = scan { d.items = i; expected = e; }
        }
        iv.scanned.set(true);
        let seen: Vec<Sighting> = {
            let d = iv.data.borrow();
            let see = |id: &str, name: &str, path: Option<String>| {
                let m = d.makers.get(id);
                Sighting { id: id.into(), name: name.into(), path, maker: m.and_then(|m| m.key()), verified: m.is_some_and(|m| m.verified()) }
            };
            d.groups.iter().filter(|g| !actions::protected(g)).map(|g| see(&g.id, &g.name, Some(g.app.clone().unwrap_or_else(|| g.path.clone()))))
                .chain(d.items.iter().filter(|i| !view::is_apple(i)).map(|i| see(&i.id, &i.name, i.plist.clone().or_else(|| i.subject().map(str::to_string))))).collect()
        };
        let r = iv.history.borrow_mut().record(seen, actions::now(), expected);
        match r {
            Ok(fresh) if fresh.is_empty() => self.reload(),
            Ok(_) => self.after_history(),
            Err(e) => { self.saved(Err(e)); self.reload(); }
        }
    }
}

/// Debug builds only: walks through the window from a script such as "go 1;pick dummy;act Stop;shot /tmp/a.png",
/// one step every few seconds, so the wiring can be checked without anyone at the keyboard.
#[cfg(debug_assertions)]
fn rehearse() {
    let Ok(script) = std::env::var("LC_SCRIPT") else { return };
    std::thread::spawn(move || {
        for step in script.split(';').map(|s| s.trim().to_string()) {
            std::thread::sleep(Duration::from_millis(if step.starts_with("wait") { 5000 } else { 1200 }));
            on_main(move |c| {
                let (verb, arg) = step.split_once(' ').unwrap_or((&step, ""));
                let v = c.ivars().views.get().expect("window");
                match verb {
                    "go" => v.sidebar.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(arg.parse().unwrap_or(0)), false),
                    "pick" => {
                        let n = c.ivars().rows.borrow().iter().position(|r| r.name == arg);
                        println!("pick {arg}: {n:?}");
                        if let Some(n) = n { v.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(n), false); }
                    }
                    "act" => if let Some(a) = Act::ALL.iter().find(|a| format!("{a:?}") == arg) {
                        let offered = c.ivars().shown.borrow().as_ref().is_some_and(|i| i.acts.contains(a));
                        println!("act {arg}: offered {offered}");
                        if offered { c.perform(*a); }
                    },
                    "update" => c.look_for_update(),
                    "ok" => if let Some(s) = v.window.attachedSheet() { v.window.endSheet_returnCode(&s, NSAlertFirstButtonReturn) },
                    "cancel" => if let Some(s) = v.window.attachedSheet() { v.window.endSheet_returnCode(&s, NSAlertSecondButtonReturn) },
                    "info" => println!("{:?}", c.ivars().shown.borrow().as_ref().map(|i| (&i.title, &i.note, &i.acts))),
                    "rows" => for r in c.ivars().rows.borrow().iter() { println!("{} | {} | {} | {} | {}", r.name, r.kind, r.maker, r.status, r.notes); },
                    "shot" => {
                        let w = v.window.attachedSheet().unwrap_or_else(|| v.window.clone());
                        let view = w.contentView().and_then(|v| unsafe { v.superview() }).expect("frame");
                        let b = view.bounds();
                        if let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(b) {
                            view.cacheDisplayInRect_toBitmapImageRep(b, &rep);
                            let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
                            if let Some(d) = png { println!("shot {arg}: {}", d.writeToFile_atomically(&ns(arg), true)); }
                        }
                    }
                    // The real window as it appears on screen, which includes the see-through parts "shot" misses.
                    "photo" => {
                        let r = std::process::Command::new("/usr/sbin/screencapture").args(["-x", "-o", &format!("-l{}", v.window.windowNumber()), arg]).status();
                        println!("photo {arg}: {r:?}");
                    }
                    "ps" => println!("ps {:?}", procs::all().iter().filter(|p| p.path.ends_with(arg)).collect::<Vec<_>>()),
                    "quit" => NSApplication::sharedApplication(c.mtm()).terminate(None),
                    _ => {}
                }
            });
        }
    });
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    #[cfg(debug_assertions)]
    if std::env::var_os("LC_DARK").is_some() { app.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref()); }
    let c = Controller::create(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*c)));
    APP.with(|a| { let _ = a.set(c); });
    app.run();
}
