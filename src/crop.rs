use eframe::egui;
use serde::{Deserialize, Serialize};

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

    /// Converts to `egui` texture UV coordinates.
    pub fn to_uv(self) -> egui::Rect {
        egui::Rect::from_min_max(
            egui::pos2(self.min_x, self.min_y),
            egui::pos2(self.max_x, self.max_y),
        )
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
}
