//! The hot loops of `py/fastpaths.py`, for the browser. Pyodide has no numba, so there these kernels ran as
//! plain Python loops (the streamlines) or vectorized numpy (the rays). Compiled to WebAssembly, they are
//! called from Python through `py/wasmkernels.py`, and the renderers and LineDream are unchanged.
//!
//! Each function is the Python kernel of the same name, step for step and in the same order of operations,
//! with no fast-math, so its output matches the plain-Python fallback. The interface is C-like for a
//! small, dependency-free module: the caller allocates buffers with `alloc`, copies arrays in, passes
//! pointers and sizes, and reads results back. Every grid is row-major `f64`; flags are bytes.
//!
//! Grid convention (as in fastpaths.py): world (x, y) -> row = (1 - y) / px, col = x / px, bilinear, with
//! coordinates clamped to the grid's edge.

pub mod raster;

use std::cell::RefCell;
use std::slice;

// ------------------------------------------------------------------ memory and results

/// Allocates `bytes` bytes, 8-aligned, for the caller to fill.
#[no_mangle]
pub extern "C" fn alloc(bytes: usize) -> *mut u8 {
    let words = bytes.div_ceil(8).max(1);
    let mut v: Vec<u64> = Vec::with_capacity(words);
    let p = v.as_mut_ptr() as *mut u8;
    std::mem::forget(v);
    p
}

/// Frees what `alloc(bytes)` returned.
///
/// # Safety
/// `ptr` must come from `alloc` with the same `bytes`.
#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, bytes: usize) {
    let words = bytes.div_ceil(8).max(1);
    drop(Vec::from_raw_parts(ptr as *mut u64, 0, words));
}

/// Polylines from the last `flow_all` or `flow_ortho`: their points as x, y pairs, one after another, and
/// how many points each has.
#[derive(Default)]
pub struct Lines {
    pub points: Vec<f64>,
    pub counts: Vec<u32>,
}

thread_local! {
    pub(crate) static RESULT: RefCell<Lines> = RefCell::new(Lines::default());
}

#[no_mangle]
pub extern "C" fn result_points() -> *const f64 {
    RESULT.with(|r| r.borrow().points.as_ptr())
}

#[no_mangle]
pub extern "C" fn result_points_len() -> u32 {
    RESULT.with(|r| r.borrow().points.len() as u32)
}

#[no_mangle]
pub extern "C" fn result_counts() -> *const u32 {
    RESULT.with(|r| r.borrow().counts.as_ptr())
}

#[no_mangle]
pub extern "C" fn result_counts_len() -> u32 {
    RESULT.with(|r| r.borrow().counts.len() as u32)
}

// ------------------------------------------------------------------ grids

/// A row-major grid of `f64`.
#[derive(Clone, Copy)]
pub struct Grid<'a> {
    pub data: &'a [f64],
    pub h: usize,
    pub w: usize,
}

impl Grid<'_> {
    #[inline(always)]
    fn at(&self, r: usize, c: usize) -> f64 {
        self.data[r * self.w + c]
    }

    #[inline(always)]
    pub fn bilinear(&self, row: f64, col: f64) -> f64 {
        let (h, w) = (self.h as f64, self.w as f64);
        let row = row.max(0.0).min(h - 1.0);
        let col = col.max(0.0).min(w - 1.0);
        let (r0, c0) = (row as usize, col as usize);
        let (r1, c1) = ((r0 + 1).min(self.h - 1), (c0 + 1).min(self.w - 1));
        let (fr, fc) = (row - r0 as f64, col - c0 as f64);
        let top = self.at(r0, c0) * (1.0 - fc) + self.at(r0, c1) * fc;
        let bot = self.at(r1, c0) * (1.0 - fc) + self.at(r1, c1) * fc;
        top * (1.0 - fr) + bot * fr
    }
}

unsafe fn grid<'a>(ptr: *const f64, h: u32, w: u32) -> Grid<'a> {
    Grid { data: slice::from_raw_parts(ptr, (h * w) as usize), h: h as usize, w: w as usize }
}

// ------------------------------------------------------------------ rays

