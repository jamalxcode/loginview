//! Notifications for new arrivals, and opening Login Control at login. Both are the person's choice in Settings.
use crate::ui::{ns, on_main};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSObject, NSObjectProtocol, NSSet, NSString, NSUserDefaults};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use objc2_user_notifications::*;
use std::sync::OnceLock;

const NEW: &str = "arrival";
const MANY: &str = "arrivals";
const KEPT: &str = "kept";
const KEPT_ADMIN: &str = "kept-admin";

/// Which buttons a notification gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Buttons { None, Arrival, Allow, StopOrAllow }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer { Open, Keep, Stop, Remove, Allow }

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "LCNotices"]
    struct Listener;
    unsafe impl NSObjectProtocol for Listener {}
    unsafe impl UNUserNotificationCenterDelegate for Listener {
        // Shown even while the window is in front, since the list may be scrolled elsewhere.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(&self, _c: &UNUserNotificationCenter, _n: &UNNotification, done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn answered(&self, _c: &UNUserNotificationCenter, r: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            let id = r.notification().request().identifier().to_string();
            let answer = match r.actionIdentifier().to_string().as_str() { "keep" => Answer::Keep, "stop" => Answer::Stop, "remove" => Answer::Remove, "allow" => Answer::Allow, _ => Answer::Open };
            on_main(move |c| c.answer(answer, id));
            done.call(());
        }
    }
);
unsafe impl Send for Listener {}
unsafe impl Sync for Listener {}
static LISTENER: OnceLock<Retained<Listener>> = OnceLock::new();

pub fn wanted() -> bool { !NSUserDefaults::standardUserDefaults().boolForKey(&ns("NoNotifications")) }
pub fn want(on: bool) {
    NSUserDefaults::standardUserDefaults().setBool_forKey(!on, &ns("NoNotifications"));
    if on { ask(); }
}
/// Notifications only work from inside an app bundle. Asking for them anywhere else would crash.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier().map(|_| UNUserNotificationCenter::currentNotificationCenter())
}
/// Must run while the app starts, so that a click on an old notification still arrives.
pub fn listen() {
    let Some(c) = center() else { return };
    let l = LISTENER.get_or_init(|| { let l = Listener::alloc().set_ivars(()); unsafe { msg_send![super(l), init] } });
    c.setDelegate(Some(ProtocolObject::from_ref(&**l)));
    let act = |id: &str, title: &str, o| UNNotificationAction::actionWithIdentifier_title_options(&ns(id), &ns(title), o);
    let keep = act("keep", "Keep", UNNotificationActionOptions::empty());
    let stop = act("stop", "Stop", UNNotificationActionOptions::empty());
    let remove = act("remove", "Remove…", UNNotificationActionOptions::Foreground | UNNotificationActionOptions::Destructive);
    let allow = act("allow", "Allow It Again", UNNotificationActionOptions::empty());
    let none: Retained<NSArray<NSString>> = NSArray::new();
    let kind = |id: &str, a: &[&UNNotificationAction]| UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(&ns(id), &NSArray::from_slice(a), &none, UNNotificationCategoryOptions::empty());
    c.setNotificationCategories(&NSSet::from_retained_slice(&[kind(NEW, &[&keep, &stop, &remove]), kind(MANY, &[]), kind(KEPT, &[&allow]), kind(KEPT_ADMIN, &[&stop, &allow])]));
}
/// macOS asks the person once. After that this does nothing.
pub fn ask() {
    if let Some(c) = center() { c.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &RcBlock::new(|_: Bool, _| {})); }
}
pub fn show(id: &str, title: &str, text: &str, b: Buttons) {
    let Some(c) = center() else { return };
    let n = UNMutableNotificationContent::new();
    n.setTitle(&ns(title));
    n.setBody(&ns(text));
    n.setCategoryIdentifier(&ns(match b { Buttons::None => MANY, Buttons::Arrival => NEW, Buttons::Allow => KEPT, Buttons::StopOrAllow => KEPT_ADMIN }));
    c.addNotificationRequest_withCompletionHandler(&UNNotificationRequest::requestWithIdentifier_content_trigger(&ns(id), &n, None), None);
}

// MARK: Opening at login

pub fn opens_at_login() -> bool { unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled } }
/// True when macOS wants the person to allow it in System Settings first.
pub fn needs_approval() -> bool { unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::RequiresApproval } }
pub fn open_at_login(on: bool) -> Result<(), String> {
    let s = unsafe { SMAppService::mainAppService() };
    let r = if on { unsafe { s.registerAndReturnError() } } else { unsafe { s.unregisterAndReturnError() } };
    r.map_err(|e| e.localizedDescription().to_string())
}
/// Whether macOS opened the app at login, rather than the person.
pub fn opened_at_login() -> bool {
    use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager};
    let code = |b: &[u8; 4]| u32::from_be_bytes(*b);
    let Some(e) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else { return false };
    unsafe {
        let id: u32 = msg_send![&e, eventID];
        let why: Option<Retained<NSAppleEventDescriptor>> = msg_send![&e, paramDescriptorForKeyword: code(b"prdt")];
        let why: u32 = why.map_or(0, |d| msg_send![&d, enumCodeValue]);
        id == code(b"oapp") && why == code(b"lgit")
    }
}
