use crate::capture::{CapturedFrame, avg4_rgb, box_sample_pair};
use crate::crop::UvRect;
use crate::state::{Rect, Rgba};

pub fn pack_rgb(c: Rgba) -> u32 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32)
}

#[inline]
pub fn blend_pixel(dst: &mut u32, r: u8, g: u8, b: u8, alpha: u32) {
    if alpha == 0 {
        return;
    }
    if alpha >= 255 {
        *dst = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        return;
    }
    let inv = 255 - alpha;
    let dr = (*dst >> 16) & 0xFF;
    let dg = (*dst >> 8) & 0xFF;
    let db = *dst & 0xFF;
    let nr = (r as u32 * alpha + dr * inv) / 255;
    let ng = (g as u32 * alpha + dg * inv) / 255;
    let nb = (b as u32 * alpha + db * inv) / 255;
    *dst = (nr << 16) | (ng << 8) | nb;
}

fn dist_point_to_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return ((px - x0).powi(2) + (py - y0).powi(2)).sqrt();
    }
    let t = (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0);
    let cx = x0 + t * dx;
    let cy = y0 + t * dy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Draws a crisp anti-aliased vector checkmark (`✓`) without relying on font glyph availability.
#[allow(clippy::too_many_arguments)]
pub fn draw_checkmark(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    x: f32,
    cy: f32,
    size: f32,
    s: f32,
    color: Rgba,
) {
    let x0 = x + size * 0.12;
    let y0 = cy + size * 0.04;
    let x1 = x + size * 0.40;
    let y1 = cy + size * 0.34;
    let x2 = x + size * 0.90;
    let y2 = cy - size * 0.30;
    let half_thick = (0.72 * s).max(0.65);

    let min_x = (x0.min(x1).min(x2) - half_thick - 1.5).floor().max(0.0) as usize;
    let max_x = (x0.max(x1).max(x2) + half_thick + 1.5)
        .ceil()
        .clamp(0.0, bw as f32) as usize;
    let min_y = (y0.min(y1).min(y2) - half_thick - 1.5).floor().max(0.0) as usize;
    let max_y = (y0.max(y1).max(y2) + half_thick + 1.5)
        .ceil()
        .clamp(0.0, bh as f32) as usize;

    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        let row = py * bw;
        for px in min_x..max_x {
            let fx = px as f32 + 0.5;
            let d1 = dist_point_to_segment(fx, fy, x0, y0, x1, y1);
            let d2 = dist_point_to_segment(fx, fy, x1, y1, x2, y2);
            let d = d1.min(d2);
            let cov = (half_thick + 0.7 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (cov * color.a as f32).round() as u32;
                blend_pixel(&mut buf[row + px], color.r, color.g, color.b, a);
            }
        }
    }
}

/// Draws a crisp filled right-pointing submenu triangle (`▸`) aligned to `right_x`.
pub fn draw_submenu_arrow(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    right_x: f32,
    cy: f32,
    size: f32,
    color: Rgba,
) {
    let tip_x = right_x;
    let base_x = right_x - size * 0.55;
    let half_h = size * 0.45;
    let min_x = (base_x - 1.0).floor().max(0.0) as usize;
    let max_x = (tip_x + 1.0).ceil().clamp(0.0, bw as f32) as usize;
    let min_y = (cy - half_h - 1.0).floor().max(0.0) as usize;
    let max_y = (cy + half_h + 1.0).ceil().clamp(0.0, bh as f32) as usize;
    let span_x = (tip_x - base_x).max(1.0);

    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        let dy = (fy - cy).abs();
        if dy > half_h + 0.6 {
            continue;
        }
        let max_fx = tip_x - (dy / half_h) * span_x;
        let row = py * bw;
        for px in min_x..max_x {
            let fx = px as f32 + 0.5;
            if fx < base_x - 0.5 || fx > max_fx + 0.5 {
                continue;
            }
            let left_cov = (fx - (base_x - 0.5)).clamp(0.0, 1.0);
            let right_cov = ((max_fx + 0.5) - fx).clamp(0.0, 1.0);
            let cov = left_cov.min(right_cov);
            if cov > 0.0 {
                let a = (cov * color.a as f32).round() as u32;
                blend_pixel(&mut buf[row + px], color.r, color.g, color.b, a);
            }
        }
    }
}

pub fn fill_rect_alpha(buf: &mut [u32], bw: usize, bh: usize, rect: Rect, color: Rgba) {
    let x0 = rect.x.round().max(0.0) as usize;
    let y0 = rect.y.round().max(0.0) as usize;
    let x1 = rect.right().round().clamp(0.0, bw as f32) as usize;
    let y1 = rect.bottom().round().clamp(0.0, bh as f32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if color.a == 255 {
        let px = pack_rgb(color);
        for y in y0..y1 {
            buf[y * bw + x0..y * bw + x1].fill(px);
        }
    } else {
        for y in y0..y1 {
            let row = &mut buf[y * bw + x0..y * bw + x1];
            for p in row {
                blend_pixel(p, color.r, color.g, color.b, color.a as u32);
            }
        }
    }
}

pub fn fill_rounded_rect(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    rect: Rect,
    radius: f32,
    color: Rgba,
) {
    let x0 = rect.x.floor().max(0.0) as usize;
    let y0 = rect.y.floor().max(0.0) as usize;
    let x1 = rect.right().ceil().clamp(0.0, bw as f32) as usize;
    let y1 = rect.bottom().ceil().clamp(0.0, bh as f32) as usize;
    let r = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
    let r2 = r * r;
    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        let dy = if fy < rect.y + r {
            (rect.y + r) - fy
        } else if fy > rect.bottom() - r {
            fy - (rect.bottom() - r)
        } else {
            0.0
        };
        let row_off = y * bw;
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let dx = if fx < rect.x + r {
                (rect.x + r) - fx
            } else if fx > rect.right() - r {
                fx - (rect.right() - r)
            } else {
                0.0
            };
            if dx * dx + dy * dy <= r2 {
                blend_pixel(
                    &mut buf[row_off + x],
                    color.r,
                    color.g,
                    color.b,
                    color.a as u32,
                );
            }
        }
    }
}