/// One ray per row of `d` (n × 3) from the eye `c`. Writes t and hit (0 sky, 1 terrain, 2 mist) per ray.
pub fn gbuffer_march_impl(
    c: [f64; 3], d: &[f64], z: Grid, px: f64, zmax: f64, slope: f64, zmist: f64, maxit: usize,
    t_out: &mut [f64], hit_out: &mut [i8],
) {
    for i in 0..t_out.len() {
        let (dx, dy, dz) = (d[3 * i], d[3 * i + 1], d[3 * i + 2]);
        let hf = (dx * dx + dy * dy).sqrt() + 1e-9;
        let mut t = 2.0 * px;
        hit_out[i] = 0;
        for _ in 0..maxit {
            let (x, y, zz) = (c[0] + dx * t, c[1] + dy * t, c[2] + dz * t);
            if x < 0.0 || x > 1.0 || y < 0.0 || y > 1.0 || (zz > zmax && dz >= 0.0) {
                break;
            }
            let gap = zz - z.bilinear((1.0 - y) / px, x / px);
            if gap <= 0.0 {
                hit_out[i] = 1;
                break;
            }
            if zz < zmist {
                hit_out[i] = 2;
                break;
            }
            t += (0.7 * px).max(0.8 * gap / slope) / hf;
        }
        t_out[i] = t;
    }
}

/// # Safety
/// Pointers must hold the sizes given: c 3, d n×3, z zh×zw, t_out n, hit_out n.
#[no_mangle]
pub unsafe extern "C" fn gbuffer_march(
    c: *const f64, d: *const f64, n: u32, z: *const f64, zh: u32, zw: u32,
    px: f64, zmax: f64, slope: f64, zmist: f64, maxit: u32, t_out: *mut f64, hit_out: *mut i8,
) {
    let c = slice::from_raw_parts(c, 3);
    gbuffer_march_impl(
        [c[0], c[1], c[2]], slice::from_raw_parts(d, 3 * n as usize), grid(z, zh, zw),
        px, zmax, slope, zmist, maxit as usize,
        slice::from_raw_parts_mut(t_out, n as usize), slice::from_raw_parts_mut(hit_out, n as usize),
    );
}

/// Sphere-traces each point of `p` (n × 3) toward the eye `c`; 0 where terrain blocks the ray.
pub fn visible_impl(p: &[f64], c: [f64; 3], z: Grid, px: f64, zmax: f64, slope: f64, maxit: usize, vis: &mut [u8]) {
    let bias = 0.35 * px;
    for i in 0..vis.len() {
        vis[i] = 1;
        let (p0, p1, p2) = (p[3 * i], p[3 * i + 1], p[3 * i + 2]);
        let (mut dx, mut dy, mut dz) = (c[0] - p0, c[1] - p1, c[2] - p2);
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        dx /= dist;
        dy /= dist;
        dz /= dist;
        let hf = (dx * dx + dy * dy).sqrt() + 1e-9;
        let mut t = 2.0 * px / hf;
        for _ in 0..maxit {
            let (x, y, zz) = (p0 + dx * t, p1 + dy * t, p2 + dz * t);
            let gap = zz - z.bilinear((1.0 - y) / px, x / px);
            let out = x < 0.0 || x > 1.0 || y < 0.0 || y > 1.0;
            if t >= dist || zz > zmax || out {
                break;
            }
            if gap < -bias {
                vis[i] = 0;
                break;
            }
            t += px.max(0.8 * gap.max(0.0) / slope) / hf;
        }
    }
}

/// # Safety
/// Pointers must hold the sizes given: p n×3, c 3, z zh×zw, vis n.
#[no_mangle]
pub unsafe extern "C" fn visible(
    p: *const f64, n: u32, c: *const f64, z: *const f64, zh: u32, zw: u32,
    px: f64, zmax: f64, slope: f64, maxit: u32, vis: *mut u8,
) {
    let c = slice::from_raw_parts(c, 3);
    visible_impl(
        slice::from_raw_parts(p, 3 * n as usize), [c[0], c[1], c[2]], grid(z, zh, zw),
        px, zmax, slope, maxit as usize, slice::from_raw_parts_mut(vis, n as usize),
    );
}

