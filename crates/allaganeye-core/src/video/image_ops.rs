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
