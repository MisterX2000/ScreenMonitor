use serde::{Deserialize, Serialize};

/// Normalized UV rectangle inside a texture or frame (`[0.0, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

/// Minimum normalized width/height accepted when selecting a crop region.
pub const MIN_CROP_SPAN: f32 = 0.02;

/// Normalized crop rectangle in `[0.0, 1.0]` monitor coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self::full()
    }
}

impl CropRect {
    pub const fn full() -> Self {
        Self {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 1.0,
        }
    }

    pub fn is_full(&self) -> bool {
        self.min_x <= 0.001 && self.min_y <= 0.001 && self.max_x >= 0.999 && self.max_y >= 0.999
    }

    pub fn width(&self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.max_y - self.min_y).max(0.0)
    }

    /// Sorts coordinates, clamps to `[0.0, 1.0]`, and rejects degenerate selections.
    pub fn sanitized(self) -> Option<Self> {
        if !self.min_x.is_finite()
            || !self.min_y.is_finite()
            || !self.max_x.is_finite()
            || !self.max_y.is_finite()
        {
            return None;
        }

        let min_x = self.min_x.min(self.max_x).clamp(0.0, 1.0);
        let max_x = self.min_x.max(self.max_x).clamp(0.0, 1.0);
        let min_y = self.min_y.min(self.max_y).clamp(0.0, 1.0);
        let max_y = self.min_y.max(self.max_y).clamp(0.0, 1.0);

        if (max_x - min_x) < MIN_CROP_SPAN || (max_y - min_y) < MIN_CROP_SPAN {
            return None;
        }

        Some(Self {
            min_x,
            min_y,
            max_x,
            max_y,
        })
    }

    /// Composes a relative selection rectangle inside `self` into monitor-normalized coordinates.
    pub fn sub_crop(&self, rel: CropRect) -> Option<Self> {
        let rel = rel.sanitized()?;
        let w = self.width();
        let h = self.height();
        let composed = Self {
            min_x: self.min_x + rel.min_x * w,
            min_y: self.min_y + rel.min_y * h,
            max_x: self.min_x + rel.max_x * w,
            max_y: self.min_y + rel.max_y * h,
        };
        composed.sanitized()
    }

    /// Effective pixel dimensions of this crop on a monitor/frame of `(frame_w, frame_h)`.
    pub fn pixel_size(&self, frame_w: u32, frame_h: u32) -> (f32, f32) {
        let w = (frame_w.max(1) as f32) * self.width().max(MIN_CROP_SPAN);
        let h = (frame_h.max(1) as f32) * self.height().max(MIN_CROP_SPAN);
        (w, h)
    }

    /// Effective aspect ratio (`width / height`) for a frame of `(frame_w, frame_h)`.
    pub fn aspect_ratio(&self, frame_w: u32, frame_h: u32) -> f32 {
        let (w, h) = self.pixel_size(frame_w, frame_h);
        w / h.max(1.0)
    }

    /// Maps this normalized crop onto integer pixel coordinates `(x, y, w, h)` within `(full_w, full_h)`.
    #[allow(dead_code)]
    pub fn to_pixel_rect(self, full_w: u32, full_h: u32) -> (i32, i32, u32, u32) {
        let fw = full_w.max(1);
        let fh = full_h.max(1);
        let x = (self.min_x.clamp(0.0, 1.0) * fw as f32).floor() as i32;
        let y = (self.min_y.clamp(0.0, 1.0) * fh as f32).floor() as i32;
        let max_x = (self.max_x.clamp(0.0, 1.0) * fw as f32).ceil() as i32;
        let max_y = (self.max_y.clamp(0.0, 1.0) * fh as f32).ceil() as i32;
        let x = x.clamp(0, fw as i32 - 1);
        let y = y.clamp(0, fh as i32 - 1);
        let w = (max_x - x).max(1).min(fw as i32 - x) as u32;
        let h = (max_y - y).max(1).min(fh as i32 - y) as u32;
        (x, y, w, h)
    }

    /// Computes UV coordinates for `self` inside a texture that covers only `captured`.
    #[allow(dead_code)]
    pub fn uv_within(self, captured: CropRect) -> UvRect {
        let cw = captured.width().max(1e-6);
        let ch = captured.height().max(1e-6);
        let min_x = ((self.min_x - captured.min_x) / cw).clamp(0.0, 1.0);
        let min_y = ((self.min_y - captured.min_y) / ch).clamp(0.0, 1.0);
        let max_x = ((self.max_x - captured.min_x) / cw).clamp(0.0, 1.0);
        let max_y = ((self.max_y - captured.min_y) / ch).clamp(0.0, 1.0);
        UvRect {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_rect_properties() {
        let full = CropRect::full();
        assert!(full.is_full());
        assert_eq!(full.width(), 1.0);
        assert_eq!(full.height(), 1.0);
        assert_eq!(full.sanitized(), Some(full));
    }

    #[test]
    fn sanitized_sorts_and_clamps() {
        let rect = CropRect {
            min_x: 1.4,
            min_y: 0.75,
            max_x: 0.2,
            max_y: -0.3,
        };
        let sanitized = rect.sanitized().expect("valid after sort/clamp");
        assert!((sanitized.min_x - 0.2).abs() < 1e-6);
        assert!((sanitized.max_x - 1.0).abs() < 1e-6);
        assert!((sanitized.min_y - 0.0).abs() < 1e-6);
        assert!((sanitized.max_y - 0.75).abs() < 1e-6);
    }

    #[test]
    fn sanitized_rejects_tiny_or_nan() {
        let tiny = CropRect {
            min_x: 0.5,
            min_y: 0.5,
            max_x: 0.51,
            max_y: 0.9,
        };
        assert!(tiny.sanitized().is_none());

        let nan = CropRect {
            min_x: f32::NAN,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 1.0,
        };
        assert!(nan.sanitized().is_none());
    }

    #[test]
    fn sub_crop_composes_correctly() {
        let outer = CropRect {
            min_x: 0.2,
            min_y: 0.2,
            max_x: 0.7,
            max_y: 0.7,
        };
        let inner = CropRect {
            min_x: 0.5,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 0.5,
        };
        let composed = outer.sub_crop(inner).expect("valid sub-crop");
        assert!((composed.min_x - 0.45).abs() < 1e-6);
        assert!((composed.max_x - 0.70).abs() < 1e-6);
        assert!((composed.min_y - 0.20).abs() < 1e-6);
        assert!((composed.max_y - 0.45).abs() < 1e-6);
    }

    #[test]
    fn aspect_ratio_reflects_crop() {
        let crop = CropRect {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.5,
            max_y: 1.0,
        };
        // 1920x1080 cropped to half width -> 960x1080
        let ratio = crop.aspect_ratio(1920, 1080);
        assert!((ratio - (960.0 / 1080.0)).abs() < 1e-4);
    }

    #[test]
    fn to_pixel_rect_clamps_and_rounds_conservatively() {
        assert_eq!(
            CropRect::full().to_pixel_rect(1920, 1080),
            (0, 0, 1920, 1080)
        );
        let crop = CropRect {
            min_x: 0.25,
            min_y: 0.5,
            max_x: 0.75,
            max_y: 1.0,
        };
        assert_eq!(crop.to_pixel_rect(1920, 1080), (480, 540, 960, 540));

        // Degenerate or out-of-bounds crops stay inside the monitor with size >= 1.
        let edge = CropRect {
            min_x: 1.2,
            min_y: -0.2,
            max_x: 1.5,
            max_y: 0.0,
        };
        assert_eq!(edge.to_pixel_rect(100, 50), (99, 0, 1, 1));
    }

    #[test]
    fn uv_within_maps_sub_and_full_textures() {
        let crop = CropRect {
            min_x: 0.2,
            min_y: 0.4,
            max_x: 0.7,
            max_y: 0.9,
        };
        // When the texture matches the crop exactly, UVs span [0, 1].
        let exact = crop.uv_within(crop);
        assert!((exact.min_x - 0.0).abs() < 1e-5);
        assert!((exact.min_y - 0.0).abs() < 1e-5);
        assert!((exact.max_x - 1.0).abs() < 1e-5);
        assert!((exact.max_y - 1.0).abs() < 1e-5);

        // When the texture covers the full monitor, uv_within matches to_uv().
        let full = crop.uv_within(CropRect::full());
        assert!((full.min_x - 0.2).abs() < 1e-5);
        assert!((full.min_y - 0.4).abs() < 1e-5);
        assert!((full.max_x - 0.7).abs() < 1e-5);
        assert!((full.max_y - 0.9).abs() < 1e-5);
    }
}