/// Marches every cell of the square grid `zc` toward the sun; 1.0 where it is in shadow.
pub fn cast_shadow_impl(zc: Grid, px: f64, sx: f64, sy: f64, rise: f64, zmax: f64, out: &mut [f64]) {
    let m = zc.h;
    for r in 0..m {
        for c in 0..m {
            let (x0, y0, z0) = (c as f64 * px, 1.0 - r as f64 * px, zc.at(r, c));
            let mut t = 1.5 * px;
            out[r * m + c] = 0.0;
            loop {
                let (x, y, rz) = (x0 + sx * t, y0 + sy * t, z0 + rise * t);
                if x < 0.0 || x > 1.0 || y < 0.0 || y > 1.0 || rz > zmax {
                    break;
                }
                if zc.bilinear((1.0 - y) / px, x / px) > rz + 0.3 * px {
                    out[r * m + c] = 1.0;
                    break;
                }
                t += px;
            }
        }
    }
}

/// # Safety
/// `zc` and `out` must hold m×m values.
#[no_mangle]
pub unsafe extern "C" fn cast_shadow(zc: *const f64, m: u32, px: f64, sx: f64, sy: f64, rise: f64, zmax: f64, out: *mut f64) {
    cast_shadow_impl(grid(zc, m, m), px, sx, sy, rise, zmax, slice::from_raw_parts_mut(out, (m * m) as usize));
}

/// Strata's orthographic visibility: every ray shares the direction `to_cam`.
pub fn visible_ortho_impl(p: &[f64], to_cam: [f64; 3], hr: Grid, ts: &[f64], bias: f64, vis: &mut [u8]) {
    let n = hr.h as f64;
    for i in 0..vis.len() {
        vis[i] = 1;
        for &t in ts {
            let x = p[3 * i] + t * to_cam[0] + 0.5;
            let y = 0.5 - (p[3 * i + 1] + t * to_cam[1]);
            if x < 0.0 || x > 1.0 || y < 0.0 || y > 1.0 {
                break;
            }
            if hr.bilinear(y * (n - 1.0), x * (n - 1.0)) > p[3 * i + 2] + t * to_cam[2] + bias {
                vis[i] = 0;
                break;
            }
        }
    }
}

/// # Safety
/// Pointers must hold the sizes given: p n×3, to_cam 3, hr hn×hn, ts nts, vis n.
#[no_mangle]
pub unsafe extern "C" fn visible_ortho(
    p: *const f64, n: u32, to_cam: *const f64, hr: *const f64, hn: u32, ts: *const f64, nts: u32, bias: f64, vis: *mut u8,
) {
    let c = slice::from_raw_parts(to_cam, 3);
    visible_ortho_impl(
        slice::from_raw_parts(p, 3 * n as usize), [c[0], c[1], c[2]], grid(hr, hn, hn),
        slice::from_raw_parts(ts, nts as usize), bias, slice::from_raw_parts_mut(vis, n as usize),
    );
}

// ------------------------------------------------------------------ streamlines (vista)

/// The fields that every streamline step reads.
pub struct Field<'a> {
    pub th: Grid<'a>,
    pub tone: Grid<'a>,
    pub hit: &'a [u8],
    pub flat: &'a [u8],
    pub win: [f64; 5],
    pub aspect: f64,
    pub lo: f64,
}

/// A Python-style `int()`: toward zero.
#[inline(always)]
fn int(x: f64) -> i64 {
    x as i64
}

impl Field<'_> {
    fn in_window(&self, x: f64, y: f64) -> bool {
        let win = &self.win;
        if win[0] == 1.0 {
            return (x - win[1]).hypot(y - win[2]) <= win[3];
        }
        if win[0] == 2.0 {
            return win[1] <= x && x <= win[3] && win[2] <= y && y <= win[4];
        }
        true
    }

    fn cell_of(&self, x: f64, y: f64) -> (usize, usize) {
        let (gh, gw) = (self.th.h as f64, self.th.w as f64);
        let r = int((self.aspect - y) / (2.0 * self.aspect) * (gh - 1.0) + 0.5);
        let c = int((x + 1.0) / 2.0 * (gw - 1.0) + 0.5);
        (r as usize, c as usize)
    }

    /// The buffer cell under screen point (x, y) if a stroke may pass there.
    fn valid(&self, x: f64, y: f64, floor: f64) -> Option<(usize, usize)> {
        if x.abs() > 1.0 || y.abs() > self.aspect {
            return None;
        }
        let (r, c) = self.cell_of(x, y);
        let k = r * self.th.w + c;
        if self.hit[k] != 1 || self.flat[k] != 0 || self.tone.data[k] < self.lo * floor || !self.in_window(x, y) {
            return None;
        }
        Some((r, c))
    }
}

