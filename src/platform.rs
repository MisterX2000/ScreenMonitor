use eframe::egui::{self, CursorIcon, Pos2, Rect};

pub const RESIZE_BORDER: f32 = 6.0;

#[cfg(target_os = "macos")]
pub fn set_macos_window_opacity(frame: &eframe::Frame, opacity: f32) -> bool {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    if let Ok(handle) = frame.window_handle()
        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
    {
        let ns_view_ptr = appkit.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        if !ns_view_ptr.is_null() {
            // SAFETY: Runs on the AppKit main thread while the winit window owns this NSView.
            let ns_window = unsafe { ns_view_ptr.as_ref() }.and_then(|v| v.window());
            if let Some(window) = ns_window {
                window.setAlphaValue(opacity as f64);
                return true;
            }
        }
    }
    false
}

pub fn handle_borderless_resize(ctx: &egui::Context, pos: Pos2, viewport: Rect) -> bool {
    let left = (pos.x - viewport.min.x) < RESIZE_BORDER;
    let right = (viewport.max.x - pos.x) < RESIZE_BORDER;
    let top = (pos.y - viewport.min.y) < RESIZE_BORDER;
    let bottom = (viewport.max.y - pos.y) < RESIZE_BORDER;

    let dir = match (left, right, top, bottom) {
        (true, _, true, _) => Some((
            egui::ResizeDirection::NorthWest,
            CursorIcon::ResizeNorthWest,
        )),
        (_, true, true, _) => Some((
            egui::ResizeDirection::NorthEast,
            CursorIcon::ResizeNorthEast,
        )),
        (true, _, _, true) => Some((
            egui::ResizeDirection::SouthWest,
            CursorIcon::ResizeSouthWest,
        )),
        (_, true, _, true) => Some((
            egui::ResizeDirection::SouthEast,
            CursorIcon::ResizeSouthEast,
        )),
        (true, _, _, _) => Some((egui::ResizeDirection::West, CursorIcon::ResizeWest)),
        (_, true, _, _) => Some((egui::ResizeDirection::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((egui::ResizeDirection::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((egui::ResizeDirection::South, CursorIcon::ResizeSouth)),
        _ => None,
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
        }
        return true;
    }
    false
}
