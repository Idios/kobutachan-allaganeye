//! Pure-Rust image operations matching OpenCV `cv2` outputs (`allaganeye/video/`).

/// OpenCV `BORDER_REFLECT_101` index mapping (`0` when `len <= 1`).
#[inline]
pub fn reflect101(idx: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let max_i = (len - 1) as i128;
    let period = 2 * max_i;
    let m = (idx as i128).rem_euclid(period);
    if m > max_i {
        (period - m) as usize
    } else {
        m as usize
    }
}

/// Convert packed RGB24 bytes to grayscale using OpenCV AVX2 BT.601 fixed-point weights.
///
/// Exact match (`max_diff = 0`) against `cv2.cvtColor(..., COLOR_RGB2GRAY)` and
/// `COLOR_BGR2GRAY` (`(9798*R + 19235*G + 3735*B + 16384) >> 15`).
pub fn cvt_rgb_to_gray_u8(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() / 3);
    for px in rgb.as_chunks::<3>().0 {
        let r = u32::from(px[0]);
        let g = u32::from(px[1]);
        let b = u32::from(px[2]);
        out.push(((9798 * r + 19235 * g + 3735 * b + 16384) >> 15) as u8);
    }
    out
}

/// Convert packed RGB24 bytes to HSV `(S, V)` `u8` planes matching OpenCV's `sdiv_table`.
pub fn cvt_rgb_to_hsv_sv_u8(rgb: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let n = rgb.len() / 3;
    let mut s_out = Vec::with_capacity(n);
    let mut v_out = Vec::with_capacity(n);
    let mut sdiv = [0i32; 256];
    for (v, slot) in sdiv.iter_mut().enumerate().skip(1) {
        *slot = (((255u32 << 12) as f64) / (v as f64)).round() as i32;
    }
    for px in rgb.as_chunks::<3>().0 {
        let r = i32::from(px[0]);
        let g = i32::from(px[1]);
        let b = i32::from(px[2]);
        let v = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let diff = v - mn;
        v_out.push(v as u8);
        let s = if v == 0 {
            0
        } else {
            ((diff * sdiv[v as usize] + (1 << 11)) >> 12).min(255) as u8
        };
        s_out.push(s);
    }
    (s_out, v_out)
}

/// Compute `cv2.Sobel(gray, CV_64F, 1/0, 0/1, ksize=3)` with `BORDER_REFLECT_101`.
///
/// Returns `(sobel_x, sobel_y)`, or empty vectors if `h == 0`, `w == 0`, or `gray` is too short.
pub fn sobel_3x3_f64(gray: &[u8], h: usize, w: usize) -> (Vec<f64>, Vec<f64>) {
    let Some(len) = h.checked_mul(w) else {
        return (Vec::new(), Vec::new());
    };
    if h == 0 || w == 0 || gray.len() < len {
        return (Vec::new(), Vec::new());
    }
    let mut sx = vec![0.0f64; len];
    let mut sy = vec![0.0f64; len];
    for y in 0..h {
        let ym = reflect101(y as isize - 1, h) * w;
        let y0 = y * w;
        let yp = reflect101(y as isize + 1, h) * w;
        for x in 0..w {
            let xm = reflect101(x as isize - 1, w);
            let xp = reflect101(x as isize + 1, w);
            let p00 = f64::from(gray[ym + xm]);
            let p01 = f64::from(gray[ym + x]);
            let p02 = f64::from(gray[ym + xp]);
            let p10 = f64::from(gray[y0 + xm]);
            let p12 = f64::from(gray[y0 + xp]);
            let p20 = f64::from(gray[yp + xm]);
            let p21 = f64::from(gray[yp + x]);
            let p22 = f64::from(gray[yp + xp]);
            sx[y0 + x] = (p02 - p00) + 2.0 * (p12 - p10) + (p22 - p20);
            sy[y0 + x] = (p20 - p00) + 2.0 * (p21 - p01) + (p22 - p02);
        }
    }
    (sx, sy)
}