/// The spacing for tone `t`.
fn sep(t: f64, lo: f64, smin: f64, smax: f64) -> f64 {
    let f = 1.0 - (t - lo) / (1.0 - lo + 1e-9);
    smin + (smax - smin) * f * f
}

/// The occupancy grid: which line owns each cell, or -1.
pub struct Occupancy<'a> {
    pub cells: &'a mut [i32],
    pub h: usize,
    pub w: usize,
    pub cell: f64,
    pub aspect: f64,
}

impl Occupancy<'_> {
    fn crowded(&self, x: f64, y: f64, d: f64, lid: i32) -> bool {
        let (oh, ow) = (self.h as i64, self.w as i64);
        let (cx, cy) = (int((x + 1.0) / self.cell), int((self.aspect - y) / self.cell));
        let k = int(d / self.cell + 0.5).max(1);
        for dy in -k..=k {
            let yy = (cy + dy).max(0).min(oh - 1);
            for dx in -k..=k {
                if dx * dx + dy * dy > k * k {
                    continue;
                }
                let v = self.cells[(yy * ow + (cx + dx).max(0).min(ow - 1)) as usize];
                if v >= 0 && v != lid {
                    return true;
                }
            }
        }
        false
    }

    fn mark(&mut self, line: &[(f64, f64)], lid: i32) {
        let (oh, ow) = (self.h as i64, self.w as i64);
        for &(x, y) in line {
            let r = int((self.aspect - y) / self.cell).min(oh - 1);
            let c = int((x + 1.0) / self.cell).min(ow - 1);
            self.cells[(r * ow + c) as usize] = lid;
        }
    }
}

pub struct FlowParams {
    pub h: f64,
    pub smin: f64,
    pub smax: f64,
    pub min_len: usize,
    pub maxlen: usize,
}

/// Grows a streamline both ways from (sx, sy) until it leaves the tone, turns sharply or crowds a neighbour.
fn trace(sx: f64, sy: f64, f: &Field, occ: &Occupancy, lid: i32, p: &FlowParams) -> Vec<(f64, f64)> {
    let mut halves: [Vec<(f64, f64)>; 2] = [Vec::new(), Vec::new()];
    for (k, buf) in halves.iter_mut().enumerate() {
        let sign = if k == 0 { 1.0 } else { -1.0 };
        let (mut x, mut y) = (sx, sy);
        let (mut pvx, mut pvy, mut have_prev) = (0.0, 0.0, false);
        for _ in 0..p.maxlen {
            let Some((r, c)) = f.valid(x, y, 0.7) else { break };
            let th = f.th.at(r, c);
            let (mut vx, mut vy) = (th.cos(), th.sin());
            if !have_prev {
                vx *= sign;
                vy *= sign;
            } else {
                if vx * pvx + vy * pvy < 0.0 {
                    vx = -vx;
                    vy = -vy;
                }
                if vx * pvx + vy * pvy < 0.87 {
                    break; // a turn of more than 30 degrees in one step: a vortex
                }
            }
            let (qx, qy) = (x + p.h * vx, y + p.h * vy);
            let Some((rq, cq)) = f.valid(qx, qy, 0.7) else { break };
            let spacing = 0.55 * sep(f.tone.at(rq, cq).max(f.lo), f.lo, p.smin, p.smax);
            if occ.crowded(qx, qy, spacing, lid) {
                break;
            }
            buf.push((qx, qy));
            x = qx;
            y = qy;
            pvx = vx;
            pvy = vy;
            have_prev = true;
        }
    }
    let [fwd, bwd] = halves;
    let mut line = Vec::with_capacity(bwd.len() + 1 + fwd.len());
    line.extend(bwd.iter().rev());
    line.push((sx, sy));
    line.extend(fwd);
    line
}

