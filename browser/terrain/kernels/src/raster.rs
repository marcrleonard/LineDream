//! The few scipy.ndimage and skimage.measure routines the renderers use, ported so the browser page can skip
//! loading scipy and scikit-image: `gaussian_filter` (as row correlations), `uniform_filter1d`,
//! `maximum_filter1d`, `zoom` and `map_coordinates` (orders 0 and 1, on 2-D grids) and `find_contours`.
//!
//! Each follows scipy 1.18's C code (ni_filters.c, ni_interpolation.c, ni_support.c) or scikit-image 0.26's
//! marching squares and contour assembly, with the same arithmetic in the same order, so the results are
//! bit-identical. `py/raster.py` holds the Python half: argument handling, the Gaussian weights (computed
//! with numpy exactly as scipy does), axis moves and dtype casts.

use std::collections::HashMap;
use std::slice;

use crate::{Lines, RESULT};

// Boundary modes. The numbers are this module's, not scipy's.
pub const NEAREST: u32 = 0;
pub const REFLECT: u32 = 1;
pub const MIRROR: u32 = 2;
pub const CONSTANT: u32 = 3;
pub const WRAP: u32 = 4;

// ------------------------------------------------------------------ line filters

/// Fills `buf[..before]` and `buf[before + len..]` around the line in `buf[before..before + len]`: scipy's
/// NI_ExtendLine, pointer walk for pointer walk (it reads back what it has written when the padding is longer
/// than the line).
pub fn extend_line(buf: &mut [f64], len: usize, before: usize, after: usize, mode: u32, cval: f64) {
    let first = before as isize;
    let last = first + len as isize;
    let mode = if len == 1 && mode == MIRROR { NEAREST } else { mode };
    let (mut sb, mut sa) = (before as isize, after as isize);
    let b = |i: isize| i as usize;
    match mode {
        NEAREST => {
            let v = buf[b(first)];
            for i in 0..before {
                buf[i] = v;
            }
            let v = buf[b(last - 1)];
            for i in 0..after {
                buf[b(last) + i] = v;
            }
        }
        WRAP => {
            let (mut src, mut dst) = (last - 1, first - 1);
            while sb > 0 {
                buf[b(dst)] = buf[b(src)];
                dst -= 1;
                src -= 1;
                sb -= 1;
            }
            let (mut src, mut dst) = (first, last);
            while sa > 0 {
                buf[b(dst)] = buf[b(src)];
                dst += 1;
                src += 1;
                sa -= 1;
            }
        }
        REFLECT | MIRROR => {
            let k = if mode == MIRROR { 1 } else { 0 };
            let (mut src, mut dst) = (first + k, first - 1);
            while sb > 0 && src < last {
                buf[b(dst)] = buf[b(src)];
                dst -= 1;
                src += 1;
                sb -= 1;
            }
            src = last - 1 - k;
            while sb > 0 {
                buf[b(dst)] = buf[b(src)];
                dst -= 1;
                src -= 1;
                sb -= 1;
            }
            let (mut src, mut dst) = (last - 1 - k, last);
            while sa > 0 && src >= first {
                buf[b(dst)] = buf[b(src)];
                dst += 1;
                src -= 1;
                sa -= 1;
            }
            src = first + k;
            while sa > 0 {
                buf[b(dst)] = buf[b(src)];
                dst += 1;
                src += 1;
                sa -= 1;
            }
        }
        _ => {
            for i in 0..before {
                buf[i] = cval;
            }
            for i in 0..after {
                buf[b(last) + i] = cval;
            }
        }
    }
}

/// Where the lines of an array lie: `lines` lines of `len` elements, line k starting at k × `line_stride` and
/// element i of it at i × `elem_stride` from there (row-major 2-D: rows are (h, w, w, 1), columns (w, h, 1, w)).
#[derive(Clone, Copy)]
pub struct Layout {
    pub lines: usize,
    pub len: usize,
    pub line_stride: usize,
    pub elem_stride: usize,
}

