//! Where the pointer is while files are dragged over the window on macOS.
//!
//! winit hands over the files of a drag without a position, and `AppKit` sends the
//! window no pointer events until the drag has ended. So the window is asked.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindow};

/// Result of querying `AppKit` for the pointer during a drag.
pub(super) enum Found {
    At(egui::Pos2),
    Outside,
    Unknown,
}

/// The pointer, in points from the top left corner of the window's contents.
/// Returns [`Found::Outside`] when a visible window exists and the pointer is
/// outside its content view (for example over the title bar), or
/// [`Found::Unknown`] if no visible main window can be queried.
pub(super) fn in_window() -> Found {
    let Some(main) = MainThreadMarker::new() else {
        return Found::Unknown;
    };
    let app = NSApplication::sharedApplication(main);
    let mut saw_window = false;
    for window in app.windows().iter().filter(|window| window.isVisible() && window.canBecomeMainWindow()) {
        saw_window = true;
        if let Some(pos) = locate(&window) {
            return Found::At(pos);
        }
    }
    if saw_window { Found::Outside } else { Found::Unknown }
}

fn locate(window: &NSWindow) -> Option<egui::Pos2> {
    let view = window.contentView()?;
    let at = view.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
    let size = view.bounds().size;
    // winit's view counts from the top like egui, which is not how AppKit begins.
    let y = if view.isFlipped() { at.y } else { size.height - at.y };
    let inside = (0.0..size.width).contains(&at.x) && (0.0..size.height).contains(&y);
    inside.then(|| egui::pos2(at.x as f32, y as f32))
}
