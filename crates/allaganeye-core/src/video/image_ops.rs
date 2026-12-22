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