impl Layout {
    pub fn rows(lines: usize, len: usize) -> Layout {
        Layout { lines, len, line_stride: len, elem_stride: 1 }
    }
}

/// Runs `f(padded_line, out_line)` over every line, each padded by `before` and `after` per `mode`, and writes
/// the results back to `out` in the same layout.
fn each_row(
    data: &[f64], lay: Layout, before: usize, after: usize, mode: u32, cval: f64, out: &mut [f64],
    mut f: impl FnMut(&[f64], &mut [f64]),
) {
    let len = lay.len;
    let mut buf = vec![0.0; before + len + after];
    let mut o = vec![0.0; len];
    for k in 0..lay.lines {
        let base = k * lay.line_stride;
        for i in 0..len {
            buf[before + i] = data[base + i * lay.elem_stride];
        }
        extend_line(&mut buf, len, before, after, mode, cval);
        f(&buf, &mut o);
        for i in 0..len {
            out[base + i * lay.elem_stride] = o[i];
        }
    }
}

/// scipy's NI_Correlate1D along each row, with origin 0.
pub fn correlate_rows(data: &[f64], lay: Layout, fw: &[f64], mode: u32, cval: f64, out: &mut [f64]) {
    let len = lay.len;
    let n = fw.len();
    let (size1, size2) = (n / 2, n - n / 2 - 1);
    let symmetric = symmetry(fw);
    // For output ll the padded window buf[ll..ll + n] is centred on its element size1; C's iline[jj] is win[size1 + jj].
    each_row(data, lay, size1, size2, mode, cval, out, |buf, o| {
        for ll in 0..len {
            let win = &buf[ll..ll + n];
            let mut acc;
            if symmetric > 0 {
                acc = win[size1] * fw[size1];
                for k in 0..size1 {
                    acc += (win[k] + win[n - 1 - k]) * fw[k];
                }
            } else if symmetric < 0 {
                acc = win[size1] * fw[size1];
                for k in 0..size1 {
                    acc += (win[k] - win[n - 1 - k]) * fw[k];
                }
            } else {
                acc = win[size1 + size2] * fw[size1 + size2];
                for k in 0..size1 + size2 {
                    acc += win[k] * fw[k];
                }
            }
            o[ll] = acc;
        }
    });
}

/// correlate_rows down the columns of an h×w grid, a whole row at a time: the same sums per element, in the same
/// order, but reading memory row by row (column by column is a cache miss per element on a big grid).
pub fn correlate_cols(data: &[f64], h: usize, w: usize, fw: &[f64], mode: u32, cval: f64, out: &mut [f64]) {
    let n = fw.len();
    let (size1, size2) = (n / 2, n - n / 2 - 1);
    let symmetric = symmetry(fw);
    // Which input row each padded position reads (-1: the constant), from extend_line on row numbers.
    let mut pad = vec![0.0; size1 + h + size2];
    for (i, p) in pad[size1..size1 + h].iter_mut().enumerate() {
        *p = i as f64;
    }
    extend_line(&mut pad, h, size1, size2, mode, -1.0);
    let cvals = vec![cval; w];
    let row = |p: usize| -> &[f64] {
        let r = pad[p];
        if r < 0.0 { &cvals } else { &data[r as usize * w..(r as usize + 1) * w] }
    };
    let s1 = size1 as isize;
    let wt = |j: isize| fw[(s1 + j) as usize];
    for ll in 0..h {
        let c = (ll + size1) as isize;
        let o = &mut out[ll * w..(ll + 1) * w];
        let at = |j: isize| row((c + j) as usize);
        if symmetric != 0 {
            let (r0, w0) = (at(0), wt(0));
            for x in 0..w {
                o[x] = r0[x] * w0;
            }
            for jj in -s1..0 {
                let (a, b, wj) = (at(jj), at(-jj), wt(jj));
                if symmetric > 0 {
                    for x in 0..w {
                        o[x] += (a[x] + b[x]) * wj;
                    }
                } else {
                    for x in 0..w {
                        o[x] += (a[x] - b[x]) * wj;
                    }
                }
            }
        } else {
            let s2 = size2 as isize;
            let (r, w2) = (at(s2), wt(s2));
            for x in 0..w {
                o[x] = r[x] * w2;
            }
            for jj in -s1..s2 {
                let (a, wj) = (at(jj), wt(jj));
                for x in 0..w {
                    o[x] += a[x] * wj;
                }
            }
        }
    }
}

