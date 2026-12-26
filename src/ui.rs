//! Native AppKit front end: sidebar, table, inspector, toolbar, menu bar and alerts.
//! Everything here runs on the main thread. Scans and actions run on worker threads and report back.
use crate::notice::{self, Answer, Buttons};
use crate::view::{self, Act, App, COLUMNS, Target, Data, Info, Insight, Row, SECTIONS, Section, Tone};
use dispatch2::DispatchQueue;
use lccore::actions::{self, Problems};
use lccore::grouping::{self, Group};
use lccore::history::{History, Kept, Sighting, TurnedOff};
use lccore::leftovers::{Leftover, Rules};
use lccore::startup::{self, Item, Kind};
use lccore::insight::{self, Subject, Verdict};
use lccore::online::{self, Key};
use lccore::load::{Load, Week};
use lccore::{extensions, maker, orphans, procs, update};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

thread_local!(static APP: OnceCell<Retained<Controller>> = const { OnceCell::new() });
static BUSY: AtomicBool = AtomicBool::new(false);
static RESCAN: AtomicBool = AtomicBool::new(true);
/// Set when installed apps and leftovers should be looked through again.
static SEARCH: AtomicBool = AtomicBool::new(true);
/// The last full list the person asked for, shared with the watching thread.
static FULL: Mutex<Vec<Item>> = Mutex::new(Vec::new());
/// Set while the first full list is on its way in, so it doesn't count as a wave of new arrivals.
static EXPECTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn ns(s: &str) -> Retained<NSString> { NSString::from_str(s) }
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
fn date_day(t: i64) -> String {
    thread_local!(static F: Retained<NSDateFormatter> = {
        let f = NSDateFormatter::new();
        f.setLocalizedDateFormatFromTemplate(&ns("dMMMyy"));
        f
    });
    F.with(|f| f.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(t as f64)).to_string())
}
fn date_text(t: i64) -> String {
    let d = NSDate::dateWithTimeIntervalSince1970(t as f64);
    NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(&d, NSDateFormatterStyle::MediumStyle, NSDateFormatterStyle::ShortStyle).to_string()
}
/// Runs `f` with the controller on the main thread, from any thread.
pub(crate) fn on_main(f: impl FnOnce(&Controller) + Send + 'static) {
    DispatchQueue::main().exec_async(move || APP.with(|a| if let Some(c) = a.get() { f(c) }));
}

struct Views {
    window: Retained<NSWindow>,
    sidebar: Retained<NSTableView>,
    table: Retained<NSTableView>,
    details: Retained<NSStackView>,
    empty: Retained<NSTextField>,
    status: Retained<NSStatusItem>,
    banner: Retained<NSStackView>,
    banner_text: Retained<NSTextField>,
    banner_button: Retained<NSButton>,
}

/// `process` tells one appearance from the next.
#[derive(Clone)]
struct Guarded { process: String, acted: Instant, told: Option<Instant> }

/// The running total in the removal sheet: each tick box with its size, and the line that shows the sum.
struct Tally { boxes: Vec<(Retained<NSButton>, u64)>, line: Retained<NSTextField> }

pub struct Ivars {
    views: OnceCell<Views>,
    data: RefCell<Data>,
    history: RefCell<History>,
    rows: RefCell<Vec<Row>>,
    section: Cell<Section>,
    selected: RefCell<Option<String>>,
    /// Every selected row, when there's more than one.
    many: RefCell<Vec<String>>,
    /// How the person sorted each list.
    sorted: RefCell<HashMap<&'static str, (String, bool)>>,
    tally: RefCell<Option<Tally>>,
    /// When Keep Off last acted on something, and when it last said so.
    guarded: RefCell<HashMap<String, Guarded>>,
    shown: RefCell<Option<Info>>,
    search: RefCell<String>,
    apple: Cell<bool>,
    filling: Cell<bool>,
    scanned: Cell<bool>,
    /// What was found out about each program that was looked at, and when.
    insights: RefCell<HashMap<String, (Insight, Instant)>>,
    /// The program being looked at right now, so it isn't started twice.
    looking: RefCell<Option<String>>,
    /// A login switch that was just flipped, shown that way until the Mac has been checked again.
    flipped: RefCell<Option<(String, bool)>>,
    settings: OnceCell<SettingsWindow>,
    /// An answer to a notification that came before the first look at this Mac was done.
    waiting: RefCell<Option<(Answer, String)>>,
    /// Arrivals not announced yet, until it's clear whether they also start by themselves.
    arrived: RefCell<Vec<String>>,
}

struct SettingsWindow { login: Retained<NSButton>, login_note: Retained<NSTextField>, notify: Retained<NSButton>, window: Retained<NSWindow>, rows: Vec<(Key, Retained<NSSecureTextField>, Retained<NSButton>)>, disk: Retained<NSTextField> }

/// Whether a key was saved. Asking the keychain itself could make macOS ask for approval.
fn has_key(k: Key) -> bool {
    #[cfg(debug_assertions)]
    if std::env::var_os("LC_KEY").is_some() { return true; }
    NSUserDefaults::standardUserDefaults().boolForKey(&ns(&format!("HasKey{}", k.name()))) }
