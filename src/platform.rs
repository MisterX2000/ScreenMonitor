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

#[cfg(target_os = "windows")]
pub fn set_windows_window_opacity(
    frame: &eframe::Frame,
    opacity: f32,
    click_through: bool,
    force: bool,
) -> bool {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };

    let Ok(handle) = frame.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return false;
    };
    let hwnd = win32.hwnd.get() as HWND;
    if hwnd.is_null() {
        return false;
    }

    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    // SAFETY: Runs on the winit UI thread while `frame` keeps the HWND alive.
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let has_layered = (ex_style & WS_EX_LAYERED as isize) != 0;
        let has_transparent = (ex_style & WS_EX_TRANSPARENT as isize) != 0;

        if alpha < 255 {
            // winit overwrites GWL_EXSTYLE when toggling decorations/topmost/visibility;
            // re-assert WS_EX_LAYERED whenever it was cleared.
            if !force && has_layered {
                return true;
            }
            if !has_layered {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | WS_EX_LAYERED as isize);
            }
            SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
        } else {
            if !force && !has_layered {
                return true;
            }
            if has_layered {
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                if !click_through && !has_transparent {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !(WS_EX_LAYERED as isize));
                }
            }
            true
        }
    }
}

#[cfg(target_os = "windows")]
pub struct WinGdiCapturer {
    hdc_mem: windows_sys::Win32::Graphics::Gdi::HDC,
    hbitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    old_obj: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

#[cfg(target_os = "windows")]
impl WinGdiCapturer {
    pub fn new() -> Result<Self, String> {
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::{
            COLORONCOLOR, CreateCompatibleDC, SetStretchBltMode,
        };

        // SAFETY: Passing null creates a memory DC compatible with the current screen.
        let hdc_mem = unsafe { CreateCompatibleDC(null_mut()) };
        if hdc_mem.is_null() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        // SAFETY: `hdc_mem` is valid; COLORONCOLOR is ~36% cheaper on CPU than HALFTONE while
        // keeping text readable for live screen previews.
        unsafe {
            SetStretchBltMode(hdc_mem, COLORONCOLOR);
        }
        Ok(Self {
            hdc_mem,
            hbitmap: null_mut(),
            old_obj: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
        })
    }

    fn ensure_surface(&mut self, width: u32, height: u32) -> Result<(), String> {
        use std::mem::{size_of, zeroed};
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
            SelectObject,
        };

        if self.width == width && self.height == height && !self.hbitmap.is_null() {
            return Ok(());
        }

        // Release any previous DIBSection safely before creating the new one.
        if !self.hbitmap.is_null() {
            // SAFETY: Restore previous GDI object before deleting the owned bitmap handle.
            unsafe {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc_mem, self.old_obj);
                    self.old_obj = null_mut();
                }
                DeleteObject(self.hbitmap);
            }
            self.hbitmap = null_mut();
            self.bits = null_mut();
            self.width = 0;
            self.height = 0;
        }

        // SAFETY: BITMAPINFO is a plain C struct; zero-initializing sets unused fields cleanly.
        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height creates a top-down DIB matching egui's top-to-bottom row order.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..bmi.bmiHeader
        };

        let mut raw_bits: *mut core::ffi::c_void = null_mut();
        // SAFETY: `self.hdc_mem` is valid and `bmi` matches the requested dimensions.
        let hbitmap = unsafe {
            CreateDIBSection(
                self.hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut raw_bits,
                null_mut(),
                0,
            )
        };
        if hbitmap.is_null() || raw_bits.is_null() {
            if !hbitmap.is_null() {
                // SAFETY: `hbitmap` is newly created and not selected into any DC.
                unsafe { DeleteObject(hbitmap) };
            }
            return Err("CreateDIBSection failed".to_string());
        }

        // SAFETY: Selecting our newly created DIBSection into our private memory DC.
        let old_obj = unsafe { SelectObject(self.hdc_mem, hbitmap) };
        self.hbitmap = hbitmap;
        self.old_obj = old_obj;
        self.bits = raw_bits.cast::<u8>();
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Captures the desktop region `(src_x, src_y, src_w, src_h)` into the persistent top-down
    /// 32-bit BGRA DIBSection sized `(dst_w, dst_h)` and returns a borrowed slice to its pixels.
    pub fn capture_region(
        &mut self,
        src_x: i32,
        src_y: i32,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> Result<&[u8], String> {
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::{
            BitBlt, GdiFlush, GetDC, HDC, ReleaseDC, SRCCOPY, StretchBlt,
        };

        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        let dst_w = dst_w.max(1).min(src_w);
        let dst_h = dst_h.max(1).min(src_h);
        self.ensure_surface(dst_w, dst_h)?;

        struct ScreenDc(HDC);
        impl Drop for ScreenDc {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    // SAFETY: `self.0` was returned by `GetDC(null_mut())`.
                    unsafe { ReleaseDC(null_mut(), self.0) };
                }
            }
        }

        // SAFETY: Passing null acquires the virtual desktop screen DC.
        let screen_dc = ScreenDc(unsafe { GetDC(null_mut()) });
        if screen_dc.0.is_null() {
            return Err("GetDC failed".to_string());
        }

        // SAFETY: Both DCs are valid and destination matches the selected DIBSection size.
        let ok = unsafe {
            if dst_w == src_w && dst_h == src_h {
                BitBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    screen_dc.0,
                    src_x,
                    src_y,
                    SRCCOPY,
                ) != 0
            } else {
                StretchBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    screen_dc.0,
                    src_x,
                    src_y,
                    src_w as i32,
                    src_h as i32,
                    SRCCOPY,
                ) != 0
            }
        };
        if !ok {
            return Err("GDI screen blit failed".to_string());
        }

        // SAFETY: Flush GDI batch so DIBSection backing memory contains the completed frame.
        unsafe { GdiFlush() };

        let len = (dst_w as usize)
            .checked_mul(dst_h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "capture dimensions overflow".to_string())?;
        // SAFETY: `self.bits` points to a valid `dst_w * dst_h * 4` byte DIBSection buffer
        // owned by `self` and not mutated while the returned slice is borrowed.
        Ok(unsafe { std::slice::from_raw_parts(self.bits, len) })
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinGdiCapturer {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject};
        // SAFETY: Restore previous object before deleting bitmap and memory DC.
        unsafe {
            if !self.hbitmap.is_null() {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc_mem, self.old_obj);
                }
                DeleteObject(self.hbitmap);
            }
            if !self.hdc_mem.is_null() {
                DeleteDC(self.hdc_mem);
            }
        }
    }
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