/// NI_Correlate1D's test: 1 symmetric, -1 antisymmetric, 0 neither (or even length).
fn symmetry(fw: &[f64]) -> i32 {
    let n = fw.len();
    let size1 = n / 2;
    if n & 1 == 0 {
        return 0;
    }
    if (1..=n / 2).all(|ii| (fw[ii + size1] - fw[size1 - ii]).abs() <= f64::EPSILON) {
        return 1;
    }
    if (1..=n / 2).all(|ii| (fw[size1 + ii] + fw[size1 - ii]).abs() <= f64::EPSILON) {
        return -1;
    }
    0
}

/// scipy's NI_UniformFilter1D along each row: a running sum, with origin 0.
pub fn uniform_rows(data: &[f64], lay: Layout, size: usize, mode: u32, cval: f64, out: &mut [f64]) {
    let (size1, size2, len) = (size / 2, size - size / 2 - 1, lay.len);
    each_row(data, lay, size1, size2, mode, cval, out, |buf, o| {
        let mut tmp = 0.0;
        for ll in 0..size {
            tmp += buf[ll];
        }
        o[0] = tmp / size as f64;
        let (mut l1, mut l2) = (0usize, size);
        for ll in 1..len {
            tmp += buf[l2] - buf[l1];
            l2 += 1;
            l1 += 1;
            o[ll] = tmp / size as f64;
        }
    });
}

/// scipy's NI_MinOrMaxFilter1D along each row (Richard Harter's ascending-minima ring), with origin 0.
pub fn min_or_max_rows(data: &[f64], lay: Layout, size: usize, mode: u32, cval: f64, minimum: bool, out: &mut [f64]) {
    let (size1, size2, len) = (size / 2, size - size / 2 - 1, lay.len);
    let mut ring = vec![(0.0f64, 0usize); size];
    each_row(data, lay, size1, size2, mode, cval, out, |buf, o| {
        if size == 1 {
            o.copy_from_slice(&buf[..len]);
            return;
        }
        let (mut minpair, mut last) = (0usize, 0usize);
        let mut iline = 0usize;
        ring[0] = (buf[iline], size);
        iline += 1;
        let mut oi = 0usize;
        let inc = |p: &mut usize| {
            *p += 1;
            if *p >= size {
                *p = 0;
            }
        };
        for ll in 1..size + len - 1 {
            let val = buf[iline];
            iline += 1;
            if ring[minpair].1 == ll {
                inc(&mut minpair);
            }
            if (minimum && val <= ring[minpair].0) || (!minimum && val >= ring[minpair].0) {
                ring[minpair] = (val, ll + size);
                last = minpair;
            } else {
                while (minimum && ring[last].0 >= val) || (!minimum && ring[last].0 <= val) {
                    if last == 0 {
                        last = size;
                    }
                    last -= 1;
                }
                inc(&mut last);
                ring[last] = (val, ll + size);
            }
            if ll >= size - 1 {
                o[oi] = ring[minpair].0;
                oi += 1;
            }
        }
    });
}

unsafe fn layout<'a>(data: *const f64, out: *mut f64, lines: u32, len: u32, line_stride: u32, elem_stride: u32) -> (&'a [f64], &'a mut [f64], Layout) {
    let lay = Layout { lines: lines as usize, len: len as usize, line_stride: line_stride as usize, elem_stride: elem_stride as usize };
    let n = if lay.lines == 0 || lay.len == 0 { 0 } else { (lay.lines - 1) * lay.line_stride + (lay.len - 1) * lay.elem_stride + 1 };
    (slice::from_raw_parts(data, n), slice::from_raw_parts_mut(out, n), lay)
}