/// Bounding box and pixel count for one connected component (matches `cv2.connectedComponentsWithStats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentStats {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub area: usize,
}

/// Label 8-connected foreground components (`mask[i] != 0`) in row-major first-pixel order.
///
/// Returns `(labels, stats)` where index `0` is background (`mask[i] == 0`) and indices `1..`
/// are foreground components, matching `cv2.connectedComponentsWithStats(mask, connectivity=8)`.
pub fn connected_components_8(
    mask: &[u8],
    height: usize,
    width: usize,
) -> (Vec<u32>, Vec<ComponentStats>) {
    let Some(len) = height.checked_mul(width) else {
        return (Vec::new(), Vec::new());
    };
    if height == 0 || width == 0 || mask.len() < len {
        return (Vec::new(), Vec::new());
    }
    let mut labels = vec![0u32; len];
    let mut stats = vec![ComponentStats {
        left: 0,
        top: 0,
        width,
        height,
        area: 0,
    }];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let idx = y * width + x;
            if mask[idx] == 0 {
                stats[0].area += 1;
                continue;
            }
            if labels[idx] != 0 {
                continue;
            }
            let lbl = stats.len() as u32;
            labels[idx] = lbl;
            stack.push((x, y));
            let (mut min_x, mut max_x, mut min_y, mut max_y, mut area) = (x, x, y, y, 0usize);
            while let Some((cx, cy)) = stack.pop() {
                area += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);
                let y_lo = cy.saturating_sub(1);
                let y_hi = (cy + 1).min(height - 1);
                let x_lo = cx.saturating_sub(1);
                let x_hi = (cx + 1).min(width - 1);
                for ny in y_lo..=y_hi {
                    let row = ny * width;
                    for nx in x_lo..=x_hi {
                        let nidx = row + nx;
                        if mask[nidx] != 0 && labels[nidx] == 0 {
                            labels[nidx] = lbl;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            stats.push(ComponentStats {
                left: min_x,
                top: min_y,
                width: max_x - min_x + 1,
                height: max_y - min_y + 1,
                area,
            });
        }
    }
    (labels, stats)
}

fn morph_1d_pass(
    src: &[u8],
    height: usize,
    width: usize,
    ksize: usize,
    dilate: bool,
) -> Vec<u8> {
    let Some(len) = height.checked_mul(width) else {
        return Vec::new();
    };
    if height == 0 || width == 0 || src.len() < len {
        return Vec::new();
    }
    if ksize <= 1 {
        return src[..len].to_vec();
    }
    let lo_off = ksize / 2;
    let hi_off = ksize - 1 - lo_off;
    let mut tmp = vec![0u8; len];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let x0 = x.saturating_sub(lo_off);
            let x1 = (x + hi_off).min(width - 1);
            let mut acc = src[row + x0];
            for &v in &src[row + x0 + 1..=row + x1] {
                acc = if dilate { acc.max(v) } else { acc.min(v) };
            }
            tmp[row + x] = acc;
        }
    }
    let mut out = vec![0u8; len];
    for y in 0..height {
        let y0 = y.saturating_sub(lo_off);
        let y1 = (y + hi_off).min(height - 1);
        for x in 0..width {
            let mut acc = tmp[y0 * width + x];
            for ny in (y0 + 1)..=y1 {
                let v = tmp[ny * width + x];
                acc = if dilate { acc.max(v) } else { acc.min(v) };
            }
            out[y * width + x] = acc;
        }
    }
    out
}

/// Rectangular all-ones dilation matching `cv2.dilate(src, np.ones((k, k), uint8))`.
pub fn morph_dilate_rect(src: &[u8], height: usize, width: usize, ksize: usize) -> Vec<u8> {
    morph_1d_pass(src, height, width, ksize, true)
}

/// Rectangular all-ones erosion matching `cv2.erode(src, np.ones((k, k), uint8))`.
pub fn morph_erode_rect(src: &[u8], height: usize, width: usize, ksize: usize) -> Vec<u8> {
    morph_1d_pass(src, height, width, ksize, false)
}