pub fn stroke_rect(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    rect: Rect,
    thickness: usize,
    color: Rgba,
) {
    let t = thickness.max(1) as f32;
    fill_rect_alpha(buf, bw, bh, Rect::new(rect.x, rect.y, rect.w, t), color);
    fill_rect_alpha(
        buf,
        bw,
        bh,
        Rect::new(rect.x, rect.bottom() - t, rect.w, t),
        color,
    );
    fill_rect_alpha(buf, bw, bh, Rect::new(rect.x, rect.y, t, rect.h), color);
    fill_rect_alpha(
        buf,
        bw,
        bh,
        Rect::new(rect.right() - t, rect.y, t, rect.h),
        color,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn blit_frame_cropped(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    frame: &CapturedFrame,
    dst: Rect,
    uv: UvRect,
    x_map_a: &mut Vec<usize>,
    x_map_b: &mut Vec<usize>,
) -> (usize, usize, usize, usize) {
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    if fw == 0 || fh == 0 || frame.pixels.len() < fw * fh {
        return (0, 0, 0, 0);
    }
    let dx0 = dst.x.round().max(0.0) as usize;
    let dy0 = dst.y.round().max(0.0) as usize;
    let dx1 = dst.right().round().clamp(0.0, bw as f32) as usize;
    let dy1 = dst.bottom().round().clamp(0.0, bh as f32) as usize;
    let dw = dx1.saturating_sub(dx0);
    let dh = dy1.saturating_sub(dy0);
    if dw == 0 || dh == 0 {
        return (0, 0, 0, 0);
    }

    let sx0 = ((uv.min_x.clamp(0.0, 1.0) * fw as f32).floor() as usize).min(fw - 1);
    let sy0 = ((uv.min_y.clamp(0.0, 1.0) * fh as f32).floor() as usize).min(fh - 1);
    let sx1 = ((uv.max_x.clamp(0.0, 1.0) * fw as f32).ceil() as usize).clamp(sx0 + 1, fw);
    let sy1 = ((uv.max_y.clamp(0.0, 1.0) * fh as f32).ceil() as usize).clamp(sy0 + 1, fh);
    let sw = sx1 - sx0;
    let sh = sy1 - sy0;

    if dw == sw && dh == sh {
        for row in 0..dh {
            let s_off = (sy0 + row) * fw + sx0;
            let d_off = (dy0 + row) * bw + dx0;
            buf[d_off..d_off + dw].copy_from_slice(&frame.pixels[s_off..s_off + dw]);
        }
        return (dx0, dy0, dx1, dy1);
    }

    if sw > dw || sh > dh {
        x_map_a.clear();
        x_map_b.clear();
        x_map_a.reserve(dw);
        x_map_b.reserve(dw);
        for dx in 0..dw {
            let (xa, xb) = box_sample_pair(dx, sx0, sw, dw);
            x_map_a.push(xa);
            x_map_b.push(xb);
        }
        for row in 0..dh {
            let (sy_a, sy_b) = box_sample_pair(row, sy0, sh, dh);
            let s_row_a = &frame.pixels[sy_a * fw..sy_a * fw + fw];
            let s_row_b = &frame.pixels[sy_b * fw..sy_b * fw + fw];
            let d_row = &mut buf[(dy0 + row) * bw + dx0..(dy0 + row) * bw + dx1];
            for (dx, dst_px) in d_row.iter_mut().enumerate() {
                let sxa = x_map_a[dx];
                let sxb = x_map_b[dx];
                *dst_px = avg4_rgb(s_row_a[sxa], s_row_a[sxb], s_row_b[sxa], s_row_b[sxb]);
            }
        }
        return (dx0, dy0, dx1, dy1);
    }

    // Reuse X lookup table across frames for fast nearest-neighbor upscaling.
    x_map_a.clear();
    x_map_a.reserve(dw);
    for dx in 0..dw {
        x_map_a.push(sx0 + (dx * sw) / dw);
    }
    for row in 0..dh {
        let sy = sy0 + (row * sh) / dh;
        let s_row = &frame.pixels[sy * fw..sy * fw + fw];
        let d_row = &mut buf[(dy0 + row) * bw + dx0..(dy0 + row) * bw + dx1];
        for (dst_px, &sx) in d_row.iter_mut().zip(x_map_a.iter()) {
            *dst_px = s_row[sx];
        }
    }
    (dx0, dy0, dx1, dy1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crop::CropRect;

    #[test]
    fn blit_frame_cropped_stays_in_bounds() {
        let frame = CapturedFrame {
            width: 4,
            height: 4,
            source_size: [4, 4],
            captured_crop: CropRect::full(),
            pixels: vec![0x0011_2233; 16],
            backend: "test",
        };
        let mut buf = vec![0u32; 8 * 8];
        let mut x_a = Vec::new();
        let mut x_b = Vec::new();
        let uv = CropRect::full().uv_within(CropRect::full());
        blit_frame_cropped(
            &mut buf,
            8,
            8,
            &frame,
            Rect::new(-2.0, -2.0, 12.0, 12.0),
            uv,
            &mut x_a,
            &mut x_b,
        );
        assert_eq!(buf[0], 0x0011_2233);
        assert_eq!(buf[63], 0x0011_2233);
    }
}