/// # Safety
/// `data` and `out` must cover the layout; `fw` holds nw values.
#[no_mangle]
pub unsafe extern "C" fn correlate1d(
    data: *const f64, lines: u32, len: u32, line_stride: u32, elem_stride: u32, fw: *const f64, nw: u32, mode: u32, cval: f64, out: *mut f64,
) {
    let (d, o, lay) = layout(data, out, lines, len, line_stride, elem_stride);
    let fw = slice::from_raw_parts(fw, nw as usize);
    if lay.line_stride == 1 && lay.elem_stride == lay.lines && lay.lines > 1 {
        correlate_cols(d, lay.len, lay.lines, fw, mode, cval, o); // down the columns of a len×lines grid
    } else {
        correlate_rows(d, lay, fw, mode, cval, o);
    }
}

/// gaussian_filter on an h×w grid: weights `w0` (n0 of them) down the columns, then `w1` along the rows, as
/// scipy does it. With `f32` set, the intermediate is rounded to float32, as scipy stores it for float32 input.
///
/// # Safety
/// `data` and `out` must hold h×w values.
#[no_mangle]
pub unsafe extern "C" fn gaussian_filter2d(
    data: *const f64, h: u32, w: u32, w0: *const f64, n0: u32, w1: *const f64, n1: u32, mode: u32, cval: f64, f32: u32, out: *mut f64,
) {
    let (h, w) = (h as usize, w as usize);
    let d = slice::from_raw_parts(data, h * w);
    let o = slice::from_raw_parts_mut(out, h * w);
    let mut tmp = vec![0.0; h * w];
    let src: &[f64] = if n0 > 0 {
        correlate_cols(d, h, w, slice::from_raw_parts(w0, n0 as usize), mode, cval, &mut tmp);
        if f32 != 0 {
            for v in tmp.iter_mut() {
                *v = *v as f32 as f64;
            }
        }
        &tmp
    } else {
        d
    };
    if n1 > 0 {
        correlate_rows(src, Layout::rows(h, w), slice::from_raw_parts(w1, n1 as usize), mode, cval, o);
    } else {
        o.copy_from_slice(src);
    }
}

/// # Safety
/// `data` and `out` must cover the layout.
#[no_mangle]
pub unsafe extern "C" fn uniform_filter1d(data: *const f64, lines: u32, len: u32, line_stride: u32, elem_stride: u32, size: u32, mode: u32, cval: f64, out: *mut f64) {
    let (d, o, lay) = layout(data, out, lines, len, line_stride, elem_stride);
    uniform_rows(d, lay, size as usize, mode, cval, o);
}

/// # Safety
/// `data` and `out` must cover the layout.
#[no_mangle]
pub unsafe extern "C" fn min_or_max_filter1d(
    data: *const f64, lines: u32, len: u32, line_stride: u32, elem_stride: u32, size: u32, mode: u32, cval: f64, minimum: u32, out: *mut f64,
) {
    let (d, o, lay) = layout(data, out, lines, len, line_stride, elem_stride);
    min_or_max_rows(d, lay, size as usize, mode, cval, minimum != 0, o);
}

// ------------------------------------------------------------------ interpolation

