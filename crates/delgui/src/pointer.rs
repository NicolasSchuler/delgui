//! Where the pointer is while files are dragged over the window on macOS.
//!
//! winit hands over the files of a drag without a position, and `AppKit` sends the
//! window no pointer events until the drag has ended. So the window is asked.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindow};

/// The pointer, in points from the top left corner of the window's contents.
/// `None` if it is somewhere else.
pub(super) fn in_window() -> Option<egui::Pos2> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    app.windows().iter().filter(|window| window.isVisible() && window.canBecomeMainWindow()).find_map(|window| locate(&window))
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
