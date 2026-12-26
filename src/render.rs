use std::ffi::c_void;

/// Premultiplied BGRA pixel buffer (top-down row order).
#[derive(Clone)]
pub struct BgraImage {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA bytes: `[B, G, R, A]` per pixel.
    pub pixels: Vec<u8>,
}

impl BgraImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// Generates a crisp procedural fallback icon (rounded tile) so missing targets stay recognizable.
    pub fn fallback_icon(size: u32, seed: u32) -> Self {
        let mut img = Self::new(size, size);
        let r_base = 80u32.wrapping_add(seed.wrapping_mul(53) % 150) as u8;
        let g_base = 110u32.wrapping_add(seed.wrapping_mul(97) % 130) as u8;
        let b_base = 150u32.wrapping_add(seed.wrapping_mul(149) % 100) as u8;

        let s = size as f32;
        let pad = s * 0.08;
        let radius = s * 0.22;
        let min_c = pad + radius;
        let max_c = s - pad - radius;

        for y in 0..size {
            for x in 0..size {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let cx = fx.clamp(min_c, max_c);
                let cy = fy.clamp(min_c, max_c);
                let dist = ((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy)).sqrt();
                let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let grad = 1.0 - (fy / s) * 0.25;
                    let a = (cov * 255.0).round() as u8;
                    let b = ((b_base as f32 * grad) * cov).round().min(255.0) as u8;
                    let g = ((g_base as f32 * grad) * cov).round().min(255.0) as u8;
                    let r = ((r_base as f32 * grad) * cov).round().min(255.0) as u8;
                    let idx = ((y * size + x) * 4) as usize;
                    img.pixels[idx] = b;
                    img.pixels[idx + 1] = g;
                    img.pixels[idx + 2] = r;
                    img.pixels[idx + 3] = a;
                }
            }
        }
        img
    }

    /// Generates a crisp overflow chevron icon ("...") for pins beyond the available span.
    pub fn overflow_icon(size: u32) -> Self {
        let mut img = Self::new(size, size);
        let r = (size as f32 * 0.11).max(2.0);
        let cy = size as f32 * 0.5;
        let centers = [size as f32 * 0.25, size as f32 * 0.5, size as f32 * 0.75];

        for y in 0..size {
            for x in 0..size {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let mut cov = 0.0f32;
                for &cx in &centers {
                    let dist = ((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy)).sqrt();
                    cov = cov.max((r + 0.5 - dist).clamp(0.0, 1.0));
                }
                if cov > 0.0 {
                    let a = (cov * 235.0).round() as u8;
                    let idx = ((y * size + x) * 4) as usize;
                    img.pixels[idx] = a;
                    img.pixels[idx + 1] = a;
                    img.pixels[idx + 2] = a;
                    img.pixels[idx + 3] = a;
                }
            }
        }
        img
    }

    /// Generates a soft cached drop shadow matching the icon size.
    pub fn soft_shadow(icon_size: u32, pad: u32) -> Self {
        let w = icon_size + pad * 2;
        let h = icon_size + pad * 2;
        let mut img = Self::new(w, h);
        let cx = (w as f32) * 0.5;
        let cy = (h as f32) * 0.5 + (pad as f32) * 0.22;
        let rx = (icon_size as f32) * 0.44;
        let ry = (icon_size as f32) * 0.42;

        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32 + 0.5 - cx) / rx;
                let dy = (y as f32 + 0.5 - cy) / ry;
                let d2 = dx * dx + dy * dy;
                // Smooth radial falloff that keeps edges strictly zero (no dark box).
                let alpha = (-d2 * 1.9).exp() * 0.42;
                let a = if d2 > 2.2 {
                    0u8
                } else {
                    (alpha * 255.0).round().clamp(0.0, 255.0) as u8
                };
                if a > 0 {
                    let idx = ((y * w + x) * 4) as usize;
                    // Pure black premultiplied shadow: B=G=R=0, A=a.
                    img.pixels[idx + 3] = a;
                }
            }
        }
        img
    }

    /// Alpha-blends `src` (premultiplied BGRA) onto `self` at `(dst_x, dst_y)`.
    pub fn blit_over(&mut self, src: &BgraImage, dst_x: i32, dst_y: i32) {
        let dw = self.width as i32;
        let dh = self.height as i32;
        let sw = src.width as i32;
        let sh = src.height as i32;

        for sy in 0..sh {
            let dy = dst_y + sy;
            if dy < 0 || dy >= dh {
                continue;
            }
            for sx in 0..sw {
                let dx = dst_x + sx;
                if dx < 0 || dx >= dw {
                    continue;
                }
                let si = ((sy * sw + sx) * 4) as usize;
                let sa = src.pixels[si + 3] as u32;
                if sa == 0 {
                    continue;
                }
                let di = ((dy * dw + dx) * 4) as usize;
                if sa == 255 {
                    self.pixels[di..di + 4].copy_from_slice(&src.pixels[si..si + 4]);
                } else {
                    let inv = 255 - sa;
                    for c in 0..4 {
                        let s_val = src.pixels[si + c] as u32;
                        let d_val = self.pixels[di + c] as u32;
                        self.pixels[di + c] = (s_val + (d_val * inv + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }

    /// Bilinearly resamples `self` (premultiplied BGRA) into `(new_w, new_h)`.
    pub fn resize_bilinear(&self, new_w: u32, new_h: u32) -> Self {
        if self.width == new_w && self.height == new_h {
            return self.clone();
        }
        let mut out = Self::new(new_w, new_h);
        if self.width == 0 || self.height == 0 || new_w == 0 || new_h == 0 {
            return out;
        }
        let x_ratio = self.width as f32 / new_w as f32;
        let y_ratio = self.height as f32 / new_h as f32;
        let max_x = (self.width - 1) as f32;
        let max_y = (self.height - 1) as f32;

        for y in 0..new_h {
            let fy = ((y as f32 + 0.5) * y_ratio - 0.5).clamp(0.0, max_y);
            let y0 = fy.floor() as u32;
            let y1 = (y0 + 1).min(self.height - 1);
            let wy = fy - y0 as f32;

            for x in 0..new_w {
                let fx = ((x as f32 + 0.5) * x_ratio - 0.5).clamp(0.0, max_x);
                let x0 = fx.floor() as u32;
                let x1 = (x0 + 1).min(self.width - 1);
                let wx = fx - x0 as f32;

                let i00 = ((y0 * self.width + x0) * 4) as usize;
                let i10 = ((y0 * self.width + x1) * 4) as usize;
                let i01 = ((y1 * self.width + x0) * 4) as usize;
                let i11 = ((y1 * self.width + x1) * 4) as usize;
                let di = ((y * new_w + x) * 4) as usize;

                for c in 0..4 {
                    let top =
                        self.pixels[i00 + c] as f32 * (1.0 - wx) + self.pixels[i10 + c] as f32 * wx;
                    let bot =
                        self.pixels[i01 + c] as f32 * (1.0 - wx) + self.pixels[i11 + c] as f32 * wx;
                    out.pixels[di + c] =
                        (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        out
    }

    /// Copies the buffer into a top-down Win32 DIB memory slice.
    pub unsafe fn copy_to_dib(&self, bits: *mut c_void) {
        let len = self.pixels.len();
        unsafe {
            std::ptr::copy_nonoverlapping(self.pixels.as_ptr(), bits as *mut u8, len);
        }
    }
}

/// Premultiplies straight BGRA pixels in place (required by `UpdateLayeredWindow`).
pub fn premultiply_bgra(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_eliminates_rgb_when_alpha_zero() {
        let mut px = vec![200u8, 150, 100, 0, 255, 255, 255, 128];
        premultiply_bgra(&mut px);
        assert_eq!(&px[0..4], &[0, 0, 0, 0]);
        assert_eq!(&px[4..8], &[128, 128, 128, 128]);
    }

    #[test]
    fn soft_shadow_has_zero_alpha_corners() {
        let s = BgraImage::soft_shadow(48, 14);
        assert_eq!(s.pixels[3], 0, "top-left corner must be transparent");
        let last_a = s.pixels[s.pixels.len() - 1];
        assert_eq!(last_a, 0, "bottom-right corner must be transparent");
    }
}