/// scipy's map_coordinate: folds a coordinate outside [0, len - 1] back in, or -1 for constant mode.
pub fn map_coordinate(mut x: f64, len: usize, mode: u32) -> f64 {
    let lenf = len as f64;
    let trunc = |v: f64| v as i64 as f64; // (npy_intp) casts
    if x < 0.0 {
        match mode {
            MIRROR => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz2 = 2.0 * lenf - 2.0;
                    x = sz2 * trunc(-x / sz2) + x;
                    x = if x <= 1.0 - lenf { x + sz2 } else { -x };
                }
            }
            REFLECT => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz2 = 2.0 * lenf;
                    if x < -sz2 {
                        x = sz2 * trunc(-x / sz2) + x;
                    }
                    x = if x < -lenf { x + sz2 } else { (if x > -1e-15 { 1e-15 } else { -x }) - 1.0 };
                }
            }
            WRAP => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz = lenf - 1.0;
                    x += sz * (trunc(-x / sz) + 1.0);
                }
            }
            NEAREST => x = 0.0,
            _ => x = -1.0,
        }
    } else if x > lenf - 1.0 {
        match mode {
            MIRROR => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz2 = 2.0 * lenf - 2.0;
                    x -= sz2 * trunc(x / sz2);
                    if x >= lenf {
                        x = sz2 - x;
                    }
                }
            }
            REFLECT => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz2 = 2.0 * lenf;
                    x -= sz2 * trunc(x / sz2);
                    if x >= lenf {
                        x = sz2 - x - 1.0;
                    }
                }
            }
            WRAP => {
                if len <= 1 {
                    x = 0.0;
                } else {
                    let sz = lenf - 1.0;
                    x -= sz * trunc(x / sz);
                }
            }
            NEAREST => x = lenf - 1.0,
            _ => x = -1.0,
        }
    }
    x
}

/// One axis of one sample: which input indices it reads and with what weights, or None for "use cval".
#[derive(Clone, Copy)]
struct Tap {
    idx: [usize; 2],
    w: [f64; 2],
}

fn spline_mode(mode: u32) -> u32 {
    if mode == CONSTANT || mode == WRAP { MIRROR } else { mode }
}

/// The per-axis part of NI_ZoomShift / NI_GeometricTransform for spline order 0 or 1.
fn tap(c: f64, len: usize, order: usize, mode: u32) -> Option<Tap> {
    let mut cc = c;
    if mode != NEAREST {
        cc = map_coordinate(cc, len, mode);
    }
    if !(cc > -1.0 || mode == NEAREST) {
        return None;
    }
    let start = if order & 1 == 1 { cc.floor() as i64 } else { (cc + 0.5).floor() as i64 };
    let mut idx = [0usize; 2];
    let edge = start < 0 || start.saturating_add(order as i64) >= len as i64;
    let last = len as i64 - 1;
    for (h, slot) in idx.iter_mut().enumerate().take(order + 1) {
        let i = start.saturating_add(h as i64);
        let i = if edge { map_coordinate(i as f64, len, spline_mode(mode)) as i64 } else { i };
        // scipy reads out of bounds for huge or infinite coordinates (undefined behaviour); stay in the grid
        *slot = i.clamp(0, last) as usize;
    }
    let mut w = [1.0, 0.0];
    if order == 1 {
        let x = cc - cc.floor();
        w[0] = 1.0 - x;
        w[1] = 1.0 - w[0];
    }
    Some(Tap { idx, w })
}

/// The inner sum both transforms share: t = sum of data * w_row * w_col over the footprint, in scipy's order.
#[inline(always)]
fn sample(data: &[f64], w: usize, r: &Tap, c: &Tap, order: usize) -> f64 {
    let mut t = 0.0;
    for a in 0..=order {
        for b in 0..=order {
            let mut coeff = data[r.idx[a] * w + c.idx[b]];
            if order > 0 {
                coeff *= r.w[a];
                coeff *= c.w[b];
            }
            t += coeff;
        }
    }
    t
}

/// scipy.ndimage.zoom (grid_mode=False, no prefilter) of an h×w grid to oh×ow, for spline order 0 or 1.
pub fn zoom_impl(data: &[f64], h: usize, w: usize, oh: usize, ow: usize, zr: f64, zc: f64, order: usize, mode: u32, cval: f64, out: &mut [f64]) {
    let rows: Vec<Option<Tap>> = (0..oh).map(|k| tap(k as f64 * zr + 0.0, h, order, mode)).collect();
    let cols: Vec<Option<Tap>> = (0..ow).map(|k| tap(k as f64 * zc + 0.0, w, order, mode)).collect();
    for (i, r) in rows.iter().enumerate() {
        for (j, c) in cols.iter().enumerate() {
            out[i * ow + j] = match (r, c) {
                (Some(r), Some(c)) => sample(data, w, r, c, order),
                _ => cval,
            };
        }
    }
}