fn set_has_key(k: Key, on: bool) { NSUserDefaults::standardUserDefaults().setBool_forKey(on, &ns(&format!("HasKey{}", k.name()))); }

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
        fn resort(&self, t: &NSTableView, _old: &NSArray<NSSortDescriptor>) {
            if self.is_sidebar(t) || self.ivars().filling.get() { return; }
            let first = t.sortDescriptors().to_vec().into_iter().next().and_then(|d| Some((d.key()?.to_string(), d.ascending())));
            if let Some(o) = first { self.ivars().sorted.borrow_mut().insert(self.section_name(), o); }
            self.reload();
        }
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
                let picked = v.table.selectedRowIndexes();
                let ids: Vec<String> = self.ivars().rows.borrow().iter().enumerate().filter(|(n, _)| picked.containsIndex(*n)).map(|(_, r)| r.id.clone()).collect();
                *self.ivars().selected.borrow_mut() = if ids.len() == 1 { ids.first().cloned() } else { None };
                *self.ivars().many.borrow_mut() = if ids.len() > 1 { ids } else { vec![] };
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
        fn rescan(&self, _s: Option<&AnyObject>) { SEARCH.store(true, Ordering::SeqCst); RESCAN.store(true, Ordering::SeqCst); }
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
        #[unsafe(method(ticked:))]
        fn ticked(&self, _s: Option<&AnyObject>) { self.add_up(); }
        #[unsafe(method(loginSwitch:))]
        fn login_switch(&self, s: &NSSwitch) { self.flip_login(s.state() == NSControlStateValueOn); }
        #[unsafe(method(guardSwitch:))]
        fn guard_switch(&self, s: &NSSwitch) { self.perform(if s.state() == NSControlStateValueOn { Act::Guard } else { Act::Allow }); }
        #[unsafe(method(openAtLogin:))]
        fn open_at_login(&self, b: &NSButton) {
            if let Err(e) = notice::open_at_login(b.state() == NSControlStateValueOn) { self.tell("That couldn’t be changed", &e); }
            self.fill_settings();
        }
        #[unsafe(method(notify:))]
        fn notify(&self, b: &NSButton) { notice::want(b.state() == NSControlStateValueOn); }
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _s: Option<&AnyObject>) { self.show_settings(); }
        #[unsafe(method(keyButton:))]
        fn key_button(&self, b: &NSButton) { self.save_or_remove_key(b.tag() as usize); }
        #[unsafe(method(diskAccess:))]
        fn disk_access(&self, _s: Option<&AnyObject>) { open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"); }
        #[unsafe(method(getKey:))]
        fn get_key(&self, b: &NSButton) { open_url(if b.tag() == 0 { "https://www.virustotal.com/gui/my-apikey" } else { "https://platform.claude.com/settings/keys" }); }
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
            section: Cell::new(Section::Running), selected: RefCell::default(), many: RefCell::default(), sorted: RefCell::default(), tally: RefCell::default(), guarded: RefCell::default(), shown: RefCell::default(), search: RefCell::default(),
            apple: Cell::new(false), filling: Cell::new(false), scanned: Cell::new(false),
            insights: RefCell::default(), looking: RefCell::default(), flipped: RefCell::default(), settings: OnceCell::new(), waiting: RefCell::default(), arrived: RefCell::default(),
        });
        unsafe { msg_send![super(this), init] }
    }
    fn menu_item_ok(&self, m: &NSMenuItem) -> bool {
        let action = m.action();
        if action == Some(sel!(act:)) {
            let busy = BUSY.load(Ordering::SeqCst);
            let shown = self.ivars().shown.borrow();
            let a = Act::ALL.get(m.tag() as usize);
            if matches!(a, Some(Act::FullList | Act::Names)) { return !busy; }
            return a.is_some_and(|a| shown.as_ref().is_some_and(|i| i.offers(*a)) && (!busy || matches!(a, Act::Reveal | Act::Settings | Act::Known | Act::Forget)));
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
        table.setAllowsMultipleSelection(true);
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle);
        for (id, title, width) in COLUMNS {
            let c = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns(id));
            c.setTitle(&ns(title));
            c.setWidth(width);
            c.setMinWidth(44.0);
            // Numbers and dates are most useful biggest or newest first.
            let up = !matches!(id, "memory" | "cpu" | "date" | "size" | "peak" | "share");
            c.setSortDescriptorPrototype(Some(&NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&ns(id)), up)));
            if matches!(id, "memory" | "cpu" | "size" | "peak" | "share") { c.headerCell().setAlignment(NSTextAlignment::Right); }
            table.addTableColumn(&c);
        }
        unsafe { table.setMenu(Some(&self.item_menu(mtm))) };
        let content = NSView::new(mtm);
        let table_scroll = scroller(&table, mtm);
        table_scroll.setHasHorizontalScroller(true);
        let bar_of = |text: &NSTextField, b: &NSButton| {
            let s = NSStackView::new(mtm);
            s.setSpacing(8.0);
            s.setEdgeInsets(NSEdgeInsets { top: 7.0, left: 16.0, bottom: 7.0, right: 12.0 });
            text.setSelectable(false);
            text.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
            text.setContentCompressionResistancePriority_forOrientation(200.0, NSLayoutConstraintOrientation::Horizontal);
            b.setControlSize(NSControlSize::Small);
            s.addArrangedSubview(text);
            s.addArrangedSubview(b);
            s
        };
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let get = unsafe { NSButton::buttonWithTitle_target_action(&ns(Act::FullList.title()), Some(self), Some(sel!(act:)), mtm) };
        get.setTag(Act::ALL.iter().position(|x| *x == Act::FullList).unwrap_or(99) as NSInteger);
        get.setToolTip(Some(&ns(Act::FullList.help())));
        let banner_text = label("", &small, &NSColor::labelColor(), mtm);
        let banner = bar_of(&banner_text, &get);
        // Hidden bars take no room in a stack.
        let column = stack(mtm, 0.0);
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        content.addSubview(&column);
        for v in [&*banner as &NSView, &*table_scroll] {
            column.addArrangedSubview(v);
            v.widthAnchor().constraintEqualToAnchor(&column.widthAnchor()).setActive(true);
        }
        table_scroll.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            column.leadingAnchor().constraintEqualToAnchor(&content.leadingAnchor()),
            column.trailingAnchor().constraintEqualToAnchor(&content.trailingAnchor()),
            column.topAnchor().constraintEqualToAnchor(&content.safeAreaLayoutGuide().topAnchor()),
            column.bottomAnchor().constraintEqualToAnchor(&content.bottomAnchor()),
        ]));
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

        let details = stack(mtm, 9.0);
        let detail_scroll = top_scroll(&details, 16.0, mtm);

        let split = NSSplitViewController::new(mtm);
        let left = NSSplitViewItem::sidebarWithViewController(&controller_for(&side_scroll, mtm));
        left.setMinimumThickness(190.0);
        left.setMaximumThickness(280.0);
        let middle = NSSplitViewItem::splitViewItemWithViewController(&controller_for(&content, mtm));
        middle.setMinimumThickness(420.0);
        let right = NSSplitViewItem::inspectorWithViewController(&controller_for(&detail_scroll, mtm));
        right.setMinimumThickness(300.0);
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

        let _ = self.ivars().views.set(Views { window, sidebar, table, details, empty, status, banner, banner_text, banner_button: get });
        let v = self.ivars().views.get().expect("just set");
        unsafe {
            for t in [&v.sidebar, &v.table] {
                t.setDataSource(Some(ProtocolObject::from_ref(self)));
                t.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
        }
        v.sidebar.reloadData();
        v.sidebar.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
        self.go(Section::Running);
        self.update_status();
        // Opened by macOS at login: watch from the menu bar without getting in the way.
        if notice::opened_at_login() { NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Accessory); } else { self.show_window(); }
        self.fit_columns(v);
        if let Some(p) = self.ivars().history.borrow_mut().load_problem.take() { on_main(move |c| c.tell("History was reset", &p)); }
        *FULL.lock().unwrap() = self.ivars().history.borrow().full().map(|f| f.1.clone()).unwrap_or_default();
        start_watching();
        notice::listen();
        #[cfg(debug_assertions)]
        if std::env::var_os("LC_QUIET").is_some() { return rehearse(); }
        if notice::wanted() { notice::ask(); }
        #[cfg(debug_assertions)]
        rehearse();
    }

    fn show_window(&self) {
        // Debug builds can stay behind other windows, so a rehearsal doesn't interrupt anyone.
        #[cfg(debug_assertions)]
        if std::env::var_os("LC_QUIET").is_some() { if let Some(v) = self.ivars().views.get() { v.window.orderBack(None); } return; }
        NSApplication::sharedApplication(self.mtm()).setActivationPolicy(NSApplicationActivationPolicy::Regular);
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
        self.add_act(&m, Act::Guard, "");
        self.add_act(&m, Act::Allow, "");
        self.add_act(&m, Act::TurnOff, "");
        self.add_act(&m, Act::TurnOn, "");
        self.add_act(&m, Act::Settings, "");
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::Online, "");
        self.add_act(&m, Act::Ask, "");
        self.add_act(&m, Act::Identify, "");
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::Known, "k");
        self.add_act(&m, Act::Forget, "");
        self.add_act(&m, Act::Browser, "");
        self.add_act(&m, Act::Reveal, "o").setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        m.addItem(&NSMenuItem::separatorItem(mtm));
        self.add_act(&m, Act::PutBack, "");
        self.add_act(&m, Act::Uninstall, "\u{8}");
        self.add_act(&m, Act::Discard, "");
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
        self.add(&m, "Settings…", Some(sel!(openSettings:)), ",", true);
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
        self.add_act(&m, Act::Names, "");
        self.add(&m, "Show Parts of macOS", Some(sel!(toggleApple:)), "", true);
        self.add(&m, "I Know Everything New", Some(sel!(knowAll:)), "", true);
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
            if matches!(k.as_str(), "memory" | "cpu" | "size" | "peak" | "share") {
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
            (view::cell(r, &k, if k == "opened" { &date_day } else { &date_short }), pictured.then(|| NSWorkspace::sharedWorkspace().iconForFile(&ns(&r.icon))))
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
        self.ivars().many.borrow_mut().clear();
        v.window.setTitle(&ns(SECTIONS.iter().find(|x| x.0 == s).map_or("", |x| x.1)));
        for c in v.table.tableColumns().to_vec() {
            let id = c.identifier().to_string();
            c.setHidden(!view::shows(s, &id));
            if let Some(t) = view::title(s, &id) { c.setTitle(&ns(t)); }
            c.setWidth(view::width(s, &id));
        }
        let (key, up) = self.order();
        self.ivars().filling.set(true);
        v.table.setSortDescriptors(&NSArray::from_retained_slice(&[NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&ns(&key)), up)]));
        self.ivars().filling.set(false);
        self.fit_columns(v);
        self.reload();
    }

    fn section_name(&self) -> &'static str { let s = self.ivars().section.get(); SECTIONS.iter().find(|x| x.0 == s).map_or("", |x| x.1) }
    fn order(&self) -> (String, bool) {
        self.ivars().sorted.borrow().get(self.section_name()).cloned().unwrap_or_else(|| { let o = view::order(self.ivars().section.get()); (o.0.into(), o.1) })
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
        let (key, up) = self.order();
        view::sort(&mut rows, &key, up);

        let total = rows.len();
        let memory: u64 = rows.iter().filter_map(|r| r.memory).sum();
        let ask = match s {
            Section::Startup if iv.scanned.get() && iv.history.borrow().full().is_none() => Some((Act::FullList, "Ordinary apps that open at login are missing from this list. macOS only shows them after you approve it once.")),
            Section::Leftovers if insight::catalog::saved(&home()).is_none_or(|c| !c.complete()) => Some((Act::Names, "Some folders carry only an app’s name. The public list of Mac apps helps recognise those, and nothing about your Mac is sent.")),
            _ => None,
        };
        v.banner.setHidden(ask.is_none());
        if let Some((a, text)) = ask {
            v.banner_text.setStringValue(&ns(text));
            v.banner_button.setTitle(&ns(a.title()));
            v.banner_button.setToolTip(Some(&ns(a.help())));
            v.banner_button.setTag(Act::ALL.iter().position(|x| *x == a).unwrap_or(99) as NSInteger);
        }
        let mut sub = view::count(total, "item");
        if s == Section::Running { sub += &format!(", {} of memory", view::bytes(memory)); }
        if matches!(s, Section::Apps | Section::Leftovers | Section::Worth) {
            let size: u64 = rows.iter().filter_map(|r| r.size).sum();
            if size > 0 { sub += &format!(", {}", view::bytes(size)); }
        }
        if s == Section::Week && total > 0 { sub += ", averages for the time Login Control was open"; }
        let waiting = matches!(s, Section::Apps | Section::Leftovers | Section::Worth) && !iv.data.borrow().searched;
        if waiting { sub = "Checking…".into(); }
        let hint = if total > 0 { String::new() } else if waiting { "Looking through your apps…".into() } else if !iv.scanned.get() { sub = "Checking…".into(); "Looking at what runs on this Mac…".into() }
            else if !iv.search.borrow().is_empty() { "No matches".into() }
            else { match s {
                Section::New => format!("Nothing new.\nWatching since {}. Anything that shows up later appears here.", iv.history.borrow().began().map(|b| date_text(b as i64)).unwrap_or_default()),
                Section::Worth => "Nothing stands out.\nApps you haven’t opened for two months, leftovers and anything suspicious show up here.".into(),
                Section::Undo => "What you turn off or uninstall is kept here, so you can undo it.".into(),
                Section::Extensions => "No browser extensions found.".into(),
                Section::Week => "Nothing recorded yet. This fills up while Login Control is open.".into(),
                _ => "Nothing to show".into(),
            } };
        if BUSY.load(Ordering::SeqCst) { sub = "Working…".into(); }
        v.window.setSubtitle(&ns(&sub));
        v.empty.setStringValue(&ns(&hint));

        let want = iv.selected.borrow().clone();
        let many = iv.many.borrow().clone();
        let index: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| want.as_ref() == Some(&r.id) || many.contains(&r.id)).map(|(n, _)| n).collect();
        // Rows that are gone, or that a search filters out, are no longer part of the selection.
        if !many.is_empty() { iv.many.borrow_mut().retain(|m| rows.iter().any(|r| r.id == *m)); }
        *iv.rows.borrow_mut() = rows;
        iv.filling.set(true);
        v.table.reloadData();
        if index.is_empty() { unsafe { v.table.deselectAll(None) } }
        for (n, i) in index.iter().enumerate() { v.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(*i), n > 0); }
        iv.filling.set(false);
        self.refresh_details();
    }

    fn refresh_details(&self) {
        let Some(v) = self.ivars().views.get() else { return };
        let iv = self.ivars();
        let id = iv.selected.borrow().clone();
        let mut new = match &id {
            Some(id) => {
                self.look_at(id);
                let x = iv.insights.borrow();
                view::info(&iv.data.borrow(), &iv.history.borrow(), id, x.get(id).map(|x| &x.0), &date_text)
            }
            None if !iv.many.borrow().is_empty() => Some(view::several(&iv.data.borrow(), &iv.history.borrow(), &iv.many.borrow())),
            None if iv.section.get() == Section::Startup => Some(view::full_list_info(&iv.history.borrow(), &date_text)),
            None => None,
        };
        if let (Some(i), Some((at, on))) = (&mut new, &*iv.flipped.borrow()) {
            if id.as_ref() == Some(at) && let Some(s) = &mut i.login { (s.on, s.usable, s.caption) = (*on, false, "Working…".into()); }
        }
        // Rebuilding on every refresh would fight with someone selecting text or using the buttons.
        if *iv.shown.borrow() == new && !v.details.arrangedSubviews().is_empty() { return; }
        let mtm = self.mtm();
        for s in v.details.arrangedSubviews().to_vec() { s.removeFromSuperview(); }
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let normal = NSFont::systemFontOfSize(12.0);
        let (first, second) = (NSColor::labelColor(), NSColor::secondaryLabelColor());
        let put = |view: &NSView| {
            v.details.addArrangedSubview(view);
            view.widthAnchor().constraintLessThanOrEqualToAnchor(&v.details.widthAnchor()).setActive(true);
        };
        let line = || {
            let b = NSBox::new(mtm);
            b.setBoxType(NSBoxType::Separator);
            v.details.addArrangedSubview(&b);
            b.widthAnchor().constraintEqualToAnchor(&v.details.widthAnchor()).setActive(true);
        };
        match &new {
            None => put(&label("Select something to see what it is and what you can do with it.\n\nTo choose several, hold Command and click them, or press Command-A for all.", &normal, &second, mtm)),
            Some(i) => {
                put(&label(&i.title, &NSFont::boldSystemFontOfSize(16.0), &first, mtm));
                if let Some((verdict, why)) = &i.verdict {
                    let (symbol, word, color) = match verdict {
                        Verdict::Trusted => ("checkmark.shield.fill", "Trusted", NSColor::systemGreenColor()),
                        Verdict::Unknown => ("questionmark.circle.fill", "Unknown", NSColor::systemOrangeColor()),
                        Verdict::Suspicious => ("exclamationmark.triangle.fill", "Suspicious", NSColor::systemRedColor()),
                    };
                    let row = NSStackView::new(mtm);
                    row.setSpacing(5.0);
                    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), None) {
                        let iv = NSImageView::imageViewWithImage(&img, mtm);
                        iv.setContentTintColor(Some(&color));
                        row.addArrangedSubview(&iv);
                    }
                    row.addArrangedSubview(&label(word, &NSFont::boldSystemFontOfSize(13.0), &first, mtm));
                    row.setToolTip(Some(&ns("An opinion based on the checks below. No app can prove that another one is safe.")));
                    let pair = stack(mtm, 1.0);
                    pair.addArrangedSubview(&row);
                    pair.addArrangedSubview(&label(why, &small, &second, mtm));
                    put(&pair);
                } else if id.is_some() && *iv.looking.borrow() == id { put(&label("Checking…", &small, &second, mtm)); }
                if !i.about.is_empty() { put(&label(&i.about, &normal, &first, mtm)); }
                if !i.note.is_empty() { put(&label(&i.note, &normal, &second, mtm)); }

                if let Some(s) = &i.login {
                    line();
                    let row = NSStackView::new(mtm);
                    row.setSpacing(8.0);
                    let sw = NSSwitch::new(mtm);
                    sw.setControlSize(NSControlSize::Small);
                    sw.setState(if s.on { NSControlStateValueOn } else { NSControlStateValueOff });
                    sw.setEnabled(s.usable && !BUSY.load(Ordering::SeqCst));
                    unsafe { sw.setTarget(Some(self)); sw.setAction(Some(sel!(loginSwitch:))); }
                    sw.setAccessibilityLabel(Some(&ns("Open at login")));
                    row.addArrangedSubview(&label("Open at login", &NSFont::systemFontOfSize(13.0), &first, mtm));
                    row.addArrangedSubview(&sw);
                    let pair = stack(mtm, 1.0);
                    pair.addArrangedSubview(&row);
                    pair.addArrangedSubview(&label(&s.caption, &small, &second, mtm));
                    put(&pair);
                }
                if !i.run.is_empty() {
                    let pair = stack(mtm, 3.0);
                    pair.addArrangedSubview(&self.buttons(&i.run, i.running));
                    pair.addArrangedSubview(&label(&i.run_note, &small, &second, mtm));
                    put(&pair);
                }

                if let Some(s) = &i.guard {
                    let row = NSStackView::new(mtm);
                    row.setSpacing(8.0);
                    let sw = NSSwitch::new(mtm);
                    sw.setControlSize(NSControlSize::Small);
                    sw.setState(if s.on { NSControlStateValueOn } else { NSControlStateValueOff });
                    sw.setEnabled(!BUSY.load(Ordering::SeqCst));
                    unsafe { sw.setTarget(Some(self)); sw.setAction(Some(sel!(guardSwitch:))); }
                    sw.setAccessibilityLabel(Some(&ns("Keep it off")));
                    row.addArrangedSubview(&label("Keep it off", &NSFont::systemFontOfSize(13.0), &first, mtm));
                    row.addArrangedSubview(&sw);
                    let pair = stack(mtm, 1.0);
                    pair.addArrangedSubview(&row);
                    pair.addArrangedSubview(&label(&s.caption, &small, &second, mtm));
                    put(&pair);
                }
                if !i.facts.is_empty() {
                    line();
                    let grid = NSGridView::gridViewWithNumberOfColumns_rows(2, 0, mtm);
                    grid.setRowSpacing(3.0);
                    grid.setColumnSpacing(8.0);
                    grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
                    for f in &i.facts {
                        let color = match f.tone { Tone::Plain | Tone::Good => first.clone(), Tone::Dim => second.clone(), Tone::Warn => NSColor::systemOrangeColor(), Tone::Bad => NSColor::systemRedColor() };
                        // Long paths have no spaces, so allow a break after each slash.
                        let t = if f.value.contains('/') { f.value.replace('/', "/\u{200B}") } else { f.value.clone() };
                        let (k, t) = (label(f.label, &small, &second, mtm), label(&t, &small, &color, mtm));
                        k.setSelectable(false);
                        if !f.tip.is_empty() { k.setToolTip(Some(&ns(&f.tip))); t.setToolTip(Some(&ns(&f.tip))); t.setAccessibilityHelp(Some(&ns(&f.tip))); }
                        grid.addRowWithViews(&NSArray::from_retained_slice(&[k.into_super().into_super(), t.into_super().into_super()]));
                    }
                    grid.columnAtIndex(0).setWidth(78.0);
                    v.details.addArrangedSubview(&grid);
                    grid.widthAnchor().constraintEqualToAnchor(&v.details.widthAnchor()).setActive(true);
                }
                if !i.advice.is_empty() {
                    let pair = stack(mtm, 1.0);
                    pair.addArrangedSubview(&label("Claude’s view", &small, &second, mtm));
                    pair.addArrangedSubview(&label(&i.advice, &normal, &first, mtm));
                    put(&pair);
                }
                if !i.acts.is_empty() { put(&self.buttons(&i.acts, true)); }
                if !i.remove.is_empty() { line(); put(&self.buttons(&i.remove, true)); }
            }
        }
        *iv.shown.borrow_mut() = new;
    }

    /// Small buttons side by side, continuing on a new row when they don't fit.
    fn buttons(&self, acts: &[Act], enabled: bool) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let all = stack(mtm, 6.0);
        let mut room = 0.0;
        let mut row: Option<Retained<NSStackView>> = None;
        for a in acts {
            let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(a.title()), Some(self), Some(sel!(act:)), mtm) };
            b.setControlSize(NSControlSize::Small);
            b.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
            b.setTag(Act::ALL.iter().position(|x| x == a).unwrap_or(99) as NSInteger);
            b.setEnabled(enabled);
            b.setToolTip(Some(&ns(a.help())));
            if matches!(a, Act::Force | Act::Uninstall | Act::Discard) { b.setHasDestructiveAction(true); }
            let w = b.fittingSize().width + 6.0;
            if row.is_none() || room < w {
                let r = NSStackView::new(mtm);
                r.setSpacing(6.0);
                all.addArrangedSubview(&r);
                (row, room) = (Some(r), 268.0);
            }
            room -= w;
            if let Some(r) = &row { r.addArrangedSubview(&b); }
        }
        all
    }

    /// Runs the checks that stay on this Mac, away from the main thread. Connections change, so a result is refreshed now and then.
    fn look_at(&self, id: &str) {
        let iv = self.ivars();
        if iv.looking.borrow().is_some() || iv.insights.borrow().get(id).is_some_and(|x| x.1.elapsed() < Duration::from_secs(30)) { return; }
        let Some(s) = view::subject(&iv.data.borrow(), id) else { return };
        let id = id.to_string();
        *iv.looking.borrow_mut() = Some(id.clone());
        std::thread::spawn(move || {
            let local = insight::look(&s, &home());
            let checks = insight::saved(&s.path).unwrap_or_default();
            let path = s.path.clone();
            let quick = insight::quick(&path);
            on_main(move |c| {
                c.ivars().data.borrow_mut().facts.insert(path, quick);
                let mut all = c.ivars().insights.borrow_mut();
                let advice = all.get(&id).and_then(|x| x.0.advice.clone());
                all.insert(id, (Insight { local, checks, advice }, Instant::now()));
                drop(all);
                *c.ivars().looking.borrow_mut() = None;
                c.reload();
            });
        });
    }
    /// Makes the next refresh look again.
    fn look_again(&self, id: &str) {
        if let Some(x) = self.ivars().insights.borrow_mut().get_mut(id) { if let Some(t) = Instant::now().checked_sub(Duration::from_secs(60)) { x.1 = t; } }
        self.refresh_details();
    }

    fn flip_login(&self, on: bool) {
        let Some(id) = self.ivars().selected.borrow().clone() else { return };
        *self.ivars().flipped.borrow_mut() = Some((id, on));
        self.perform(if on { Act::TurnOn } else { Act::TurnOff });
        self.refresh_details();
    }

    // MARK: Going online, only after a click

    fn check_online(&self, id: String, s: Subject) {
        let go = move || {
            let (id, s, scan) = (id.clone(), s.clone(), has_key(Key::VirusTotal));
            begin(move || {
                let servers = insight::look(&s, &home()).servers;
                let problems = online::check(&s.path, &servers, &home(), actions::now(), scan);
                on_main(move |c| {
                    c.look_again(&id);
                    if !problems.is_empty() { c.tell("Some checks didn’t work", &problems.join("\n")); }
                });
            });
        };
        let d = NSUserDefaults::standardUserDefaults();
        if d.boolForKey(&ns("OnlineAgreed")) { return go(); }
        let a = self.alert("Check this online?", "This happens only when you click Check Online:\n\n• Homebrew’s public list of Mac apps is downloaded once a week. Nobody learns which app you look up.\n\n• The addresses of the servers this app is connected to go to rdap.org and the public internet registries, which say who runs them.\n\n• If you added a VirusTotal key, the app’s fingerprint goes to VirusTotal. The app itself is never uploaded.", Some(("Check Online", false)));
        self.sheet(&a, move || { NSUserDefaults::standardUserDefaults().setBool_forKey(true, &ns("OnlineAgreed")); go(); });
    }

    fn ask_claude(&self, id: String) {
        if !has_key(Key::Claude) {
            let a = self.alert("Add your Claude key first", "Ask Claude uses your own key from the Claude Console. Each question costs a few cents at most.", Some(("Open Settings", false)));
            return self.sheet(&a, || on_main(|c| c.show_settings()));
        }
        let Some(text) = self.ivars().shown.borrow().as_ref().map(|i| i.findings(&home())) else { return };
        let mtm = self.mtm();
        let list = stack(mtm, 0.0);
        list.addArrangedSubview(&label(&text, &NSFont::systemFontOfSize(NSFont::smallSystemFontSize()), &NSColor::labelColor(), mtm));
        let scroll = top_scroll(&list, 10.0, mtm);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(440.0, 200.0)));
        let a = self.alert("Send this to Claude?", "Exactly this goes to Anthropic with your key. Claude can be wrong, and nothing is changed on your Mac.", Some(("Ask Claude", false)));
        a.setAccessoryView(Some(&scroll));
        self.sheet(&a, move || {
            let (id, text) = (id.clone(), text.clone());
            begin(move || {
                let r = online::ask(&text);
                on_main(move |c| match r {
                    Ok(advice) => {
                        if let Some(x) = c.ivars().insights.borrow_mut().get_mut(&id) { x.0.advice = Some(advice); }
                        c.refresh_details();
                    }
                    Err(e) => c.tell("Claude didn’t answer", &e),
                });
            });
        });
    }

    // MARK: Settings

    fn show_settings(&self) {
        let mtm = self.mtm();
        let w = self.ivars().settings.get_or_init(|| {
            let (normal, small) = (NSFont::systemFontOfSize(13.0), NSFont::systemFontOfSize(NSFont::smallSystemFontSize()));
            let (first, second) = (NSColor::labelColor(), NSColor::secondaryLabelColor());
            let all = stack(mtm, 6.0);
            let mut rows = vec![];
            let check = |title: &str, action: Sel| unsafe { NSButton::checkboxWithTitle_target_action(&ns(title), Some(self), Some(action), mtm) };
            let login = check("Open Login Control at login", sel!(openAtLogin:));
            let login_note = label("", &small, &second, mtm);
            let notify = check("Notify me when something new appears", sel!(notify:));
            let notify_note = label("For anything new that starts by itself, that nobody vouches for, or that changed. You can Keep, Stop or Remove it right there. macOS asks once whether to allow notifications.", &small, &second, mtm);
            for v in [&*login as &NSView, &*login_note, &*notify, &*notify_note] { all.addArrangedSubview(v); }
            for n in [&login_note, &notify_note] { all.setCustomSpacing_afterView(18.0, n); }
            let button = |title: &str, action: Sel, tag: usize| {
                let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), Some(self), Some(action), mtm) };
                b.setTag(tag as NSInteger);
                b
            };
            for (n, (k, title, text)) in [(Key::VirusTotal, "VirusTotal key", "Optional and free for personal use. Check Online then asks VirusTotal whether virus scanners know the app’s fingerprint."),
                                          (Key::Claude, "Claude key", "Optional, and billed to your Claude Console account. Used only when you choose Ask Claude.")].into_iter().enumerate() {
                let field = NSSecureTextField::new(mtm);
                field.widthAnchor().constraintEqualToConstant(250.0).setActive(true);
                field.setAccessibilityLabel(Some(&ns(title)));
                let save = button("Save", sel!(keyButton:), n);
                let row = NSStackView::new(mtm);
                row.setSpacing(8.0);
                for v in [&**field as &NSView, &**save, &**button("Get a Key", sel!(getKey:), n)] { row.addArrangedSubview(v); }
                all.addArrangedSubview(&label(title, &normal, &first, mtm));
                all.addArrangedSubview(&row);
                let l = label(text, &small, &second, mtm);
                all.addArrangedSubview(&l);
                all.setCustomSpacing_afterView(18.0, &l);
                rows.push((k, field, save));
            }
            all.addArrangedSubview(&label("Full Disk Access", &normal, &first, mtm));
            let disk = label("", &small, &second, mtm);
            all.addArrangedSubview(&disk);
            all.addArrangedSubview(&button("Open Privacy & Security", sel!(diskAccess:), 0));
            let content = NSView::new(mtm);
            pin(&all, &content, 20.0);
            content.widthAnchor().constraintEqualToConstant(470.0).setActive(true);
            let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(470.0, 470.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable, NSBackingStoreType::Buffered, false) };
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&ns("Login Control Settings"));
            window.setContentView(Some(&content));
            window.center();
            SettingsWindow { login, login_note, notify, window, rows, disk }
        });
        self.fill_settings();
        #[cfg(debug_assertions)]
        if std::env::var_os("LC_QUIET").is_some() { return w.window.orderBack(None); }
        w.window.makeKeyAndOrderFront(None);
    }
    fn fill_settings(&self) {
        let Some(w) = self.ivars().settings.get() else { return };
        let state = |on| if on { NSControlStateValueOn } else { NSControlStateValueOff };
        w.login.setState(state(notice::opens_at_login()));
        w.notify.setState(state(notice::wanted()));
        w.login_note.setStringValue(&ns(if notice::needs_approval() { "macOS has this switched off. Turn on Login Control in System Settings, Login Items & Extensions." }
            else { "It waits in the menu bar without opening a window, and keeps watching. While it’s closed, new arrivals go unnoticed until you open it." }));
        for (k, field, b) in &w.rows {
            let has = has_key(*k);
            field.setStringValue(&ns(""));
            field.setEnabled(!has);
            field.setPlaceholderString(Some(&ns(if has { "Saved in your keychain" } else { "Paste your key" })));
            b.setTitle(&ns(if has { "Remove" } else { "Save" }));
        }
        w.disk.setStringValue(&ns(if insight::has_full_disk_access() { "On. The panel shows which permissions you gave each app." }
            else { "Off. Turn it on to see which apps may use your camera, microphone, screen, keystrokes and files. Login Control only reads that list. After an update you may have to turn it on again." }));
    }
    fn save_or_remove_key(&self, n: usize) {
        let Some((k, field, _)) = self.ivars().settings.get().and_then(|w| w.rows.get(n)) else { return };
        let r = if has_key(*k) { let _ = k.remove(); set_has_key(*k, false); Ok(()) } else {
            let t = field.stringValue().to_string();
            if t.trim().is_empty() { return; }
            k.save(t.trim()).map(|()| set_has_key(*k, true))
        };
        if let Err(e) = r { self.tell("The key wasn’t saved", &e); }
        self.fill_settings();
    }

    fn know(&self, ids: &[String]) {
        let r = self.ivars().history.borrow_mut().mark_known(ids);
        self.saved(r);
        self.after_history();
    }
    /// Labels a program as known, or takes the label off, everywhere it shows up.
    fn set_familiar(&self, id: &str, on: bool) {
        let iv = self.ivars();
        let ids = iv.data.borrow().same(id);
        if on { let r = iv.history.borrow_mut().mark_known(&ids); self.saved(r); }
        for i in &ids {
            // Judged after marking, because an accepted change is no longer a reason.
            let why = if on { iv.data.borrow().verdict(&iv.history.borrow(), i).filter(|v| v.0 != Verdict::Trusted).map(|v| v.1) } else { None };
            let r = iv.history.borrow_mut().set_familiar(i, why);
            self.saved(r);
        }
        self.after_history();
    }

    // MARK: Notifications

    /// Acts on a button in a notification. Removing only opens the list of files, like it does in the window.
    pub(crate) fn answer(&self, a: Answer, id: String) {
        if !self.ivars().scanned.get() { *self.ivars().waiting.borrow_mut() = Some((a, id)); return; }
        let running = { let d = self.ivars().data.borrow(); d.groups.iter().any(|g| g.id == id) || d.items.iter().find(|i| i.id == id).is_some_and(|i| d.running(i).is_some()) };
        if let Some(key) = id.strip_prefix("keep:") {
            match a {
                Answer::Allow => self.perform_on(Act::Allow, id),
                Answer::Stop => self.perform_on(Act::Stop, key.to_string()),
                _ => { self.show_window(); self.select(&id); }
            }
            return;
        }
        match a {
            Answer::Keep => self.set_familiar(&id, true),
            Answer::Stop if running => self.perform_on(Act::Stop, id),
            _ => {
                self.show_window();
                self.select(&id);
                if a == Answer::Remove { self.perform_on(Act::Uninstall, id); }
            }
        }
    }
    fn select(&self, id: &str) {
        let Some(v) = self.ivars().views.get() else { return };
        let s = if id.starts_with("keep:") { Section::Undo } else if self.ivars().history.borrow().is_new(id) { Section::New } else if self.ivars().data.borrow().items.iter().any(|i| i.id == id) { Section::Startup } else { Section::Running };
        if let Some(n) = SECTIONS.iter().position(|x| x.0 == s) { v.sidebar.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(n), false); }
        *self.ivars().selected.borrow_mut() = Some(id.to_string());
        self.ivars().many.borrow_mut().clear();
        self.reload();
    }
    /// Says what arrived. A trusted app that was simply opened stays quiet and only shows in Just Appeared.
    fn announce(&self, fresh: Vec<String>) {
        if !notice::wanted() { return; }
        let subjects: Vec<(String, Subject)> = { let d = self.ivars().data.borrow(); fresh.iter().filter_map(|i| Some((i.clone(), view::subject(&d, i)?))).collect() };
        std::thread::spawn(move || {
            let facts: Vec<_> = subjects.iter().map(|(_, s)| (s.path.clone(), insight::quick(&s.path))).collect();
            on_main(move |c| {
                c.ivars().data.borrow_mut().facts.extend(facts);
                let list = c.worth_telling(&subjects);
                #[cfg(debug_assertions)]
                for n in &list { println!("notice {n:?}"); }
                if list.len() > 3 {
                    let names: Vec<_> = list.iter().take(4).map(|n| n.1.clone()).collect();
                    notice::show(&list[0].0, &format!("{} new things in the background", list.len()), &format!("{} and others. Open Login Control to look at them.", names.join(", ")), Buttons::None);
                } else { for (id, name, text) in &list { notice::show(id, name, text, Buttons::Arrival); } }
                c.reload();
            });
        });
    }
    fn worth_telling(&self, subjects: &[(String, Subject)]) -> Vec<(String, String, String)> {
        let (d, h) = (self.ivars().data.borrow(), self.ivars().history.borrow());
        let mut told: Vec<&str> = vec![];
        let mut out = vec![];
        // Something that starts by itself says more than the same program running, so it goes first.
        for startup in [true, false] {
            for (id, s) in subjects {
                let item = d.items.iter().find(|i| i.id == *id);
                if item.is_some() != startup || item.is_some_and(|i| i.kind == Kind::Leftover) || told.contains(&s.path.as_str()) || !h.is_new(id) { continue; }
                let Some((v, why)) = d.verdict(&h, id) else { continue };
                let changed = h.changed(id);
                if !startup && changed.is_none() && v == Verdict::Trusted { continue; }
                let name = item.map(|i| i.name.clone()).or_else(|| d.groups.iter().find(|g| g.id == *id).map(|g| g.name.clone())).unwrap_or_default();
                let what = if changed.is_some() { "Changed" } else if startup { "Now starts by itself" } else { "Running for the first time" };
                told.push(&s.path);
                out.push((id.clone(), name, format!("{what}. {v:?}: {}", why.chars().next().map(|f| f.to_lowercase().collect::<String>() + &why[f.len_utf8()..]).unwrap_or_default())));
            }
        }
        out
    }

    /// Works out a verdict for every row, a few programs at a time.
    fn judge_all(&self) {
        static JUDGING: AtomicBool = AtomicBool::new(false);
        let paths: Vec<String> = {
            let d = self.ivars().data.borrow();
            let mut p: Vec<String> = d.groups.iter().map(|g| &g.id).chain(d.items.iter().map(|i| &i.id)).filter_map(|id| Some(view::subject(&d, id)?.path)).collect();
            p.sort();
            p.dedup();
            p
        };
        let mut wholes: Vec<String> = paths.iter().map(|p| grouping::outer_app(p).unwrap_or(p.clone())).collect();
        wholes.sort();
        wholes.dedup();
        if JUDGING.swap(true, Ordering::SeqCst) { return; }
        std::thread::spawn(move || {
            // Last time's answers fill the list right away. Then everything is checked again and shown in one go, so rows don't jump around.
            static SAVED: Mutex<Option<Vec<(String, insight::Quick)>>> = Mutex::new(None);
            let old = if SAVED.lock().unwrap().is_none() { insight::remembered() } else { Default::default() };
            if !old.is_empty() { on_main(move |c| { for (p, q) in old { c.ivars().data.borrow_mut().facts.entry(p).or_insert(q); } c.reload(); }); }
            let mut facts = each(&paths, insight::quick);
            facts.sort_by(|a, b| a.0.cmp(&b.0));
            let mut saved = SAVED.lock().unwrap();
            if saved.as_ref() != Some(&facts) {
                *saved = Some(facts.clone());
                insight::remember_all();
                on_main(move |c| { c.ivars().data.borrow_mut().facts.extend(facts); c.reload(); });
            }
            drop(saved);
            // Sizes and dates change slowly and take longer to read.
            static LAST: Mutex<Option<(Vec<String>, Instant)>> = Mutex::new(None);
            let due = LAST.lock().unwrap().as_ref().is_none_or(|(w, t)| *w != wholes || t.elapsed() > Duration::from_secs(600));
            if due {
                let usage = each(&wholes, insight::usage);
                on_main(move |c| { c.ivars().data.borrow_mut().usage.extend(usage); c.reload(); });
                *LAST.lock().unwrap() = Some((wholes, Instant::now()));
            }
            JUDGING.store(false, Ordering::SeqCst);
        });
    }

    /// Everything that's installed, and what deleted apps left. Slower, so only now and then or after a change.
    fn search_all(&self) {
        static SEARCHING: AtomicBool = AtomicBool::new(false);
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let due = SEARCH.load(Ordering::SeqCst) || LAST.lock().unwrap().is_none_or(|t| t.elapsed() > Duration::from_secs(600));
        if !due || SEARCHING.swap(true, Ordering::SeqCst) { return; }
        SEARCH.store(false, Ordering::SeqCst);
        let labels: Vec<String> = self.ivars().data.borrow().items.iter().filter_map(|i| i.label.clone()).collect();
        std::thread::spawn(move || {
            let found = orphans::apps(&rules());
            let apps: Vec<App> = each(&found, maker::of).into_iter().map(|(path, maker)| App { path, maker }).collect();
            let own = update::this_app().ok().map(|p| p.to_string_lossy().into_owned());
            let here = orphans::Installed::find(&rules(), &labels);
            let left = orphans::find(&rules(), &here, insight::catalog::saved(&home()).as_deref(), insight::has_full_disk_access());
            let usage = each(&found, insight::usage);
            on_main(move |c| {
                { let mut d = c.ivars().data.borrow_mut(); (d.apps, d.orphans, d.own, d.searched) = (apps, left, own, true); d.usage.extend(usage); }
                c.reload();
            });
            *LAST.lock().unwrap() = Some(Instant::now());
            SEARCHING.store(false, Ordering::SeqCst);
            // Checking a big app's signature reads all of it, so it happens one sweep at a time, and an unchanged app keeps its last answer.
            static SWEEPING: AtomicBool = AtomicBool::new(false);
            if SWEEPING.swap(true, Ordering::SeqCst) { return; }
            let known = insight::remembered();
            let facts = each(&found, |p| known.get(p).cloned().unwrap_or_else(|| insight::quick(p)));
            on_main(move |c| { let mut d = c.ivars().data.borrow_mut(); for (p, q) in facts { d.facts.entry(p).or_insert(q); } drop(d); c.reload(); });
            insight::remember_all();
            #[cfg(debug_assertions)]
            println!("swept");
            SWEEPING.store(false, Ordering::SeqCst);
        });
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
        let text = format!("You have {}. This downloads {} from GitHub and reopens Login Control. The old version is kept in case you need it.\n\n{notes}", update::VERSION, view::bytes(r.size));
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

    /// The same action for every selected row.
    fn perform_many(&self, a: Act, ids: Vec<String>) {
        let iv = self.ivars();
        match a {
            Act::Stop => { let all = view::running(&iv.data.borrow(), &ids); work(move || (all.iter().flat_map(|g| actions::stop(g, false)).collect(), vec![])); }
            Act::TurnOff => {
                let mut items: Vec<Item> = vec![];
                { let d = iv.data.borrow(); for i in ids.iter().flat_map(|i| view::login_items(&d, i)).filter(|i| i.enabled && view::can_switch(i)) { if !items.iter().any(|x| x.id == i.id) { items.push(i.clone()); } } }
                work(move || turn_all_off(&items));
            }
            Act::Guard => self.guard(&ids),
            Act::Known => for i in ids.iter().filter(|i| iv.history.borrow().is_new(i)).cloned().collect::<Vec<_>>() { self.set_familiar(&i, true); },
            Act::Uninstall | Act::Discard => self.remove(ids),
            _ => {}
        }
    }
    /// Starts keeping things off: no more opening at login, stopped now, and watched from here on.
    fn guard(&self, ids: &[String]) {
        let iv = self.ivars();
        let (rules, items, groups) = {
            let d = iv.data.borrow();
            let rules: Vec<(String, Kept)> = ids.iter().filter_map(|i| view::guard(&d, i)).filter(|g| !iv.history.borrow().kept().contains_key(&g.0)).collect();
            let mut items: Vec<Item> = vec![];
            for i in ids.iter().flat_map(|i| view::login_items(&d, i)).filter(|i| i.enabled && view::can_switch(i)) { if !items.iter().any(|x| x.id == i.id) { items.push(i.clone()); } }
            (rules, items, view::running(&d, ids))
        };
        for (id, k) in rules { let r = iv.history.borrow_mut().keep_off(&id, k); self.saved(r); }
        for g in &groups { iv.guarded.borrow_mut().insert(g.id.clone(), Guarded { process: process_of(g), acted: Instant::now(), told: None }); }
        self.after_history();
        work(move || {
            let (mut p, off) = turn_all_off(&items);
            p.extend(groups.iter().flat_map(|g| actions::stop(g, false)));
            (p, off)
        });
    }
    /// Stops whatever came back although it should stay off. This runs by itself, so nothing here may raise a prompt.
    fn enforce(&self) {
        if BUSY.load(Ordering::SeqCst) { return; }
        let iv = self.ivars();
        let mut jobs: Vec<(String, Kept, Option<Group>, Vec<Item>, bool, bool)> = vec![];
        {
            let (d, h, mut seen) = (iv.data.borrow(), iv.history.borrow(), iv.guarded.borrow_mut());
            for (id, k) in h.kept() {
                let g = d.groups.iter().find(|g| g.id == *id && !actions::protected(g));
                let items: Vec<Item> = view::relapsed(&d, k).into_iter().cloned().collect();
                if g.is_none() && items.is_empty() { continue; }
                let process = g.map(process_of).unwrap_or_default();
                let last = seen.get(id).cloned();
                let again = last.as_ref().is_some_and(|l| l.process == process);
                // The same process may still be asking about unsaved work, so it isn't pestered.
                if again && last.as_ref().is_some_and(|l| l.acted.elapsed() < Duration::from_secs(60)) { continue; }
                // Something that restarts every few seconds is worth one notification, not hundreds.
                let tell = !again && last.as_ref().and_then(|l| l.told).is_none_or(|t| t.elapsed() > Duration::from_secs(600));
                // Being switched back on and starting again is one return, not two.
                let counts = !again && (g.is_some() || last.as_ref().is_none_or(|l| l.acted.elapsed() > Duration::from_secs(600)));
                seen.insert(id.clone(), Guarded { process, acted: Instant::now(), told: if tell { Some(Instant::now()) } else { last.and_then(|l| l.told) } });
                jobs.push((id.clone(), k.clone(), g.cloned(), items, tell, counts));
            }
        }
        for (id, k, g, items, tell, counts) in jobs {
            // What restarts it may have been switched back on since the last look.
            if g.is_some() && items.is_empty() { RESCAN.store(true, Ordering::SeqCst); }
            let root = g.as_ref().is_some_and(|g| g.procs.iter().any(|p| p.uid != unsafe { libc::getuid() }));
            std::thread::spawn(move || {
                let (_, off) = turn_all_off(&items);
                if let Some(g) = g.as_ref().filter(|_| !root) { actions::stop_quietly(g); }
                on_main(move |c| {
                    if !root && counts { let r = c.ivars().history.borrow_mut().came_back(&id, actions::now()); c.saved(r); }
                    for t in off { let r = c.ivars().history.borrow_mut().add_off(t); c.saved(r); }
                    #[cfg(debug_assertions)]
                    println!("kept off {} root={root} tell={tell}", k.name);
                    if tell && notice::wanted() {
                        if root { notice::show(&format!("keep:{id}"), &format!("{} is back", k.name), "You asked to keep it off. Stopping it needs your approval.", Buttons::StopOrAllow); }
                        else { notice::show(&format!("keep:{id}"), &format!("{} came back and was stopped", k.name), "You asked to keep it off.", Buttons::Allow); }
                    }
                    c.after_history();
                });
            });
        }
    }
    fn remove(&self, ids: Vec<String>) {
        let mut targets: Vec<Target> = vec![];
        for t in ids.iter().filter_map(|i| self.ivars().data.borrow().target(i)) {
            // An app and its own helper can both be selected.
            if t.app.is_none() || !targets.iter().any(|x| x.app == t.app) { targets.push(t); }
        }
        if targets.is_empty() { return; }
        begin(move || {
            let now = actions::now() as i64;
            let mut taken: std::collections::HashSet<String> = Default::default();
            let list: Vec<(Target, Vec<Leftover>)> = targets.into_iter().map(|t| {
                let mut files = if t.orphans.is_empty() { rules().find(t.app.as_deref(), &t.name, &t.items) } else {
                    t.orphans.iter().flat_map(|o| o.files.iter().map(|f| Leftover { path: f.0.clone(), certain: o.likely(now), size: f.1.unwrap_or(0),
                        why: if o.maker_here { "Another app may still use it" } else if o.active(now) { "Changed in the last month" } else { "Its app is gone" } })).collect()
                };
                files.retain(|f| taken.insert(f.path.clone()));
                (t, files)
            }).collect();
            on_main(move |c| c.confirm_uninstall(list));
        });
    }
    /// Shows how much space the ticked files take.
    fn add_up(&self) {
        let t = self.ivars().tally.borrow();
        let Some(t) = &*t else { return };
        let on: Vec<u64> = t.boxes.iter().filter(|b| b.0.state() == NSControlStateValueOn).map(|b| b.1).collect();
        t.line.setStringValue(&ns(&format!("{} ticked, {}", view::count(on.len(), "item"), view::bytes(on.iter().sum()))));
    }

    fn perform(&self, a: Act) {
        let many = self.ivars().many.borrow().clone();
        if !many.is_empty() && !matches!(a, Act::FullList | Act::Names) { return self.perform_many(a, many); }
        let id = self.ivars().selected.borrow().clone().unwrap_or_default();
        self.perform_on(a, id);
    }
    fn perform_on(&self, a: Act, id: String) {
        let iv = self.ivars();
        let group = iv.data.borrow().groups.iter().find(|g| g.id == id).cloned();
        let item = iv.data.borrow().items.iter().find(|i| i.id == id).cloned();
        // Stopping something in Starts at Login means stopping whatever it started.
        let running = group.clone().or_else(|| { let d = iv.data.borrow(); item.as_ref().and_then(|i| d.running(i).cloned()) });
        match a {
            Act::Names => begin(|| {
                let r = online::app_list(&home(), actions::now());
                SEARCH.store(true, Ordering::SeqCst);
                on_main(move |c| if let Err(e) = r { c.tell("The app list didn’t download", &e); });
            }),
            Act::Online => if let Some(s) = view::subject(&iv.data.borrow(), &id) { self.check_online(id, s) },
            Act::Ask => self.ask_claude(id),
            Act::Identify => if let Some(s) = view::subject(&iv.data.borrow(), &id) {
                begin(move || {
                    let r = insight::read_as_admin(&s.path);
                    on_main(move |c| { if let Err(e) = r { c.tell("Its maker couldn’t be read", &e); } c.look_again(&id); });
                });
            },
            Act::Reveal => {
                if let Some(p) = iv.shown.borrow().as_ref().and_then(|i| i.path.clone()) {
                    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[NSURL::fileURLWithPath(&ns(&p))]));
                }
            }
            Act::Settings => {
                open_url("x-apple.systempreferences:com.apple.LoginItems-Settings.extension");
            }
            Act::Known => self.set_familiar(&id, true),
            Act::Guard => self.guard(&[id]),
            Act::Allow => {
                let key = id.strip_prefix("keep:").map(str::to_string).or_else(|| view::guard(&iv.data.borrow(), &id).map(|g| g.0)).unwrap_or(id);
                let r = iv.history.borrow_mut().allow(&key);
                self.saved(r);
                iv.guarded.borrow_mut().remove(&key);
                self.after_history();
            }
            Act::Browser => {
                let e = iv.data.borrow().extensions.iter().find(|e| e.id == id).cloned();
                if let Some(e) = e { open_browser(&e); }
            }
            Act::Forget => self.set_familiar(&id, false),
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
            Act::Stop => if let Some(g) = running { work(move || (actions::stop(&g, false), vec![])) },
            Act::Resume => if let Some(g) = running { work(move || (actions::resume(&g), vec![])) },
            Act::Pause => if let Some(g) = running {
                let text = if g.runs_as_root() { "It has full system access. Pausing something like a VPN can cut off your internet until you resume it." }
                           else { "Its windows and menus will freeze until you resume it." };
                let al = self.alert(&format!("Pause “{}”?", g.name), text, Some(("Pause", false)));
                self.sheet(&al, move || { let g = g.clone(); work(move || (actions::pause(&g), vec![])) });
            },
            Act::Force => if let Some(g) = running {
                let al = self.alert(&format!("Force “{}” to stop?", g.name), "Any unsaved work in it will be lost.", Some(("Force Stop", true)));
                self.sheet(&al, move || { let g = g.clone(); work(move || (actions::stop(&g, true), vec![])) });
            },
            Act::KeepOff => if let Some(g) = running {
                let items: Vec<Item> = view::login_items(&iv.data.borrow(), &id).into_iter().filter(|i| i.enabled && view::can_switch(i)).cloned().collect();
                work(move || {
                    let (mut p, off) = turn_all_off(&items);
                    p.extend(actions::stop(&g, false));
                    (p, off)
                });
            },
            Act::TurnOff => {
                let items: Vec<Item> = view::login_items(&iv.data.borrow(), &id).into_iter().filter(|i| i.enabled && view::can_switch(i)).cloned().collect();
                work(move || turn_all_off(&items));
            }
            Act::TurnOn => {
                let items: Vec<Item> = view::login_items(&iv.data.borrow(), &id).into_iter().filter(|i| !i.enabled && view::can_switch(i)).cloned().collect();
                if !items.is_empty() {
                    // The saved entry knows best how it was set up. Something turned off elsewhere has none, so describe it from its item.
                    let off = iv.history.borrow().turned_off().to_vec();
                    let list: Vec<TurnedOff> = items.iter().map(|i| off.iter().find(|t| (t.label.is_some() && t.label == i.label) || (t.app.is_some() && i.kind == Kind::LoginApp && t.app == i.app)).cloned()
                        .unwrap_or_else(|| actions::as_turned_off(i))).collect();
                    return begin(move || {
                        let results: Vec<_> = list.into_iter().map(|t| { let r = actions::turn_on(&t); (t, r) }).collect();
                        on_main(move |c| {
                            let mut problems = vec![];
                            for (t, r) in results {
                                match r {
                                    Ok(()) => { let s = c.ivars().history.borrow_mut().drop_off(&t); c.saved(s); c.note_login(&t, true); }
                                    Err(e) => problems.push(e),
                                }
                            }
                            if !problems.is_empty() { c.tell("Couldn’t turn it on", &problems.join("\n")); }
                            c.after_history();
                        });
                    });
                }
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
                        SEARCH.store(true, Ordering::SeqCst);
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
            Act::Uninstall | Act::Discard => self.remove(vec![id]),
        }
    }

    fn confirm_uninstall(&self, all: Vec<(Target, Vec<Leftover>)>) {
        let mtm = self.mtm();
        let (small, second) = (NSFont::systemFontOfSize(NSFont::smallSystemFontSize()), NSColor::secondaryLabelColor());
        let orphans = all.iter().all(|t| !t.0.orphans.is_empty());
        let one = if all.len() == 1 { all[0].0.name.clone() } else { String::new() };
        if all.iter().all(|t| t.1.is_empty()) {
            let what = if one.is_empty() { "these".into() } else { format!("“{one}”") };
            return self.tell(&format!("I can’t remove {what} safely"), "The files are outside the folders this app may touch. Use Show in Finder to look at them yourself.");
        }
        let list = stack(mtm, 8.0);
        let mut boxes: Vec<Vec<Retained<NSButton>>> = vec![];
        let short = home();
        for (t, files) in &all {
            if all.len() > 1 { list.addArrangedSubview(&label(&if files.is_empty() { format!("{}: can’t be removed here", t.name) } else { t.name.clone() }, &NSFont::boldSystemFontOfSize(12.0), &NSColor::labelColor(), mtm)); }
            let mut mine = vec![];
            for f in files {
                let (folder, name_of) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
                let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns(name_of), Some(self), Some(sel!(ticked:)), mtm) };
                b.setState(if f.certain { NSControlStateValueOn } else { NSControlStateValueOff });
                b.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
                b.setToolTip(Some(&ns(&f.path)));
                b.widthAnchor().constraintEqualToConstant(420.0).setActive(true);
                let pair = stack(mtm, 1.0);
                pair.addArrangedSubview(&b);
                let size = if t.orphans.iter().flat_map(|o| &o.files).any(|x| x.0 == f.path && x.1.is_none()) { "size not measured".into() } else { view::bytes(f.size) };
                pair.addArrangedSubview(&label(&format!("{}, {size}. In {}", f.why, folder.replacen(&short, "~", 1)), &small, &second, mtm));
                list.addArrangedSubview(&pair);
                mine.push(b);
            }
            boxes.push(mine);
        }
        let scroll = top_scroll(&list, 10.0, mtm);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setFrame(NSRect::new(NSPoint::new(0.0, 24.0), NSSize::new(460.0, 250.0)));
        let line = label("", &NSFont::systemFontOfSize(12.0), &NSColor::labelColor(), mtm);
        line.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(460.0, 18.0)));
        let both = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(460.0, 274.0)));
        both.addSubview(&scroll);
        both.addSubview(&line);
        *self.ivars().tally.borrow_mut() = Some(Tally { boxes: boxes.iter().flatten().cloned().zip(all.iter().flat_map(|t| &t.1).map(|f| f.size)).collect(), line });
        self.add_up();
        let title = match (orphans, one.is_empty()) { (true, true) => "Remove these leftovers?".into(), (true, false) if one == "Leftovers" => "Remove these leftovers?".into(), (true, false) => format!("Remove what “{one}” left behind?"),
            (false, true) => format!("Uninstall {}?", view::count(all.len(), "item")), _ => format!("Uninstall “{one}”?") };
        let a = self.alert(&title, if orphans { "Ticked items move to the Trash, and you can put them back. Space is freed when you empty the Trash." }
            else { "Ticked items move to the Trash, and you can put them back. Unticked items only might belong, so check them first. Anything running is stopped before it moves." }, Some(("Move to Trash", true)));
        a.setAccessoryView(Some(&both));
        self.sheet(&a, move || {
            let jobs: Vec<(Target, Vec<String>)> = all.iter().zip(&boxes).map(|((t, files), b)| (t.clone(), files.iter().zip(b).filter(|(_, b)| b.state() == NSControlStateValueOn).map(|(f, _)| f.path.clone()).collect::<Vec<_>>()))
                .filter(|j| !j.1.is_empty()).collect();
            if !jobs.is_empty() { begin(move || uninstall(jobs)); }
        });
    }
}