/// Morphological closing (`erode(dilate(src))`) matching `cv2.morphologyEx(src, MORPH_CLOSE, ones)`.
pub fn morph_close_rect(src: &[u8], height: usize, width: usize, ksize: usize) -> Vec<u8> {
    let dilated = morph_dilate_rect(src, height, width, ksize);
    morph_erode_rect(&dilated, height, width, ksize)
}

/// Morphological opening (`dilate(erode(src))`) matching `cv2.morphologyEx(src, MORPH_OPEN, ones)`.
pub fn morph_open_rect(src: &[u8], height: usize, width: usize, ksize: usize) -> Vec<u8> {
    let eroded = morph_erode_rect(src, height, width, ksize);
    morph_dilate_rect(&eroded, height, width, ksize)
}

/// OpenCV-compatible 3x3 L1 Canny edge detector (`cv2.Canny(gray, low, high)`).
pub fn canny_edges_u8(
    gray: &[u8],
    height: usize,
    width: usize,
    low_thresh: f64,
    high_thresh: f64,
) -> Vec<u8> {
    let Some(len) = height.checked_mul(width) else {
        return Vec::new();
    };
    if height == 0 || width == 0 || gray.len() < len {
        return Vec::new();
    }
    let (low_f, high_f) = if low_thresh > high_thresh {
        (high_thresh, low_thresh)
    } else {
        (low_thresh, high_thresh)
    };
    let low = low_f.floor() as i32;
    let high = high_f.floor() as i32;

    let mut dx = vec![0i32; len];
    let mut dy = vec![0i32; len];
    let mut mag = vec![0i32; len];
    for y in 0..height {
        let ym = y.saturating_sub(1) * width;
        let y0 = y * width;
        let yp = (y + 1).min(height - 1) * width;
        for x in 0..width {
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(width - 1);
            let p00 = i32::from(gray[ym + xm]);
            let p01 = i32::from(gray[ym + x]);
            let p02 = i32::from(gray[ym + xp]);
            let p10 = i32::from(gray[y0 + xm]);
            let p12 = i32::from(gray[y0 + xp]);
            let p20 = i32::from(gray[yp + xm]);
            let p21 = i32::from(gray[yp + x]);
            let p22 = i32::from(gray[yp + xp]);
            let gx = (p02 - p00) + 2 * (p12 - p10) + (p22 - p20);
            let gy = (p20 - p00) + 2 * (p21 - p01) + (p22 - p02);
            dx[y0 + x] = gx;
            dy[y0 + x] = gy;
            mag[y0 + x] = gx.abs() + gy.abs();
        }
    }

    const TG22: i64 = 13573; // round(tan(22.5 deg) * (1 << 15))
    let mag_at = |yy: isize, xx: isize| -> i32 {
        if yy < 0 || xx < 0 || (yy as usize) >= height || (xx as usize) >= width {
            0
        } else {
            mag[yy as usize * width + xx as usize]
        }
    };

    // State: 0 = suppressed/below low, 1 = weak candidate, 2 = strong edge.
    let mut state = vec![0u8; len];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for y in 0..height {
        let iy = y as isize;
        for x in 0..width {
            let idx = y * width + x;
            let m = mag[idx];
            if m <= low {
                continue;
            }
            let ix = x as isize;
            let gx = dx[idx];
            let gy = dy[idx];
            let ax = i64::from(gx.abs());
            let ay = i64::from(gy.abs()) << 15;
            let tg22x = ax * TG22;
            let is_max = if ay < tg22x {
                m > mag_at(iy, ix - 1) && m >= mag_at(iy, ix + 1)
            } else if ay > tg22x + (ax << 16) {
                m > mag_at(iy - 1, ix) && m >= mag_at(iy + 1, ix)
            } else {
                let s = if (gx ^ gy) < 0 { -1 } else { 1 };
                m > mag_at(iy - 1, ix - s) && m > mag_at(iy + 1, ix + s)
            };
            if is_max {
                if m > high {
                    state[idx] = 2;
                    stack.push((x, y));
                } else {
                    state[idx] = 1;
                }
            }
        }
    }

    while let Some((cx, cy)) = stack.pop() {
        let y_lo = cy.saturating_sub(1);
        let y_hi = (cy + 1).min(height - 1);
        let x_lo = cx.saturating_sub(1);
        let x_hi = (cx + 1).min(width - 1);
        for ny in y_lo..=y_hi {
            let row = ny * width;
            for nx in x_lo..=x_hi {
                let nidx = row + nx;
                if state[nidx] == 1 {
                    state[nidx] = 2;
                    stack.push((nx, ny));
                }
            }
        }
    }

    state.into_iter().map(|s| if s == 2 { 255 } else { 0 }).collect()
}