/// scipy.ndimage.map_coordinates (no prefilter) on an h×w grid at n points, for spline order 0 or 1.
pub fn map_coordinates_impl(data: &[f64], h: usize, w: usize, rows: &[f64], cols: &[f64], order: usize, mode: u32, cval: f64, out: &mut [f64]) {
    for i in 0..out.len() {
        out[i] = match tap(rows[i] + 0.0, h, order, mode) {
            None => cval,
            Some(r) => match tap(cols[i] + 0.0, w, order, mode) {
                None => cval,
                Some(c) => sample(data, w, &r, &c, order),
            },
        };
    }
}

/// # Safety
/// `data` must hold h×w values and `out` oh×ow.
#[no_mangle]
pub unsafe extern "C" fn zoom(
    data: *const f64, h: u32, w: u32, oh: u32, ow: u32, zr: f64, zc: f64, order: u32, mode: u32, cval: f64, out: *mut f64,
) {
    zoom_impl(
        slice::from_raw_parts(data, (h * w) as usize), h as usize, w as usize, oh as usize, ow as usize, zr, zc,
        order as usize, mode, cval, slice::from_raw_parts_mut(out, (oh * ow) as usize),
    );
}

/// # Safety
/// `data` must hold h×w values, `coords` 2×n (all the rows, then all the columns) and `out` n.
#[no_mangle]
pub unsafe extern "C" fn map_coordinates(
    data: *const f64, h: u32, w: u32, coords: *const f64, n: u32, order: u32, mode: u32, cval: f64, out: *mut f64,
) {
    let c = slice::from_raw_parts(coords, 2 * n as usize);
    let (rows, cols) = c.split_at(n as usize);
    map_coordinates_impl(
        slice::from_raw_parts(data, (h * w) as usize), h as usize, w as usize, rows, cols, order as usize, mode, cval,
        slice::from_raw_parts_mut(out, n as usize),
    );
}

// ------------------------------------------------------------------ contours

type Pt = (f64, f64);

fn key(p: Pt) -> (u64, u64) {
    (p.0.to_bits(), p.1.to_bits())
}

fn fraction(from: f64, to: f64, level: f64) -> f64 {
    if to == from {
        return 0.0;
    }
    (level - from) / (to - from)
}

/// scikit-image's _get_contour_segments (marching squares), without a mask.
pub fn contour_segments(a: &[f64], h: usize, w: usize, level: f64, vertex_connect_high: bool) -> Vec<(Pt, Pt)> {
    let mut segs = Vec::new();
    for r0 in 0..h.saturating_sub(1) {
        for c0 in 0..w.saturating_sub(1) {
            let (r1, c1) = (r0 + 1, c0 + 1);
            let (ul, ur, ll, lr) = (a[r0 * w + c0], a[r0 * w + c1], a[r1 * w + c0], a[r1 * w + c1]);
            if ul.is_nan() || ur.is_nan() || ll.is_nan() || lr.is_nan() {
                continue;
            }
            let mut case = 0u8;
            if ul > level {
                case += 1;
            }
            if ur > level {
                case += 2;
            }
            if ll > level {
                case += 4;
            }
            if lr > level {
                case += 8;
            }
            if case == 0 || case == 15 {
                continue;
            }
            let (r0f, c0f, r1f, c1f) = (r0 as f64, c0 as f64, r1 as f64, c1 as f64);
            let top = (r0f, c0f + fraction(ul, ur, level));
            let bottom = (r1f, c0f + fraction(ll, lr, level));
            let left = (r0f + fraction(ul, ll, level), c0f);
            let right = (r0f + fraction(ur, lr, level), c1f);
            match case {
                1 => segs.push((top, left)),
                2 => segs.push((right, top)),
                3 => segs.push((right, left)),
                4 => segs.push((left, bottom)),
                5 => segs.push((top, bottom)),
                6 => {
                    if vertex_connect_high {
                        segs.push((left, top));
                        segs.push((right, bottom));
                    } else {
                        segs.push((right, top));
                        segs.push((left, bottom));
                    }
                }
                7 => segs.push((right, bottom)),
                8 => segs.push((bottom, right)),
                9 => {
                    if vertex_connect_high {
                        segs.push((top, right));
                        segs.push((bottom, left));
                    } else {
                        segs.push((top, left));
                        segs.push((bottom, right));
                    }
                }
                10 => segs.push((bottom, top)),
                11 => segs.push((bottom, left)),
                12 => segs.push((left, right)),
                13 => segs.push((top, right)),
                _ => segs.push((left, top)), // 14
            }
        }
    }
    segs
}