const QUEUE_CAP: usize = 1 << 20;

/// The whole Jobard-Lefer loop: seeds from the pre-shuffled `order`, plus a FIFO of seeds one spacing either
/// side of each accepted line.
pub fn flow_all_impl(order: &[i32], f: &Field, occ: &mut Occupancy, p: &FlowParams) -> Lines {
    let (gh, gw) = (f.th.h, f.th.w);
    let mut queue: std::collections::VecDeque<(f64, f64)> = std::collections::VecDeque::new();
    let mut lines = Lines::default();
    let (mut next, mut lid) = (0usize, 0i32);
    loop {
        let (sx, sy) = if let Some(seed) = queue.pop_front() {
            seed
        } else if next < order.len() {
            let k = order[next] as usize;
            next += 1;
            let (r, c) = (k / gw, k % gw);
            (c as f64 / (gw as f64 - 1.0) * 2.0 - 1.0, f.aspect - r as f64 / (gh as f64 - 1.0) * 2.0 * f.aspect)
        } else {
            break;
        };
        let Some((r, c)) = f.valid(sx, sy, 1.0) else { continue };
        if occ.crowded(sx, sy, sep(f.tone.at(r, c), f.lo, p.smin, p.smax), -2) {
            continue;
        }
        let line = trace(sx, sy, f, occ, lid, p);
        let n = line.len();
        if n < p.min_len {
            continue;
        }
        occ.mark(&line, lid);
        let mut i = 0;
        while i + 1 < n {
            let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
            let (nx, ny) = (-(line[b].1 - line[a].1), line[b].0 - line[a].0);
            let nn = (nx * nx + ny * ny).sqrt() + 1e-12;
            if let Some((r, c)) = f.valid(line[i].0, line[i].1, 1.0) {
                let dd = sep(f.tone.at(r, c), f.lo, p.smin, p.smax) / nn;
                for sgn in [1.0, -1.0] {
                    if queue.len() < QUEUE_CAP - 1 {
                        // fastpaths.py's ring buffer drops seeds once full (never in practice); so do we
                        queue.push_back((line[i].0 + sgn * nx * dd, line[i].1 + sgn * ny * dd));
                    }
                }
            }
            i += 3;
        }
        for &(x, y) in &line {
            lines.points.push(x);
            lines.points.push(y);
        }
        lines.counts.push(n as u32);
        lid += 1;
    }
    lines
}

/// Returns how many lines it found; read them with `result_points` and `result_counts`.
///
/// # Safety
/// Pointers must hold the sizes given: order n_order, th, tone, hit and flat gh×gw, occ oh×ow, win 5.
#[no_mangle]
pub unsafe extern "C" fn flow_all(
    order: *const i32, n_order: u32, th: *const f64, tone: *const f64, hit: *const u8, flat: *const u8, gh: u32, gw: u32,
    occ: *mut i32, oh: u32, ow: u32, win: *const f64,
    h: f64, lo: f64, smin: f64, smax: f64, cell: f64, aspect: f64, min_len: u32, maxlen: u32,
) -> u32 {
    let cells = (gh * gw) as usize;
    let w = slice::from_raw_parts(win, 5);
    let field = Field {
        th: grid(th, gh, gw),
        tone: grid(tone, gh, gw),
        hit: slice::from_raw_parts(hit, cells),
        flat: slice::from_raw_parts(flat, cells),
        win: [w[0], w[1], w[2], w[3], w[4]],
        aspect,
        lo,
    };
    let mut occupancy = Occupancy {
        cells: slice::from_raw_parts_mut(occ, (oh * ow) as usize),
        h: oh as usize,
        w: ow as usize,
        cell,
        aspect,
    };
    let params = FlowParams { h, smin, smax, min_len: min_len as usize, maxlen: maxlen as usize };
    let lines = flow_all_impl(slice::from_raw_parts(order, n_order as usize), &field, &mut occupancy, &params);
    let count = lines.counts.len() as u32;
    RESULT.with(|r| *r.borrow_mut() = lines);
    count
}

// ------------------------------------------------------------------ streamlines (strata)