// MARK: Worker threads

/// Tells one run of a program from the next.
fn process_of(g: &Group) -> String { g.procs.iter().min_by_key(|p| (p.epoch, p.pid)).map(|p| format!("{} {}", p.pid, p.started)).unwrap_or_default() }

/// Opens the browser's own page for an extension. Only the browser itself understands these addresses.
fn open_browser(e: &extensions::Extension) {
    let w = NSWorkspace::sharedWorkspace();
    let app = format!("/Applications/{}.app", e.browser);
    let Some(app) = [app.clone(), format!("{}{app}", home())].into_iter().find(|p| std::path::Path::new(p).exists()) else { return };
    let app = NSURL::fileURLWithPath(&ns(&app));
    let how = NSWorkspaceOpenConfiguration::configuration();
    match e.page.as_deref().and_then(|p| NSURL::URLWithString(&ns(p))) {
        Some(u) => w.openURLs_withApplicationAtURL_configuration_completionHandler(&NSArray::from_retained_slice(&[u]), &app, &how, None),
        None => w.openApplicationAtURL_configuration_completionHandler(&app, &how, None),
    }
}

fn open_url(u: &str) { if let Some(u) = NSURL::URLWithString(&ns(u)) { NSWorkspace::sharedWorkspace().openURL(&u); } }