/// Separable `ksize x ksize` normalized box blur matching `cv2.blur(src_f32, (k, k))` (`BORDER_REFLECT_101`).
pub fn box_blur_f32(src: &[f32], height: usize, width: usize, ksize: usize) -> Vec<f32> {
    let Some(len) = height.checked_mul(width) else {
        return Vec::new();
    };
    if height == 0 || width == 0 || src.len() < len {
        return Vec::new();
    }
    if ksize <= 1 {
        return src[..len].to_vec();
    }
    let lo = (ksize / 2) as isize;
    let hi = (ksize - 1) as isize - lo;
    let inv_k = 1.0 / (ksize as f64);
    let mut tmp = vec![0.0f64; len];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut sum = 0.0f64;
            for dx in -lo..=hi {
                let sx = reflect101(x as isize + dx, width);
                sum += f64::from(src[row + sx]);
            }
            tmp[row + x] = sum * inv_k;
        }
    }
    let mut out = vec![0.0f32; len];
    for y in 0..height {
        let mut sy_idx = Vec::with_capacity(ksize);
        for dy in -lo..=hi {
            sy_idx.push(reflect101(y as isize + dy, height) * width);
        }
        let dst_row = y * width;
        for x in 0..width {
            let mut sum = 0.0f64;
            for &src_row in &sy_idx {
                sum += tmp[src_row + x];
            }
            out[dst_row + x] = (sum * inv_k) as f32;
        }
    }
    out
}

