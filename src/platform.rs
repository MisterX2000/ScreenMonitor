use winit::window::Window;

#[cfg(target_os = "macos")]
pub fn set_macos_window_opacity(window: &Window, opacity: f32) -> bool {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
    {
        let ns_view_ptr = appkit.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        if !ns_view_ptr.is_null() {
            // SAFETY: Called on the AppKit main thread while `window` owns this NSView.
            let ns_window = unsafe { ns_view_ptr.as_ref() }.and_then(|v| v.window());
            if let Some(ns_win) = ns_window {
                ns_win.setAlphaValue(opacity.clamp(0.0, 1.0) as f64);
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "macos")]
pub fn macos_window_number(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
    {
        let ns_view_ptr = appkit.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        if !ns_view_ptr.is_null() {
            // SAFETY: Called on the AppKit main thread while `window` owns this NSView.
            if let Some(ns_win) = unsafe { ns_view_ptr.as_ref() }.and_then(|v| v.window()) {
                return ns_win.windowNumber();
            }
        }
    }
    0
}

#[cfg(target_os = "macos")]
pub fn macos_enrich_monitors(monitors: &mut [crate::state::MonitorInfo]) {
    use objc2::rc::Retained;
    use objc2_app_kit::NSScreen;
    use objc2_foundation::{MainThreadMarker, NSNumber, NSString};

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let screens = NSScreen::screens(mtm);
    let key = NSString::from_str("NSScreenNumber");
    for i in 0..screens.count() {
        let screen = screens.objectAtIndex(i);
        let desc = screen.deviceDescription();
        let Some(val) = desc.objectForKey(&key) else {
            continue;
        };
        let Ok(num) = Retained::downcast::<NSNumber>(val) else {
            continue;
        };
        let display_id = num.unsignedIntValue();
        let localized = screen.localizedName().to_string();
        if !localized.is_empty() {
            for mon in monitors.iter_mut() {
                if mon.id == display_id {
                    mon.name = localized.clone();
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn macos_enrich_monitors(_monitors: &mut [crate::state::MonitorInfo]) {}

#[cfg(target_os = "windows")]
fn win32_hwnd(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return None;
    };
    let hwnd = windows::Win32::Foundation::HWND(win32.hwnd.get() as *mut _);
    if hwnd.is_invalid() { None } else { Some(hwnd) }
}

#[cfg(target_os = "windows")]
pub fn set_windows_window_opacity(
    window: &Window,
    opacity: f32,
    click_through: bool,
    force: bool,
) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };

    let Some(hwnd) = win32_hwnd(window) else {
        return false;
    };
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    // SAFETY: Runs on the winit UI thread while `window` keeps `hwnd` alive.
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let has_layered = (ex_style & WS_EX_LAYERED.0 as isize) != 0;
        let has_transparent = (ex_style & WS_EX_TRANSPARENT.0 as isize) != 0;

        if alpha < 255 || click_through {
            let mut next = ex_style | WS_EX_LAYERED.0 as isize;
            if click_through {
                next |= WS_EX_TRANSPARENT.0 as isize;
            } else {
                next &= !(WS_EX_TRANSPARENT.0 as isize);
            }
            if next != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            }
            SetLayeredWindowAttributes(hwnd, Default::default(), alpha, LWA_ALPHA).is_ok()
        } else {
            if !force && !has_layered && !has_transparent {
                return true;
            }
            let mut next = ex_style & !(WS_EX_TRANSPARENT.0 as isize);
            if has_layered {
                let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA);
                next &= !(WS_EX_LAYERED.0 as isize);
            }
            if next != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            }
            true
        }
    }
}

#[cfg(target_os = "windows")]
pub fn set_windows_exclude_from_capture(window: &Window, exclude: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    if let Some(hwnd) = win32_hwnd(window) {
        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        // SAFETY: Runs on the UI thread while `window` keeps `hwnd` alive.
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, affinity);
        }
    }
}

#[cfg(target_os = "windows")]
pub fn set_windows_dark_titlebar(window: &Window, dark: bool) {
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    if let Some(hwnd) = win32_hwnd(window) {
        let enabled: i32 = if dark { 1 } else { 0 };
        // SAFETY: Sets immersive dark title bar attribute on Win10 20H1+ / Win11.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&enabled as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub fn apply_window_opacity(window: &Window, opacity: f32, _click_through: bool, _force: bool) {
    set_macos_window_opacity(window, opacity);
}

#[cfg(target_os = "windows")]
pub fn apply_window_opacity(window: &Window, opacity: f32, click_through: bool, force: bool) {
    set_windows_window_opacity(window, opacity, click_through, force);
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn apply_window_opacity(_window: &Window, _opacity: f32, _click_through: bool, _force: bool) {}

#[cfg(not(target_os = "windows"))]
pub fn set_windows_exclude_from_capture(_window: &Window, _exclude: bool) {}

#[cfg(not(target_os = "windows"))]
pub fn set_windows_dark_titlebar(_window: &Window, _dark: bool) {}

pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;
        use windows::core::{PCWSTR, w};
        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: Opens a static HTTPS URL in the user's default browser.
        unsafe {
            ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOW);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}