/// Looks at several paths, four at a time.
fn each<T: Send>(paths: &[String], look: impl Fn(&str) -> T + Sync) -> Vec<(String, T)> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = Mutex::new(vec![]);
    std::thread::scope(|s| for _ in 0..4 {
        s.spawn(|| while let Some(p) = paths.get(next.fetch_add(1, Ordering::SeqCst)) { let t = look(p); done.lock().unwrap().push((p.clone(), t)); });
    });
    done.into_inner().unwrap()
}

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
fn uninstall(jobs: Vec<(Target, Vec<String>)>) {
    let (mut problems, mut off, mut gone) = (vec![], vec![], vec![]);
    for (t, paths) in jobs {
        // Turn off first, otherwise macOS could restart it halfway through.
        let on: Vec<Item> = t.items.into_iter().filter(|i| i.enabled && matches!(actions::off_by(i), actions::OffBy::Launchd | actions::OffBy::LoginList)).collect();
        let (p, o) = turn_all_off(&on);
        // A login item that can't be switched off goes away with its app, so only system-wide failures matter here.
        if on.iter().any(|i| i.kind == Kind::Daemon) { problems.extend(p); }
        off.extend(o);
        let mut alive = false;
        if let Some(g) = &t.group {
            problems.extend(actions::stop(g, false));
            for _ in 0..20 {
                alive = actions::alive(g);
                if !alive { break; }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        if alive {
            problems.push(format!("“{}” is still running, maybe asking you to save something. None of its files were moved to the Trash. Close it or use Force Stop, then try again.", t.name));
            continue;
        }
        let (p, r) = actions::trash(&paths, &t.name, &rules());
        problems.extend(p);
        if !r.files.is_empty() { gone.push(r); }
    }
    SEARCH.store(true, Ordering::SeqCst);
    on_main(move |c| {
        {
            // Shows right away. The next look at the disk confirms it.
            let mut d = c.ivars().data.borrow_mut();
            let went = |p: &str| gone.iter().any(|r| r.files.iter().any(|f| f.0 == p));
            d.apps.retain(|a| !went(&a.path));
            for o in &mut d.orphans { o.files.retain(|f| !went(&f.0)); }
            d.orphans.retain(|o| !o.files.is_empty());
        }
        for r in gone { let s = c.ivars().history.borrow_mut().add_removed(r); c.saved(s); }
        c.ivars().many.borrow_mut().clear();
        finish(c, problems, off);
    });
}

fn start_watching() {
    std::thread::spawn(|| {
        let (home, uid) = (home(), unsafe { libc::getuid() });
        let mut items: Vec<Item> = vec![];
        let mut tick = 0u32;
        let mut load = Load::open(&home);
        let mut turns = 0u32;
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
            load.add(&groups, actions::now());
            let weeks = (turns.is_multiple_of(12)).then(|| { load.save(&home); load.weeks(actions::now()) });
            turns += 1;
            let found = full.then(|| extensions::find(&home));
            on_main(move |c| {
                c.more(weeks, found);
                c.receive(groups, scan, makers);
            });
            for _ in 0..10 {
                if RESCAN.load(Ordering::SeqCst) { break; }
                std::thread::sleep(Duration::from_millis(500));
            }
            tick += 1;
        }
    });
}

impl Controller {
    fn more(&self, weeks: Option<Vec<Week>>, found: Option<Vec<extensions::Extension>>) {
        let iv = self.ivars();
        if let Some(w) = weeks { iv.data.borrow_mut().weeks = w; }
        let Some(found) = found else { return };
        let seen = found.iter().map(|e| Sighting { id: e.id.clone(), name: e.name.clone(), path: Some(e.path.clone()), maker: None, verified: false, setup: None }).collect();
        iv.data.borrow_mut().extensions = found;
        let r = iv.history.borrow_mut().record_extensions(seen, actions::now());
        match r {
            Ok(new) if !new.is_empty() => {
                if notice::wanted() {
                    let d = iv.data.borrow();
                    for e in new.iter().take(3).filter_map(|n| d.extensions.iter().find(|e| e.id == *n)) {
                        #[cfg(debug_assertions)]
                        println!("extension {}", e.name);
                        notice::show(&e.id, &format!("New in {}: {}", e.browser, e.name), if e.every_site { "This browser extension can read every website you visit." } else { "A browser extension was added." }, Buttons::None);
                    }
                }
                self.after_history();
            }
            Ok(_) => {}
            Err(e) => self.saved(Err(e)),
        }
    }
    fn receive(&self, groups: Vec<Group>, scan: Option<(Vec<Item>, bool)>, makers: HashMap<String, maker::Maker>) {
        let iv = self.ivars();
        let mut expected = false;
        let scanned = scan.is_some();
        {
            let mut d = iv.data.borrow_mut();
            d.groups = groups;
            d.makers = makers;
            if let Some((i, e)) = scan {
                d.items = i;
                expected = e;
                if !BUSY.load(Ordering::SeqCst) { *iv.flipped.borrow_mut() = None; }
            }
        }
        iv.scanned.set(true);
        // Turning on Open at Login for this app isn't news.
        let own = update::this_app().ok().map(|p| p.to_string_lossy().into_owned());
        let seen: Vec<Sighting> = {
            let d = iv.data.borrow();
            let see = |id: &str, name: &str, path: Option<String>, setup: Option<String>| {
                let m = d.makers.get(id);
                Sighting { id: id.into(), name: name.into(), path, maker: m.and_then(|m| m.key()), verified: m.is_some_and(|m| m.verified()), setup }
            };
            d.groups.iter().filter(|g| !actions::protected(g)).map(|g| see(&g.id, &g.name, Some(g.app.clone().unwrap_or_else(|| g.path.clone())), None))
                .chain(d.items.iter().filter(|i| !view::is_apple(i) && !own.as_ref().is_some_and(|o| i.app.as_deref() == Some(o))).map(|i| see(&i.id, &i.name, i.plist.clone().or_else(|| i.subject().map(str::to_string)), i.setup()))).collect()
        };
        let r = iv.history.borrow_mut().record(seen, actions::now(), expected);
        match r {
            Ok(fresh) if fresh.is_empty() => self.reload(),
            Ok(fresh) => {
                iv.arrived.borrow_mut().extend(fresh);
                if !scanned { RESCAN.store(true, Ordering::SeqCst); }
                self.after_history();
            }
            Err(e) => { self.saved(Err(e)); self.reload(); }
        }
        if scanned { let new = iv.arrived.take(); if !new.is_empty() { self.announce(new); } }
        self.enforce();
        self.judge_all();
        self.search_all();
        let answer = iv.waiting.borrow_mut().take();
        if let Some((a, id)) = answer { self.answer(a, id); }
    }
}

/// Debug builds only: walks through the window from a script such as "go 1;pick dummy;act Stop;shot /tmp/a.png",
/// one step every few seconds, so the wiring can be checked without anyone at the keyboard.
#[cfg(debug_assertions)]
fn picture(view: &NSView, to: &str) {
    let b = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(b) else { return };
    view.cacheDisplayInRect_toBitmapImageRep(b, &rep);
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    if let Some(d) = png { println!("shot {to}: {}", d.writeToFile_atomically(&ns(to), true)); }
}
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
                    // Adds to the selection, like a Command-click.
                    "also" => if let Some(n) = c.ivars().rows.borrow().iter().position(|r| r.name == arg) { v.table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(n), true); },
                    "act" => if let Some(a) = Act::ALL.iter().find(|a| format!("{a:?}") == arg) {
                        let offered = c.ivars().shown.borrow().as_ref().is_some_and(|i| i.offers(*a));
                        println!("act {arg}: offered {offered}");
                        if offered || *a == Act::Names { c.perform(*a); }
                    },
                    "update" => c.look_for_update(),
                    "rescan" => RESCAN.store(true, Ordering::SeqCst),
                    "flip" => c.flip_login(arg == "on"),
                    // The inspector alone, because its see-through background hides it from "shot".
                    "panel" => { println!("panel {:?} of {:?}", v.details.frame().size, v.details.enclosingScrollView().map(|s| s.contentSize())); picture(&v.details, arg); }
                    "settings" => c.show_settings(),
                    "login" => println!("login {arg}: {:?} on={} approval={}", if arg == "look" { Ok(()) } else { notice::open_at_login(arg == "on") }, notice::opens_at_login(), notice::needs_approval()),
                    // As if a button in a notification was clicked: "notice Keep NAME".
                    "notice" => if let Some((a, name)) = arg.split_once(' ') {
                        let id = c.ivars().data.borrow().items.iter().find(|i| i.name == name && a != "Allow").map(|i| i.id.clone());
                        let a = match a { "Keep" => Answer::Keep, "Stop" => Answer::Stop, "Remove" => Answer::Remove, "Allow" => Answer::Allow, _ => Answer::Open };
                        let id = id.or_else(|| c.ivars().history.borrow().kept().iter().find(|k| k.1.name == name && a == Answer::Allow).map(|k| format!("keep:{}", k.0)));
                        if let Some(id) = id { c.answer(a, id); }
                    },
                    "setshot" => if let Some(view) = c.ivars().settings.get().and_then(|w| w.window.contentView()).and_then(|v| unsafe { v.superview() }) { picture(&view, arg); },
                    "ok" => if let Some(s) = v.window.attachedSheet() { v.window.endSheet_returnCode(&s, NSAlertFirstButtonReturn) },
                    "cancel" => if let Some(s) = v.window.attachedSheet() { v.window.endSheet_returnCode(&s, NSAlertSecondButtonReturn) },
                    "info" => println!("{:?}", c.ivars().shown.borrow().as_ref().map(|i| format!("{i:#?}"))),
                    "rows" => for r in c.ivars().rows.borrow().iter() { println!("{} | {} | {} | {} | {:?} | {}", r.name, r.kind, r.maker, r.status, r.verdict, r.notes); },
                    "shot" => {
                        let w = v.window.attachedSheet().unwrap_or_else(|| v.window.clone());
                        let view = w.contentView().and_then(|v| unsafe { v.superview() }).expect("frame");
                        picture(&view, arg);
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
    if std::env::var_os("LC_QUIET").is_some() { app.setActivationPolicy(NSApplicationActivationPolicy::Accessory); }
    #[cfg(debug_assertions)]
    if std::env::var_os("LC_DARK").is_some() { app.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref()); }
    let c = Controller::create(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*c)));
    APP.with(|a| { let _ = a.set(c); });
    app.run();
}