fn resize_area_f64_core(
    src: &[f64],
    src_h: usize,
    src_w: usize,
    dst_h: usize,
    dst_w: usize,
) -> Vec<f64> {
    let (Some(src_len), Some(dst_len)) = (src_h.checked_mul(src_w), dst_h.checked_mul(dst_w))
    else {
        return Vec::new();
    };
    if src_h == 0 || src_w == 0 || dst_h == 0 || dst_w == 0 || src.len() < src_len {
        return Vec::new();
    }
    if src_h == dst_h && src_w == dst_w {
        return src[..src_len].to_vec();
    }
    let scale_x = (src_w as f64) / (dst_w as f64);
    let scale_y = (src_h as f64) / (dst_h as f64);
    let mut out = vec![0.0f64; dst_len];
    if scale_x >= 1.0 && scale_y >= 1.0 {
        let Some(horiz_len) = src_h.checked_mul(dst_w) else {
            return Vec::new();
        };
        // Exact OpenCV INTER_AREA downscale (separable horizontal then vertical area integration).
        let mut horiz = vec![0.0f64; horiz_len];
        let inv_sx = 1.0 / scale_x;
        let inv_sy = 1.0 / scale_y;
        for dx in 0..dst_w {
            let fx0 = (dx as f64) * scale_x;
            let fx1 = ((dx + 1) as f64) * scale_x;
            let sx0 = fx0.floor() as usize;
            let sx1 = (fx1.ceil() as usize).min(src_w);
            for sy in 0..src_h {
                let row = sy * src_w;
                let mut acc = 0.0f64;
                for sx in sx0..sx1 {
                    let wx = fx1.min((sx + 1) as f64) - fx0.max(sx as f64);
                    acc += src[row + sx] * wx;
                }
                horiz[sy * dst_w + dx] = acc * inv_sx;
            }
        }
        for dy in 0..dst_h {
            let fy0 = (dy as f64) * scale_y;
            let fy1 = ((dy + 1) as f64) * scale_y;
            let sy0 = fy0.floor() as usize;
            let sy1 = (fy1.ceil() as usize).min(src_h);
            let dst_row = dy * dst_w;
            for sy in sy0..sy1 {
                let wy = (fy1.min((sy + 1) as f64) - fy0.max(sy as f64)) * inv_sy;
                let src_row = &horiz[sy * dst_w..(sy + 1) * dst_w];
                let dst_slice = &mut out[dst_row..dst_row + dst_w];
                for (d, &s) in dst_slice.iter_mut().zip(src_row) {
                    *d += s * wy;
                }
            }
        }
    } else {
        // OpenCV INTER_AREA upscale (inverse-scale bilinear interpolation).
        let inv_sx = (dst_w as f64) / (src_w as f64);
        let inv_sy = (dst_h as f64) / (src_h as f64);
        for dy in 0..dst_h {
            let sy = ((dy as f64) * scale_y).floor() as usize;
            let raw_fy = ((dy + 1) as f64) - ((sy + 1) as f64) * inv_sy;
            let fy = if raw_fy <= 0.0 {
                0.0
            } else {
                raw_fy - raw_fy.floor()
            };
            let sy0 = sy.min(src_h - 1);
            let sy1 = (sy + 1).min(src_h - 1);
            let row0 = sy0 * src_w;
            let row1 = sy1 * src_w;
            let dst_row = dy * dst_w;
            for dx in 0..dst_w {
                let sx = ((dx as f64) * scale_x).floor() as usize;
                let raw_fx = ((dx + 1) as f64) - ((sx + 1) as f64) * inv_sx;
                let fx = if raw_fx <= 0.0 {
                    0.0
                } else {
                    raw_fx - raw_fx.floor()
                };
                let sx0 = sx.min(src_w - 1);
                let sx1 = (sx + 1).min(src_w - 1);
                let v0 = src[row0 + sx0] * (1.0 - fx) + src[row0 + sx1] * fx;
                let v1 = src[row1 + sx0] * (1.0 - fx) + src[row1 + sx1] * fx;
                out[dst_row + dx] = v0 * (1.0 - fy) + v1 * fy;
            }
        }
    }
    out
}

/// Resize an 8-bit grayscale image matching `cv2.resize(..., interpolation=cv2.INTER_AREA)`.
pub fn resize_area_u8(
    src: &[u8],
    src_h: usize,
    src_w: usize,
    dst_h: usize,
    dst_w: usize,
) -> Vec<u8> {
    let src_f: Vec<f64> = src.iter().map(|&b| f64::from(b)).collect();
    resize_area_f64_core(&src_f, src_h, src_w, dst_h, dst_w)
        .into_iter()
        .map(|v| v.round_ties_even().clamp(0.0, 255.0) as u8)
        .collect()
}

/// Resize an `f32` grayscale image matching `cv2.resize(..., interpolation=cv2.INTER_AREA)`.
pub fn resize_area_f32(
    src: &[f32],
    src_h: usize,
    src_w: usize,
    dst_h: usize,
    dst_w: usize,
) -> Vec<f32> {
    let src_f: Vec<f64> = src.iter().map(|&v| f64::from(v)).collect();
    resize_area_f64_core(&src_f, src_h, src_w, dst_h, dst_w)
        .into_iter()
        .map(|v| v as f32)
        .collect()
}