/// scikit-image's _assemble_contours, decision for decision: chains are kept in an arena indexed by creation
/// number (Python's `current_index`), `alive` plays the `contours` dict, and `starts` / `ends` map an end point
/// to its chain.
pub fn assemble_contours(segs: &[(Pt, Pt)]) -> Vec<std::collections::VecDeque<Pt>> {
    use std::collections::VecDeque;
    let mut chains: Vec<VecDeque<Pt>> = Vec::new();
    let mut alive: Vec<bool> = Vec::new();
    let mut starts: HashMap<(u64, u64), usize> = HashMap::new();
    let mut ends: HashMap<(u64, u64), usize> = HashMap::new();
    for &(from, to) in segs {
        if from == to {
            continue;
        }
        let tail = starts.remove(&key(to));
        let head = ends.remove(&key(from));
        match (tail, head) {
            (Some(t), Some(hd)) => {
                if t == hd {
                    chains[hd].push_back(to);
                } else if t > hd {
                    let moved = std::mem::take(&mut chains[t]);
                    chains[hd].extend(moved.iter().copied());
                    chains[t] = moved; // Python keeps the tail deque itself intact
                    alive[t] = false;
                    starts.insert(key(chains[hd][0]), hd);
                    ends.insert(key(*chains[hd].back().unwrap()), hd);
                } else {
                    let head_items: Vec<Pt> = chains[hd].iter().copied().collect();
                    for &p in head_items.iter().rev() {
                        chains[t].push_front(p);
                    }
                    starts.remove(&key(head_items[0]));
                    alive[hd] = false;
                    starts.insert(key(chains[t][0]), t);
                    ends.insert(key(*chains[t].back().unwrap()), t);
                }
            }
            (None, None) => {
                let n = chains.len();
                chains.push(VecDeque::from(vec![from, to]));
                alive.push(true);
                starts.insert(key(from), n);
                ends.insert(key(to), n);
            }
            (Some(t), None) => {
                chains[t].push_front(from);
                starts.insert(key(from), t);
            }
            (None, Some(hd)) => {
                chains[hd].push_back(to);
                ends.insert(key(to), hd);
            }
        }
    }
    chains.into_iter().zip(alive).filter(|(_, a)| *a).map(|(c, _)| c).collect()
}

/// Returns how many contours it found; read them, as (row, col) points, with `result_points` and
/// `result_counts`.
///
/// # Safety
/// `data` must hold h×w values.
#[no_mangle]
pub unsafe extern "C" fn find_contours(data: *const f64, h: u32, w: u32, level: f64, vertex_connect_high: u32) -> u32 {
    let (h, w) = (h as usize, w as usize);
    let segs = contour_segments(slice::from_raw_parts(data, h * w), h, w, level, vertex_connect_high != 0);
    let mut lines = Lines::default();
    for c in assemble_contours(&segs) {
        for &(r, col) in &c {
            lines.points.push(r);
            lines.points.push(col);
        }
        lines.counts.push(c.len() as u32);
    }
    let count = lines.counts.len() as u32;
    RESULT.with(|r| *r.borrow_mut() = lines);
    count
}
