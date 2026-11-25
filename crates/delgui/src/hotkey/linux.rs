//! Linux global capture is available only on an X11 desktop.

use eframe::wgpu::rwh::RawDisplayHandle;
use global_hotkey::Error;

#[cfg(target_os = "linux")]
use global_hotkey::{GlobalHotKeyManager, hotkey::HotKey};

#[cfg(target_os = "linux")]
pub(super) fn register(cc: &eframe::CreationContext<'_>, hotkey: HotKey) -> Result<GlobalHotKeyManager, String> {
    use eframe::wgpu::rwh::HasDisplayHandle;

    let display = cc.display_handle().map_err(|e| e.to_string())?;
    // An XWayland window also has an X11 handle, but its grabs cannot cover the
    // native Wayland applications from which the user wants to capture.
    let session_type = std::env::var("XDG_SESSION_TYPE").ok();
    let wayland_socket = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|name| {
        std::env::var_os(name).is_some_and(|value| !value.is_empty())
    });
    require_x11(display.as_raw(), session_type.as_deref(), wayland_socket)?;
    register_x11(hotkey)
}

#[cfg(target_os = "linux")]
fn register_x11(hotkey: HotKey) -> Result<GlobalHotKeyManager, String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| super::describe(&e))?;
    confirm_registration(|| manager.register(hotkey))?;
    Ok(manager)
}

fn require_x11(display: RawDisplayHandle, session_type: Option<&str>, wayland_socket: bool) -> Result<(), String> {
    let wayland_session = match session_type {
        Some("wayland") => true,
        Some("x11") => false,
        _ => wayland_socket,
    };
    if wayland_session || matches!(display, RawDisplayHandle::Wayland(_)) {
        return Err("Wayland session detected, X11 desktop required".into());
    }
    match display {
        RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_) => Ok(()),
        _ => Err("global capture requires an X11 display".into()),
    }
}

fn confirm_registration(mut register: impl FnMut() -> global_hotkey::Result<()>) -> Result<(), String> {
    register().map_err(|e| super::describe(&e))?;
    // global-hotkey 0.10 returns Ok if its X11 worker never connected. A live
    // worker acknowledges our existing grab with AlreadyRegistered on retry.
    // A collision on the first attempt still reaches the caller as an error.
    match register() {
        Err(Error::AlreadyRegistered(_)) => Ok(()),
        Err(e) => Err(super::describe(&e)),
        Ok(()) => Err("the X11 hotkey service did not confirm registration".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::wgpu::rwh::{WaylandDisplayHandle, XcbDisplayHandle, XlibDisplayHandle};
    use global_hotkey::hotkey::{Code, HotKey};
    use std::ptr::NonNull;

    #[test]
    fn only_native_x11_supports_desktop_wide_capture() {
        for handle in [XlibDisplayHandle::new(None, 0).into(), XcbDisplayHandle::new(None, 0).into()] {
            assert!(require_x11(handle, None, false).is_ok());
            assert!(require_x11(handle, Some("x11"), true).is_ok());
            assert!(require_x11(handle, Some("wayland"), false).is_err());
            assert!(require_x11(handle, None, true).is_err());
        }
        let wayland = WaylandDisplayHandle::new(NonNull::dangling()).into();
        assert!(require_x11(wayland, Some("x11"), false).is_err());
    }

    #[test]
    fn registration_requires_a_reply_from_the_worker_that_owns_the_grab() {
        let chord = HotKey::new(None, Code::KeyD);
        let collision = || Err(Error::AlreadyRegistered(chord));
        let mut replies = [Ok(()), collision()].into_iter();
        assert!(confirm_registration(|| replies.next().unwrap()).is_ok());
        assert_eq!(confirm_registration(collision), Err(super::super::describe(&Error::AlreadyRegistered(chord))));
        assert!(confirm_registration(|| Ok(())).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run under xvfb-run -a on a private display"]
    fn x11_shortcut_can_have_only_one_owner() {
        use global_hotkey::hotkey::Modifiers;
        let chord = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyD);
        let _owner = register_x11(chord).expect("first manager should own the shortcut");
        assert_eq!(register_x11(chord).err(), Some(super::super::describe(&Error::AlreadyRegistered(chord))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run with DISPLAY unset"]
    fn disconnected_x11_worker_cannot_confirm_a_shortcut() {
        assert!(std::env::var_os("DISPLAY").is_none());
        assert!(register_x11(HotKey::new(None, Code::KeyD)).is_err());
    }
}