/// Strata's streamlines: step along (vx, vy), stop on another line's cell or our own trail.
pub fn flow_ortho_impl(seeds: &[f64], vx: Grid, vy: Grid, cells: usize, flow_len: usize) -> Lines {
    let n = vx.h;
    let mut owner = vec![-1i64; cells * cells];
    let h = 0.5 / n as f64;
    let mut out = Lines::default();
    let mut buf: Vec<(f64, f64)> = Vec::with_capacity(flow_len + 1);
    let cf = cells as f64;
    for i in 0..seeds.len() / 2 {
        let (mut x, mut y) = (seeds[2 * i], seeds[2 * i + 1]);
        let (mut cx, mut cy) = ((x * cf) as usize, (y * cf) as usize);
        if owner[cy * cells + cx] != -1 {
            continue;
        }
        owner[cy * cells + cx] = i as i64;
        buf.clear();
        buf.push((x, y));
        for _ in 0..flow_len {
            let gi = ((y * n as f64) as usize).min(n - 1);
            let gj = ((x * n as f64) as usize).min(n - 1);
            x += vx.at(gi, gj) * h * 2.0;
            y += vy.at(gi, gj) * h * 2.0;
            if !(0.0 <= x && x < 1.0 && 0.0 <= y && y < 1.0) {
                break;
            }
            let (ncx, ncy) = ((x * cf) as usize, (y * cf) as usize);
            if ncx != cx || ncy != cy {
                if owner[ncy * cells + ncx] != -1 {
                    break;
                }
                cx = ncx;
                cy = ncy;
                owner[cy * cells + cx] = i as i64;
            }
            buf.push((x, y));
        }
        if buf.len() > 4 {
            for &(px, py) in &buf {
                out.points.push(px);
                out.points.push(py);
            }
            out.counts.push(buf.len() as u32);
        }
    }
    out
}

/// Returns how many lines it found; read them with `result_points` and `result_counts`.
///
/// # Safety
/// Pointers must hold the sizes given: seeds n_seeds×2, vx and vy n×n.
#[no_mangle]
pub unsafe extern "C" fn flow_ortho(seeds: *const f64, n_seeds: u32, vx: *const f64, vy: *const f64, n: u32, cells: u32, flow_len: u32) -> u32 {
    let lines = flow_ortho_impl(
        slice::from_raw_parts(seeds, 2 * n_seeds as usize), grid(vx, n, n), grid(vy, n, n), cells as usize, flow_len as usize,
    );
    let count = lines.counts.len() as u32;
    RESULT.with(|r| *r.borrow_mut() = lines);
    count
}

// ------------------------------------------------------------------ simplify

/// Douglas-Peucker with segment distance (the same vertices as skimage's approximate_polygon). Marks the
/// points to keep.
pub fn simplify_impl(xy: &[f64], tol: f64, keep: &mut [u8]) {
    let n = keep.len();
    keep.fill(if n < 3 { 1 } else { 0 });
    if n < 3 {
        return;
    }
    keep[0] = 1;
    keep[n - 1] = 1;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        let (ax, ay, bx, by) = (xy[2 * a], xy[2 * a + 1], xy[2 * b], xy[2 * b + 1]);
        let (dx, dy) = (bx - ax, by - ay);
        let l = (dx * dx + dy * dy).sqrt();
        let (mut best, mut bi) = (-1.0, 0usize);
        for i in a + 1..b {
            let (px, py) = (xy[2 * i], xy[2 * i + 1]);
            let d = if (px - ax) * dx + (py - ay) * dy > 0.0 && (bx - px) * dx + (by - py) * dy > 0.0 {
                (dy * px - dx * py + bx * ay - by * ax).abs() / l
            } else {
                (px - ax).hypot(py - ay).min((px - bx).hypot(py - by))
            };
            if d > best {
                best = d;
                bi = i;
            }
        }
        if best > tol {
            keep[bi] = 1;
            stack.push((a, bi));
            stack.push((bi, b));
        }
    }
}

/// # Safety
/// `xy` must hold n×2 values and `keep` n bytes.
#[no_mangle]
pub unsafe extern "C" fn simplify(xy: *const f64, n: u32, tol: f64, keep: *mut u8) {
    simplify_impl(slice::from_raw_parts(xy, 2 * n as usize), tol, slice::from_raw_parts_mut(keep, n as usize));
}
