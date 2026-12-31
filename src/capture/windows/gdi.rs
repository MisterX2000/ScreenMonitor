use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, COLORONCOLOR, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HDC, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
};

pub(super) struct WinGdiCapturer {
    hdc_mem: HDC,
    hbitmap: HGDIOBJ,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl WinGdiCapturer {
    pub(super) fn new() -> Result<Self, &'static str> {
        let hdc_mem = unsafe { CreateCompatibleDC(None) };
        if hdc_mem.is_invalid() {
            return Err("CreateCompatibleDC failed");
        }
        unsafe { SetStretchBltMode(hdc_mem, COLORONCOLOR) };
        Ok(Self {
            hdc_mem,
            hbitmap: HGDIOBJ::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
        })
    }

    fn ensure_surface(&mut self, w: u32, h: u32) -> Result<(), &'static str> {
        if self.width == w && self.height == h && !self.hbitmap.is_invalid() {
            return Ok(());
        }
        if !self.hbitmap.is_invalid() {
            unsafe {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.hdc_mem, self.old_obj);
                    self.old_obj = HGDIOBJ::default();
                }
                let _ = DeleteObject(self.hbitmap);
            }
            self.hbitmap = HGDIOBJ::default();
            self.bits = std::ptr::null_mut();
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut raw_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = unsafe {
            CreateDIBSection(
                Some(self.hdc_mem),
                &bmi,
                DIB_RGB_COLORS,
                &mut raw_bits,
                None,
                0,
            )
        }
        .map_err(|_| "CreateDIBSection failed")?;
        if raw_bits.is_null() {
            unsafe {
                let _ = DeleteObject(hbm.into());
            }
            return Err("DIBSection bits null");
        }
        let old = unsafe { SelectObject(self.hdc_mem, hbm.into()) };
        self.hbitmap = hbm.into();
        self.old_obj = old;
        self.bits = raw_bits.cast::<u8>();
        self.width = w;
        self.height = h;
        Ok(())
    }

    pub(super) fn capture_bgra(
        &mut self,
        src_x: i32,
        src_y: i32,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> Result<&[u8], &'static str> {
        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        let dst_w = dst_w.max(1).min(src_w);
        let dst_h = dst_h.max(1).min(src_h);
        self.ensure_surface(dst_w, dst_h)?;
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err("GetDC failed");
        }
        let ok = unsafe {
            let r = if dst_w == src_w && dst_h == src_h {
                BitBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    Some(screen_dc),
                    src_x,
                    src_y,
                    SRCCOPY,
                )
                .is_ok()
            } else {
                StretchBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    Some(screen_dc),
                    src_x,
                    src_y,
                    src_w as i32,
                    src_h as i32,
                    SRCCOPY,
                )
                .as_bool()
            };
            let _ = ReleaseDC(None, screen_dc);
            let _ = GdiFlush();
            r
        };
        if !ok {
            return Err("GDI blit failed");
        }
        let len = (dst_w as usize) * (dst_h as usize) * 4;
        // SAFETY: `self.bits` points to the live DIBSection backing buffer of `dst_w * dst_h * 4` bytes.
        Ok(unsafe { std::slice::from_raw_parts(self.bits, len) })
    }
}

impl Drop for WinGdiCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.hbitmap.is_invalid() {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.hdc_mem, self.old_obj);
                }
                let _ = DeleteObject(self.hbitmap);
            }
            if !self.hdc_mem.is_invalid() {
                let _ = DeleteDC(self.hdc_mem);
            }
        }
    }
}
