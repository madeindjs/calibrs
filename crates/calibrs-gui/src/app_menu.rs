//! Adds "Settings… ⌘," to the macOS application menu that winit builds, and turns
//! clicks on it into a stream the app subscribes to.

use iced::futures::Stream;

#[cfg(target_os = "macos")]
static SETTINGS_REQUESTED: tokio::sync::Notify = tokio::sync::Notify::const_new();

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{NSApplication, NSMenuItem};
    use objc2_foundation::{NSObjectProtocol, NSString};
    use std::sync::atomic::{AtomicBool, Ordering};

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and the class has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "CalibrsMenuTarget"]
        struct MenuTarget;

        unsafe impl NSObjectProtocol for MenuTarget {}

        impl MenuTarget {
            #[unsafe(method(openSettings:))]
            fn open_settings(&self, _sender: Option<&AnyObject>) {
                super::SETTINGS_REQUESTED.notify_one();
            }
        }
    );

    /// Must run once the app has finished launching: winit builds the menu then.
    pub fn install() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(app_menu) = app
            .mainMenu()
            .and_then(|bar| bar.itemAtIndex(0))
            .and_then(|item| item.submenu())
        else {
            return;
        };
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        if INSTALLED.swap(true, Ordering::Relaxed) {
            return;
        }
        let action = sel!(openSettings:);
        let target: Retained<MenuTarget> = unsafe { msg_send![MenuTarget::alloc(mtm), init] };
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Settings…"),
                Some(action),
                &NSString::from_str(","),
            )
        };
        unsafe { item.setTarget(Some(&target)) };
        // winit's menu starts with "About", a separator, then "Services": the usual
        // place for Settings is between the first two groups.
        let index = 2.min(app_menu.numberOfItems());
        app_menu.insertItem_atIndex(&item, index);
        app_menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), index + 1);
        // A menu item holds its target weakly: keep it for the life of the app.
        std::mem::forget(target);
    }
}

#[cfg(target_os = "macos")]
pub use imp::install;

#[cfg(not(target_os = "macos"))]
pub fn install() {}

/// Yields each time "Settings…" is chosen in the menu bar (never on other platforms).
pub fn settings_requests() -> impl Stream<Item = ()> {
    iced::futures::stream::unfold((), |()| async {
        #[cfg(target_os = "macos")]
        SETTINGS_REQUESTED.notified().await;
        #[cfg(not(target_os = "macos"))]
        std::future::pending::<()>().await;
        Some(((), ()))
    })
}
