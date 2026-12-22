//! Route macOS Quit through the same close decision as the window button.
//!
//! The Dock and application menu can ask `AppKit` to terminate without sending
//! a window close. Winit owns the delegate and checks its type. Create the
//! application singleton first, leaving winit's delegate and event loop intact.

use std::cell::{Cell, OnceCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;

thread_local! {
    static PENDING: Cell<bool> = const { Cell::new(false) };
    static CONTEXT: OnceCell<egui::Context> = const { OnceCell::new() };
}

define_class!(
    // SAFETY: An NSApplication with no extra ivars and the same main-thread
    // requirements as its superclass.
    #[unsafe(super(NSApplication))]
    #[name = "DelguiApplication"]
    struct Application;

    impl Application {
        // SAFETY: Matches -[NSApplication terminate:]. Returning keeps the
        // event loop alive until eframe has handled the request and saved.
        #[unsafe(method(terminate:))]
        fn terminate(&self, sender: Option<&AnyObject>) {
            let connected = CONTEXT.with(|slot| slot.get().is_some());
            if !connected {
                // Before eframe connects its Context (for example while a
                // startup error alert is up), defer to AppKit's normal quit.
                // SAFETY: Forwarding -[NSApplication terminate:] to superclass.
                let _: () = unsafe { msg_send![super(self), terminate: sender] };
                return;
            }
            request_quit();
            if self.isHidden() {
                self.unhide(None);
            }
        }
    }
);

/// Run on the main thread before any clipboard, window or menu can create `NSApp`.
pub(super) fn install() {
    let _main = MainThreadMarker::new().expect("delgui must start on the main thread");
    // SAFETY: The inherited +sharedApplication takes no arguments and returns
    // the process-wide NSApplication. Check the actual class before opening
    // any documents so an earlier singleton cannot silently bypass the guard.
    let app: Retained<NSApplication> = unsafe { msg_send![Application::class(), sharedApplication] };
    assert!(app.downcast_ref::<Application>().is_some(), "NSApp already exists without the Quit guard");
}

pub(super) fn connect(ctx: &egui::Context) {
    CONTEXT.with(|slot| {
        slot.get_or_init(|| ctx.clone());
    });
}

pub(super) fn request_quit() {
    PENDING.set(true);
    CONTEXT.with(|slot| {
        if let Some(ctx) = slot.get() {
            ctx.request_repaint();
        }
    });
}

/// Eframe checks this input after the hook, including on logic-only frames.
/// Coalesce a simultaneous window close and consume each request once.
pub(super) fn deliver_quit(input: &mut egui::RawInput) {
    if input.viewport_id == egui::ViewportId::ROOT && PENDING.replace(false) {
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        if !window.close_requested() {
            window.events.push(egui::ViewportEvent::Close);
        }
    }
}