/// In-place radix-2 Cooley-Tukey 1D FFT (`inverse = true` computes unscaled IFFT divided by `n`).
pub(crate) fn fft_1d(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = sign * std::f64::consts::TAU / (len as f64);
        let (w_im_step, w_re_step) = angle.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f64, 0.0f64);
            for k in 0..half {
                let u_r = re[start + k];
                let u_i = im[start + k];
                let v_r = re[start + k + half] * wr - im[start + k + half] * wi;
                let v_i = re[start + k + half] * wi + im[start + k + half] * wr;
                re[start + k] = u_r + v_r;
                im[start + k] = u_i + v_i;
                re[start + k + half] = u_r - v_r;
                im[start + k + half] = u_i - v_i;
                let next_wr = wr * w_re_step - wi * w_im_step;
                wi = wr * w_im_step + wi * w_re_step;
                wr = next_wr;
            }
        }
        len <<= 1;
    }
    if inverse {
        let inv_n = 1.0 / (n as f64);
        for (r, i) in re.iter_mut().zip(im.iter_mut()) {
            *r *= inv_n;
            *i *= inv_n;
        }
    }
}

fn fft_2d(re: &mut [f64], im: &mut [f64], rows: usize, cols: usize, inverse: bool) {
    for r in 0..rows {
        let off = r * cols;
        fft_1d(&mut re[off..off + cols], &mut im[off..off + cols], inverse);
    }
    let mut col_re = vec![0.0f64; rows];
    let mut col_im = vec![0.0f64; rows];
    for c in 0..cols {
        for r in 0..rows {
            col_re[r] = re[r * cols + c];
            col_im[r] = im[r * cols + c];
        }
        fft_1d(&mut col_re, &mut col_im, inverse);
        for r in 0..rows {
            re[r * cols + c] = col_re[r];
            im[r * cols + c] = col_im[r];
        }
    }
}

/// Valid 2D cross-correlation matching `cv2.matchTemplate(img, tpl, cv2.TM_CCORR)`.
///
/// Uses a SIMD-friendly row loop for small inputs and pure-Rust radix-2 2D FFT for large inputs.
pub fn match_template_ccorr_f32(
    img: &[f32],
    img_h: usize,
    img_w: usize,
    tpl: &[f32],
    tpl_h: usize,
    tpl_w: usize,
) -> Vec<f32> {
    let (Some(img_len), Some(tpl_len)) = (img_h.checked_mul(img_w), tpl_h.checked_mul(tpl_w))
    else {
        return Vec::new();
    };
    if tpl_h == 0
        || tpl_w == 0
        || img_h < tpl_h
        || img_w < tpl_w
        || img.len() < img_len
        || tpl.len() < tpl_len
    {
        return Vec::new();
    }
    let res_h = img_h - tpl_h + 1;
    let res_w = img_w - tpl_w + 1;
    let ops = (res_h as u64)
        .saturating_mul(res_w as u64)
        .saturating_mul(tpl_h as u64)
        .saturating_mul(tpl_w as u64);
    if ops <= 4_000_000 {
        let mut out = vec![0.0f64; res_h * res_w];
        for ky in 0..tpl_h {
            let tpl_row = ky * tpl_w;
            for kx in 0..tpl_w {
                let w = f64::from(tpl[tpl_row + kx]);
                if w == 0.0 {
                    continue;
                }
                for y in 0..res_h {
                    let src = &img[(y + ky) * img_w + kx..(y + ky) * img_w + kx + res_w];
                    let dst = &mut out[y * res_w..(y + 1) * res_w];
                    for (d, &s) in dst.iter_mut().zip(src) {
                        *d += f64::from(s) * w;
                    }
                }
            }
        }
        return out.into_iter().map(|v| v as f32).collect();
    }

    // Radix-2 2D FFT correlation: IFFT(FFT(img) * conj(FFT(tpl))).
    let fft_h = img_h.next_power_of_two();
    let fft_w = img_w.next_power_of_two();
    let total = fft_h * fft_w;
    let mut a_re = vec![0.0f64; total];
    let mut a_im = vec![0.0f64; total];
    for y in 0..img_h {
        for x in 0..img_w {
            a_re[y * fft_w + x] = f64::from(img[y * img_w + x]);
        }
    }
    let mut b_re = vec![0.0f64; total];
    let mut b_im = vec![0.0f64; total];
    for y in 0..tpl_h {
        for x in 0..tpl_w {
            b_re[y * fft_w + x] = f64::from(tpl[y * tpl_w + x]);
        }
    }
    fft_2d(&mut a_re, &mut a_im, fft_h, fft_w, false);
    fft_2d(&mut b_re, &mut b_im, fft_h, fft_w, false);
    for i in 0..total {
        // (a_re + i a_im) * (b_re - i b_im)
        let r = a_re[i] * b_re[i] + a_im[i] * b_im[i];
        let im = a_im[i] * b_re[i] - a_re[i] * b_im[i];
        a_re[i] = r;
        a_im[i] = im;
    }
    fft_2d(&mut a_re, &mut a_im, fft_h, fft_w, true);
    let mut out = Vec::with_capacity(res_h * res_w);
    for y in 0..res_h {
        let off = y * fft_w;
        for x in 0..res_w {
            out.push(a_re[off + x] as f32);
        }
    }
    out
}

/// Zero-mean normalized cross-correlation matching `cv2.matchTemplate(img, tpl, cv2.TM_CCOEFF_NORMED)`.
pub fn match_template_ccoeff_normed_f32(
    img: &[f32],
    img_h: usize,
    img_w: usize,
    tpl: &[f32],
    tpl_h: usize,
    tpl_w: usize,
) -> Vec<f32> {
    let (Some(img_len), Some(tpl_len)) = (img_h.checked_mul(img_w), tpl_h.checked_mul(tpl_w))
    else {
        return Vec::new();
    };
    if tpl_h == 0
        || tpl_w == 0
        || img_h < tpl_h
        || img_w < tpl_w
        || img.len() < img_len
        || tpl.len() < tpl_len
    {
        return Vec::new();
    }
    let n = tpl_len as f64;
    let t_mean = tpl[..tpl_len].iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let mut t_zero = Vec::with_capacity(tpl_len);
    let mut t_norm_sq = 0.0f64;
    for &v in &tpl[..tpl_len] {
        let d = f64::from(v) - t_mean;
        t_norm_sq += d * d;
        t_zero.push(d as f32);
    }
    let res_h = img_h - tpl_h + 1;
    let res_w = img_w - tpl_w + 1;
    if t_norm_sq <= 1e-12 {
        return vec![0.0f32; res_h * res_w];
    }
    let corr = match_template_ccorr_f32(img, img_h, img_w, &t_zero, tpl_h, tpl_w);

    // 2D integral images for exact O(HW) window variance.
    let stride = img_w + 1;
    let mut int_sum = vec![0.0f64; (img_h + 1) * stride];
    let mut int_sq = vec![0.0f64; (img_h + 1) * stride];
    for y in 0..img_h {
        let mut row_s = 0.0f64;
        let mut row_s2 = 0.0f64;
        for x in 0..img_w {
            let v = f64::from(img[y * img_w + x]);
            row_s += v;
            row_s2 += v * v;
            let idx = (y + 1) * stride + (x + 1);
            let above = y * stride + (x + 1);
            int_sum[idx] = int_sum[above] + row_s;
            int_sq[idx] = int_sq[above] + row_s2;
        }
    }

    let mut out = vec![0.0f32; res_h * res_w];
    for y in 0..res_h {
        let y0 = y * stride;
        let y1 = (y + tpl_h) * stride;
        for x in 0..res_w {
            let x0 = x;
            let x1 = x + tpl_w;
            let s = int_sum[y1 + x1] - int_sum[y0 + x1] - int_sum[y1 + x0] + int_sum[y0 + x0];
            let s2 = int_sq[y1 + x1] - int_sq[y0 + x1] - int_sq[y1 + x0] + int_sq[y0 + x0];
            let var_p = (s2 - (s * s) / n).max(0.0);
            let denom = (var_p * t_norm_sq).sqrt();
            let idx = y * res_w + x;
            out[idx] = if denom > 1e-12 {
                (f64::from(corr[idx]) / denom).clamp(-1.0, 1.0) as f32
            } else {
                0.0
            };
        }
    }
    out
}
