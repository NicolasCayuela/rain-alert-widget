//! Radar pictures: reflectivity around a place, how the rain moves, colours.
use crate::engine::Spell;
use std::sync::Arc;

/// The two scales in use, as map zoom levels: 400 m per pixel around the place, 1.6 km for the country.
pub const FINE: u8 = 8;
pub const WIDE: u8 = 6;
/// The pictures of the last hour, counted back from the newest.
pub const HOUR: [usize; 7] = [0, 1, 2, 3, 4, 5, 6];
/// Enough of them to tell how a front moves.
pub const FEW: [usize; 3] = [0, 1, 3];
/// Side of the area kept, in pixels. The place is at its centre.
pub const SIDE: usize = 1024;
/// Echoes weaker than this rarely reach the ground (dBZ).
pub const RAIN: u8 = 15;

#[derive(Clone)]
pub struct Frame {
    pub t: i64,
    /// How much older than `t` what it shows really is, in seconds.
    late: i64,
    /// Empty when there is no rain at all, which is most of the time and then costs no memory.
    dbz: Arc<Vec<u8>>,
}

impl Frame {
    pub fn new(t: i64, dbz: Vec<u8>) -> Frame {
        let calm = dbz.iter().filter(|d| **d >= RAIN).count() < 25;
        Frame { t, late: 0, dbz: Arc::new(if calm { vec![] } else { dbz }) }
    }
    /// A picture without any rain.
    pub fn dry(t: i64) -> Frame {
        Frame { t, late: 0, dbz: Arc::new(vec![]) }
    }
    /// When the rain was like this.
    pub fn seen(&self) -> i64 {
        self.t - self.late
    }
    pub fn late(self, by: i64) -> Frame {
        Frame { late: by, ..self }
    }
    pub fn calm(&self) -> bool {
        self.dbz.is_empty()
    }
    pub fn at(&self, x: i64, y: i64) -> u8 {
        let s = SIDE as i64;
        if self.calm() || x < 0 || y < 0 || x >= s || y >= s { 0 } else { self.dbz[(y * s + x) as usize] }
    }
    /// Whether both are the very same picture.
    pub fn is(&self, o: &Frame) -> bool {
        self.t == o.t && Arc::ptr_eq(&self.dbz, &o.dbz)
    }
    /// The echoes without the steps between the cells of the radar, `FINER` to a dBZ.
    pub fn soft(&self) -> Vec<u8> {
        if self.calm() {
            return vec![];
        }
        // Mostly itself, with a little of two on either side, across and then down: small cores stay.
        const W: [u16; 5] = [1, 4, 6, 4, 1];
        let mut a = vec![0u8; SIDE * SIDE];
        for (row, from) in a.chunks_exact_mut(SIDE).zip(self.dbz.chunks_exact(SIDE)).filter(|r| r.1.iter().any(|d| *d > 0)) {
            for (o, w) in row[2..].iter_mut().zip(from.windows(5)) {
                *o = (w.iter().zip(W).map(|(d, k)| (*d as u16).min(255 / FINER) * FINER * k).sum::<u16>() / 16) as u8;
            }
        }
        let mut out = a.clone();
        for y in 2..SIDE - 2 {
            let rows: [&[u8]; 5] = std::array::from_fn(|k| &a[(y + k - 2) * SIDE..][..SIDE]);
            for (x, o) in out[y * SIDE..][..SIDE].iter_mut().enumerate() {
                *o = (rows.iter().zip(W).map(|(r, k)| r[x] as u16 * k).sum::<u16>() / 16) as u8;
            }
        }
        out
    }
}

/// The rain at a moment between two pictures, or after the last one. Every part follows its own motion,
/// and grows or fades on the way.
pub struct Film<'a> {
    /// Softened echoes before the moment, and after it if there are any.
    pub from: &'a [u8],
    pub to: Option<&'a [u8]>,
    /// Tens of minutes since the one and until the other.
    pub since: f32,
    pub until: f32,
    pub flow: Option<&'a Flow>,
}
impl Film<'_> {
    /// Premultiplied BGRA, `w` by `h`, around the place, `step` pixels of the radar apart.
    pub fn develop(&self, w: usize, h: usize, step: f32) -> Vec<u8> {
        let table: Vec<[f32; 4]> = (0..256).map(|d| shade(d as f32 / FINER as f32)).collect();
        let g = self.echoes(w, h, step);
        let at = |x: usize, y: usize| g[y * w + x];
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            // The light comes from the upper left, and what is dense stands out.
            let (up, down, over) = (y.saturating_sub(2), (y + 2).min(h - 1), y.saturating_sub(4));
            for x in 0..w {
                let own = table[at(x, y).clamp(0.0, 255.0) as usize];
                let under = table[at(x.saturating_sub(3), over).clamp(0.0, 255.0) as usize][3] * 0.38;
                if own[3] + under < 0.004 {
                    out.extend_from_slice(&[0; 4]);
                    continue;
                }
                let slope = (at((x + 2).min(w - 1), down) - at(x.saturating_sub(2), up)) / FINER as f32;
                let light = (slope * 0.022).clamp(-0.30, 0.26);
                let a = own[3];
                let lit = |c: f32| if light > 0.0 { c + (a - c) * light } else { c * (1.0 + light) };
                let all = a + under * (1.0 - a);
                out.extend([lit(own[0]), lit(own[1]), lit(own[2]), all].map(|c| (c * 255.0) as u8));
            }
        }
        out
    }
    /// How strong the rain is, `FINER` to a dBZ.
    fn echoes(&self, w: usize, h: usize, step: f32) -> Vec<f32> {
        const TILE: usize = 16;
        let mid = SIDE as f32 / 2.0;
        let place = |i: usize, n: usize| mid + (i as f32 - n as f32 / 2.0 + 0.5) * step;
        // Where it comes from, where it goes and how it grows. This changes little from one point to the next.
        let (tw, th) = (w / TILE + 2, h / TILE + 2);
        let ways: Vec<[f32; 5]> = (0..tw * th).map(|i| self.flow.map_or([0.0; 5], |f| {
            let p = (place(i % tw * TILE, w), place(i / tw * TILE, h));
            let (a, b) = (f.back(p, self.since), f.back(p, -self.until));
            [a.0 - p.0, a.1 - p.1, b.0 - p.0, b.1 - p.1, f.at(a.0, a.1)[2]]
        })).collect();
        let pick = |g: &[u8], x: f32, y: f32| -> f32 {
            if !(x >= 0.0 && y >= 0.0 && x < SIDE as f32 - 1.0 && y < SIDE as f32 - 1.0) {
                return 0.0;
            }
            let (i, j) = (x as usize, y as usize);
            let (a, b, p) = (x - i as f32, y - j as f32, j * SIDE + i);
            let (t, u) = (&g[p..p + 2], &g[p + SIDE..p + SIDE + 2]);
            (t[0] as f32 * (1.0 - a) + t[1] as f32 * a) * (1.0 - b) + (u[0] as f32 * (1.0 - a) + u[1] as f32 * a) * b
        };
        let share = self.since / (self.since + self.until).max(1e-6);
        // What is foretold gets vaguer.
        let blur = if self.to.is_none() { (REACHES * 0.4 * self.since.max(0.0).powf(0.8)).min(8.0) } else { 0.0 };
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let (j, b) = (y / TILE, (y % TILE) as f32 / TILE as f32);
            let py = place(y, h);
            for x in 0..w {
                let (i, a) = (x / TILE, (x % TILE) as f32 / TILE as f32);
                let n = [&ways[j * tw + i], &ways[j * tw + i + 1], &ways[(j + 1) * tw + i], &ways[(j + 1) * tw + i + 1]];
                let v: [f32; 5] = std::array::from_fn(|k| (n[0][k] * (1.0 - a) + n[1][k] * a) * (1.0 - b) + (n[2][k] * (1.0 - a) + n[3][k] * a) * b);
                let px = place(x, w);
                let (sx, sy) = (px + v[0], py + v[1]);
                let mut d = if self.from.is_empty() { 0.0 } else { pick(self.from, sx, sy) };
                match self.to {
                    Some(g) => {
                        let e = if g.is_empty() { 0.0 } else { pick(g, px + v[2], py + v[3]) };
                        d += (e - d) * share;
                    }
                    None if d > 0.0 => d += v[4] * self.since * 0.5 * FINER as f32,
                    None => {}
                }
                out.push(d);
            }
        }
        // Close up, the cells of the radar would show as facets.
        let r = ((blur * 0.4).max(0.6) / step).round() as usize;
        if r > 0 {
            for _ in 0..2 {
                out = spread(&spread(&out, w, r), h, r);
            }
        }
        out
    }
}
/// The mean of `r` on either side along the rows, with rows and columns swapped in the result.
fn spread(g: &[f32], w: usize, r: usize) -> Vec<f32> {
    let h = g.len() / w;
    let mut out = vec![0.0; g.len()];
    for (y, row) in g.chunks_exact(w).enumerate() {
        let get = |x: isize| row[x.clamp(0, w as isize - 1) as usize];
        let r = r as isize;
        let mut sum: f32 = (-r..=r).map(get).sum();
        for x in 0..w {
            out[x * h + y] = sum / (2 * r + 1) as f32;
            sum += get(x as isize + r + 1) - get(x as isize - r);
        }
    }
    out
}

/// Pixels on the world map, with tiles of 256.
pub fn world(lat: f64, lon: f64, zoom: u8) -> (f64, f64) {
    let n = 256.0 * 2f64.powi(zoom as i32);
    ((lon + 180.0) / 360.0 * n, (1.0 - lat.to_radians().tan().asinh() / std::f64::consts::PI) / 2.0 * n)
}
/// The place at a point of that map.
pub fn place_at(x: f64, y: f64, zoom: u8) -> (f64, f64) {
    let n = 256.0 * 2f64.powi(zoom as i32);
    ((std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees().clamp(-85.0, 85.0), (x / n * 360.0 - 180.0).clamp(-180.0, 180.0))
}
/// Top left corner of the area kept.
pub fn origin(lat: f64, lon: f64, scale: u8) -> (i64, i64) {
    let (x, y) = world(lat, lon, scale);
    (x.round() as i64 - SIDE as i64 / 2, y.round() as i64 - SIDE as i64 / 2)
}
/// Kilometres per pixel.
pub fn km(lat: f64, zoom: u8) -> f32 {
    40075.0 * lat.to_radians().cos() as f32 / (256u32 << zoom) as f32
}

/// RainViewer's "Universal Blue", as they publish it: one colour for each dBZ from 15 on.
const PALETTE: [u32; 51] = [
    0x88ddee, 0x6cd1eb, 0x51c5e8, 0x36bae5, 0x1baee2, 0x00a3e0, 0x009ad5, 0x0091ca, 0x0088bf, 0x007fb4, 0x0077aa, 0x0070a3, 0x00699c,
    0x006295, 0x005b8e, 0x005588, 0x005180, 0x004e78, 0x004a70, 0x004768, 0xffee00, 0xffe000, 0xffd200, 0xffc500, 0xffb700, 0xffaa00,
    0xff9f00, 0xff9500, 0xff8b00, 0xff8100, 0xff4400, 0xf23600, 0xe62800, 0xd91b00, 0xcd0d00, 0xc10000, 0xa80000, 0x8f0000, 0x760000,
    0x5d0000, 0xffaaff, 0xff9fff, 0xff95ff, 0xff8bff, 0xff81ff, 0xff77ff, 0xff6cff, 0xff62ff, 0xff58ff, 0xff4eff, 0xffffff,
];

/// Echoes too weak to get anyone wet.
pub const TRACE: u8 = 8;

pub fn dbz(r: u8, g: u8, b: u8, a: u8) -> u8 {
    if a < 40 {
        return 0;
    }
    let p = [r as i32, g as i32, b as i32];
    // Beige and grey.
    if p[0] >= p[2] && p[0] - p[1] < 40 && p[0].max(p[1]) - p[2] < 100 && p[0] < 245 {
        return TRACE;
    }
    let far = |c: u32| (0..3).map(|i| (p[i] - (c >> (16 - 8 * i) & 255) as i32).pow(2)).sum::<i32>();
    (15..).zip(PALETTE).min_by_key(|c| far(c.1)).map_or(0, |c| c.0)
}

/// Steps to a dBZ in what is painted: whole ones would show as terraces.
const FINER: u16 = 4;

/// Our own colours, readable on a dark map. Premultiplied BGRA, up to 1.
fn shade(d: f32) -> [f32; 4] {
    const R: [(f32, [f32; 4]); 9] = [
        (0.0, [90., 150., 200., 0.0]), (8.0, [120., 170., 210., 0.17]), (15.0, [110., 205., 250., 0.50]), (23.0, [45., 145., 250., 0.76]),
        (29.0, [55., 90., 240., 0.85]), (33.0, [50., 190., 190., 0.88]), (37.0, [250., 215., 70., 0.91]), (44.0, [255., 115., 40., 0.93]), (52.0, [230., 30., 65., 0.95]),
    ];
    let d = d.clamp(0.0, 52.0);
    let i = R.windows(2).position(|w| d <= w[1].0).unwrap_or(R.len() - 2);
    let t = (d - R[i].0) / (R[i + 1].0 - R[i].0);
    let m = |k: usize| R[i].1[k] + (R[i + 1].1[k] - R[i].1[k]) * t;
    let a = m(3);
    [m(2) * a / 255.0, m(1) * a / 255.0, m(0) * a / 255.0, a]
}

const CELL: usize = 4;
const REACH: i32 = 14;

/// The rain only, `CELL` times smaller.
fn reduced(f: &Frame) -> Vec<f32> {
    let n = SIDE / CELL;
    let mut v = vec![0f32; n * n];
    for (y, row) in f.dbz.chunks_exact(SIDE).enumerate() {
        for (x, d) in row.iter().enumerate().filter(|(_, d)| **d >= RAIN) {
            v[(y / CELL) * n + x / CELL] += *d as f32;
        }
    }
    v
}

/// How far the rain moves in ten minutes, in pixels; `None` when there is nothing to follow.
pub fn motion(frames: &[Frame]) -> Option<(f32, f32)> {
    let last = &frames[frames.len().saturating_sub(4)..];
    // A calm picture in between has nothing to compare with.
    let first = last.iter().rposition(Frame::calm).map_or(0, |i| i + 1);
    let last = &last[first..];
    let pairs: Vec<_> = (1..last.len()).filter(|&i| (300..=900).contains(&(last[i].t - last[i - 1].t))).collect();
    if pairs.is_empty() {
        return None;
    }
    let n = SIDE / CELL;
    let g: Vec<Vec<f32>> = last.iter().map(reduced).collect();
    if g[g.len() - 1].iter().filter(|v| **v > 0.0).count() < 25 {
        return None;
    }
    // Normalised correlation over the part both pictures share.
    let score = |dx: i32, dy: i32| -> f32 {
        let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
        for &i in &pairs {
            let (a, b) = (&g[i - 1], &g[i]);
            for y in dy.max(0)..(n as i32 + dy.min(0)) {
                let l = (n as i32 - dx.abs()) as usize;
                let sb = y as usize * n + dx.max(0) as usize;
                let sa = (y - dy) as usize * n + (-dx).max(0) as usize;
                let (mut p, mut q, mut r) = (0f32, 0f32, 0f32);
                for (u, v) in a[sa..sa + l].iter().zip(&b[sb..sb + l]) {
                    p += u * v;
                    q += u * u;
                    r += v * v;
                }
                ab += p as f64;
                aa += q as f64;
                bb += r as f64;
            }
        }
        if aa * bb > 0.0 { (ab / (aa * bb).sqrt()) as f32 } else { 0.0 }
    };
    let mut best = (0f32, 0, 0);
    for dy in -REACH..=REACH {
        for dx in -REACH..=REACH {
            let s = score(dx, dy);
            if s > best.0 {
                best = (s, dx, dy);
            }
        }
    }
    let (s, dx, dy) = best;
    // On the rim of the search the real answer lies outside.
    if s < 0.35 || dx.abs() == REACH || dy.abs() == REACH {
        return None;
    }
    let c = CELL as f32;
    Some(refine(&last[0], &last[last.len() - 1], (dx as f32 * c, dy as f32 * c)))
}

/// Settle the motion to the pixel over the longest time available, which divides the error by as much.
fn refine(a: &Frame, b: &Frame, v: (f32, f32)) -> (f32, f32) {
    let k = (b.t - a.t) as f32 / 600.0;
    let (x0, y0) = ((v.0 * k).round() as i64, (v.1 * k).round() as i64);
    let c = SIDE as i64;
    let val = |d: u8| if d >= RAIN { d as f32 } else { 0.0 };
    let mut best = (0.0f32, v);
    for dy in y0 - 12..=y0 + 12 {
        for dx in x0 - 12..=x0 + 12 {
            let (mut p, mut q, mut r) = (0f32, 0f32, 0f32);
            for y in (0.max(-dy)..c.min(c - dy)).step_by(5) {
                for x in (0.max(-dx)..c.min(c - dx)).step_by(5) {
                    let u = val(a.dbz[(y * c + x) as usize]);
                    let w = val(b.dbz[((y + dy) * c + x + dx) as usize]);
                    p += u * w;
                    q += u * u;
                    r += w * w;
                }
            }
            let s = if q * r > 0.0 { p / (q * r).sqrt() } else { 0.0 };
            if s > best.0 {
                best = (s, (dx as f32 / k, dy as f32 / k));
            }
        }
    }
    if best.0 > 0.35 { best.1 } else { v }
}

/// How the rain moves around the place, spot by spot, and whether it is growing. A single motion for
/// the whole picture is wrong by several kilometres after an hour where the wind turns.
#[derive(Clone, Debug)]
pub struct Flow {
    /// Over the whole picture, in pixels in ten minutes.
    pub mean: (f32, f32),
    /// East, south, and dBZ gained in ten minutes, on a grid of `NODES` by `NODES`.
    grid: Option<Arc<Vec<[f32; 3]>>>,
}
impl From<(f32, f32)> for Flow {
    fn from(mean: (f32, f32)) -> Flow {
        Flow { mean, grid: None }
    }
}
/// Pixels between two nodes.
const NODE: usize = 128;
const NODES: usize = SIDE / NODE + 1;
/// Reach of what a node looks at, in cells of the reduced picture, and how far from the mean it may be.
const LOOK: i32 = 32;
const STRAY: i32 = 6;
/// Cells beyond the edge that a motion can reach.
const PAD: i32 = REACH + STRAY + 1;

impl Flow {
    /// From the last pictures. `None` when there is nothing to follow.
    pub fn new(frames: &[Frame]) -> Option<Flow> {
        let mean = motion(frames)?;
        let l = &frames[frames.len().saturating_sub(4)..];
        let l = &l[l.iter().rposition(Frame::calm).map_or(0, |i| i + 1)..];
        let n = SIDE / CELL;
        let small: Vec<Vec<f32>> = l.iter().map(reduced).collect();
        let pairs: Vec<_> = (1..l.len()).filter(|&i| (300..=900).contains(&(l[i].t - l[i - 1].t))).collect();
        let weight: Vec<f32> = (-LOOK..=LOOK).map(|d| 1.0 - d.abs() as f32 / (LOOK + 1) as f32).collect();
        let c = CELL as f32;
        let (mx, my) = ((mean.0 / c).round() as i32, (mean.1 / c).round() as i32);
        let get = |g: &[f32], x: i32, y: i32| if x < 0 || y < 0 || x >= n as i32 || y >= n as i32 { 0.0 } else { g[y as usize * n + x as usize] };
        // The squares of the earlier pictures, weighted around every cell and a little beyond the edges:
        // across first, then down.
        let wide = n + 2 * PAD as usize;
        let mut across = vec![0f32; wide * n];
        for (p, q) in (0..n * n).map(|p| (p, pairs.iter().map(|&i| small[i - 1][p] * small[i - 1][p]).sum::<f32>())).filter(|q| q.1 > 0.0) {
            for (d, w) in weight.iter().enumerate() {
                let x = (p % n) as i32 + d as i32 - LOOK + PAD;
                if (0..wide as i32).contains(&x) {
                    across[p / n * wide + x as usize] += w * q;
                }
            }
        }
        let mut squares = vec![0f32; wide * wide];
        for (y, row) in across.chunks_exact(wide).enumerate().filter(|r| r.1.iter().any(|v| *v > 0.0)) {
            for (d, w) in weight.iter().enumerate() {
                let y = y as i32 + d as i32 - LOOK + PAD;
                if (0..wide as i32).contains(&y) {
                    squares[y as usize * wide..][..wide].iter_mut().zip(row).for_each(|(a, b)| *a += w * b);
                }
            }
        }
        let mut grid = Vec::with_capacity(NODES * NODES);
        for node in 0..NODES * NODES {
            let (cx, cy) = (((node % NODES) * NODE / CELL) as i32, ((node / NODES) * NODE / CELL) as i32);
            // The later pictures around the node, without what is dry.
            let mut later = vec![];
            for (k, &i) in pairs.iter().enumerate() {
                for y in -LOOK..=LOOK {
                    for x in -LOOK..=LOOK {
                        let v = get(&small[i], cx + x, cy + y);
                        if v > 0.0 {
                            later.push((k, cx + x, cy + y, v * weight[(x + LOOK) as usize] * weight[(y + LOOK) as usize], v));
                        }
                    }
                }
            }
            if later.len() < 40 {
                grid.push([mean.0, mean.1, 0.0]);
                continue;
            }
            let bb: f32 = later.iter().map(|q| q.3 * q.4).sum();
            let side = (2 * STRAY + 1) as usize;
            let score: Vec<f32> = (0..side * side).map(|s| {
                let (ox, oy) = ((s % side) as i32 - STRAY, (s / side) as i32 - STRAY);
                let (dx, dy) = (mx + ox, my + oy);
                let ab: f32 = later.iter().map(|q| q.3 * get(&small[pairs[q.0] - 1], q.1 - dx, q.2 - dy)).sum();
                let aa = squares[(cy - dy + PAD) as usize * wide + (cx - dx + PAD) as usize];
                // Close to what the rest of the rain does, unless there is a good reason.
                if aa > 0.0 { ab / (aa * bb).sqrt() - 0.0008 * (ox * ox + oy * oy) as f32 } else { 0.0 }
            }).collect();
            let top = (0..score.len()).max_by(|a, b| score[*a].total_cmp(&score[*b])).unwrap_or(0);
            let (x, y) = (top % side, top / side);
            if score[top] < 0.3 || x == 0 || y == 0 || x == side - 1 || y == side - 1 {
                grid.push([mean.0, mean.1, 0.0]);
                continue;
            }
            // The top of the curve lies between two cells.
            let between = |l: f32, r: f32| {
                let d = l - 2.0 * score[top] + r;
                if d < -1e-6 { ((l - r) / (2.0 * d)).clamp(-0.5, 0.5) } else { 0.0 }
            };
            let (fx, fy) = (between(score[top - 1], score[top + 1]), between(score[top - side], score[top + side]));
            grid.push([((mx + x as i32 - STRAY) as f32 + fx) * c, ((my + y as i32 - STRAY) as f32 + fy) * c, 0.0]);
        }
        let mut flow = Flow { mean, grid: Some(Arc::new(grid.clone())) };
        if let [.., a, _, b] = l {
            if b.t - a.t == 1200 {
                for (node, g) in grid.iter_mut().enumerate() {
                    g[2] = growth(a, b, ((node % NODES * NODE) as i64, (node / NODES * NODE) as i64), (g[0], g[1]));
                }
                flow.grid = Some(Arc::new(grid));
            }
        }
        Some(flow)
    }
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let Some(g) = &self.grid else { return [self.mean.0, self.mean.1, 0.0] };
        let end = (NODES - 1) as f32;
        let (x, y) = ((x / NODE as f32).clamp(0.0, end), (y / NODE as f32).clamp(0.0, end));
        let (i, j) = ((x as usize).min(NODES - 2), (y as usize).min(NODES - 2));
        let (u, v) = (x - i as f32, y - j as f32);
        let q = |i: usize, j: usize| g[j * NODES + i];
        let (a, b, c, d) = (q(i, j), q(i + 1, j), q(i, j + 1), q(i + 1, j + 1));
        [0, 1, 2].map(|k| (a[k] * (1.0 - u) + b[k] * u) * (1.0 - v) + (c[k] * (1.0 - u) + d[k] * u) * v)
    }
    /// Where what is over a point was `k` pictures before, or will be if that is negative.
    pub fn back(&self, (mut x, mut y): (f32, f32), k: f32) -> (f32, f32) {
        let steps = if self.grid.is_some() { (k.abs() * 2.0).ceil().max(1.0) } else { 1.0 };
        for _ in 0..steps as usize {
            let v = self.at(x, y);
            (x, y) = (x - v[0] * k / steps, y - v[1] * k / steps);
        }
        (x, y)
    }
}
/// How much stronger the rain around a point gets in ten minutes, followed along its way for twenty.
fn growth(a: &Frame, b: &Frame, (cx, cy): (i64, i64), v: (f32, f32)) -> f32 {
    let (dx, dy) = ((v.0 * 2.0).round() as i64, (v.1 * 2.0).round() as i64);
    let (mut sum, mut all) = (0.0, 0.0);
    for y in (-60..=60i64).step_by(5) {
        for x in (-60..=60i64).step_by(5) {
            let w = (-((x * x + y * y) as f32) / 1800.0).exp();
            let (p, q) = (a.at(cx + x - dx, cy + y - dy) as f32, b.at(cx + x, cy + y) as f32);
            all += w * 0.05;
            if p.max(q) >= RAIN as f32 {
                sum += w * (q - if p >= 10.0 { p } else { 0.0 }).clamp(-15.0, 15.0);
                all += w;
            }
        }
    }
    sum / all / 2.0
}

/// What is expected at `t`, `d` pixels away from the place: how likely rain is, and how strong (dBZ).
/// The further ahead, the wider the area that may turn out to be the right one.
pub fn chance(f: &Frame, v: &Flow, t: i64, d: (f32, f32)) -> (f32, u8) {
    if f.calm() {
        return (0.0, 0);
    }
    let k = ((t - f.t + f.late) as f32 / 600.0).max(0.0);
    let c = SIDE as f32 / 2.0;
    let (x, y) = v.back((c + d.0, c + d.1), k);
    // Growth rarely lasts: count on half of it.
    let gain = v.at(x, y)[2] * k * 0.5;
    let (cx, cy) = (x.round() as i64, y.round() as i64);
    let strong = |x: i64, y: i64| {
        let mut n = [0u8; 9];
        for (i, v) in n.iter_mut().enumerate() {
            *v = f.at(x + i as i64 % 3 - 1, y + i as i64 / 3 - 1);
        }
        n.sort();
        n[4]
    };
    let grown = |d: u8| if d == 0 { 0.0 } else { d as f32 + gain };
    // Growth says whether, never how hard: it would turn a heavy shower into hail.
    let here = strong(cx, cy);
    let s = REACHES * k.powf(0.8);
    if s < 1.0 {
        return ((grown(here) >= WET as f32) as u8 as f32, here);
    }
    let step = (s / 3.0).max(1.0);
    let (mut wet, mut all, mut peak) = (0.0, 0.0, 0.0f32);
    for j in -6..=6 {
        for i in -6..=6 {
            let w = (-((i * i + j * j) as f32) / 18.0).exp();
            let q = f.at((x + i as f32 * step).round() as i64, (y + j as f32 * step).round() as i64);
            all += w;
            if grown(q) >= WET as f32 {
                wet += w;
                peak += w * q as f32;
            }
        }
    }
    // Where the very point is dry, as strong as the rain around it.
    let strength = if here >= WET { here } else if wet > 0.0 { (peak / wet) as u8 } else { here };
    (wet / all, strength)
}

fn level(dbz: u8) -> u8 {
    match dbz { 0..=14 => 1, 15..=27 => 2, 28..=37 => 3, _ => 4 }
}

/// A little above the threshold of the map: weak echoes often dry up before the ground.
const WET: u8 = 18;
/// How uncertain a place is after ten minutes, in pixels. Settled by replaying real pictures.
const REACHES: f32 = 6.0;
/// Rain is expected from here on.
const LIKELY: f32 = 0.5;
/// Whether it rains at `t`, `d` pixels away from the place.
pub fn wet_at(f: &Frame, v: &Flow, t: i64, d: (f32, f32)) -> bool {
    chance(f, v, t, d).0 >= LIKELY
}

/// Whether it falls at the place in this very picture, and whether it does within a kilometre.
pub fn falls(f: &Frame) -> (bool, bool) {
    let c = SIDE as i64 / 2;
    (wet_at(f, &(0.0, 0.0).into(), f.t - f.late, (0.0, 0.0)), (-3..=3).any(|y| (-3..=3).any(|x| f.at(c + x, c + y) >= WET)))
}

/// Whether there is rain close enough to be here within the hour, however fast it moves.
pub fn threat(f: &Frame, lat: f64) -> bool {
    let (c, r) = (SIDE as i64 / 2, (120.0 / km(lat, FINE)) as i64);
    !f.calm() && (-r..=r).step_by(3).flat_map(|y| (-r..=r).step_by(3).map(move |x| (x, y))).filter(|(x, y)| x * x + y * y <= r * r && f.at(c + x, c + y) >= RAIN).nth(4).is_some()
}

/// The first rain over the exact spot in the hour to come, minute by minute.
pub fn spell(f: &Frame, v: &Flow, now: i64) -> Option<Spell> {
    let l: Vec<(f32, u8)> = (0..=78).map(|m| chance(f, v, now + m * 60, (0.0, 0.0))).collect();
    let wet = |m: usize| l[m].0 >= LIKELY;
    let from = (0..=60).find(|m| wet(*m) && wet(m + 1))?;
    // Gaps shorter than three minutes do not count as an end.
    let until = (from + 1..=75).find(|m| !wet(*m) && !wet(m + 1) && !wet(m + 2));
    let during = &l[from..until.unwrap_or(75).max(from + 1)];
    let top = during.iter().map(|q| q.1).max().unwrap_or(RAIN);
    let chance = during.iter().map(|q| q.0).fold(0.0, f32::max);
    Some(Spell { from: now + from as i64 * 60, until: until.map(|m| now + m as i64 * 60), level: level(top).max(2), peak: top, chance })
}

/// The next hour in the shape Météo-France gives it, from the radar alone.
pub fn estimate(f: &Frame, v: &Flow, now: i64) -> Vec<(i64, u8)> {
    (0..12).map(|i| {
        let t = now - now.rem_euclid(300) + i * 300;
        let (likely, dbz) = chance(f, v, t.max(now), (0.0, 0.0));
        (t, if likely >= LIKELY { level(dbz).max(2) } else { 1 })
    }).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    pub km: f32,
    /// Eighths of a turn from north, clockwise.
    pub bearing: usize,
    /// km/h towards the place; negative when the rain moves away.
    pub speed: Option<f32>,
}

/// Echoes that touch each other, as places in the picture.
fn regions(f: &Frame) -> Vec<Vec<usize>> {
    let mut seen: Vec<bool> = f.dbz.iter().map(|d| *d < RAIN).collect();
    let mut out = vec![];
    for i in 0..seen.len() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let mut l = vec![i];
        let mut k = 0;
        while k < l.len() {
            let (x, y) = (l[k] % SIDE, l[k] / SIDE);
            k += 1;
            for q in [(x > 0).then(|| y * SIDE + x - 1), (x + 1 < SIDE).then(|| y * SIDE + x + 1), (y > 0).then(|| (y - 1) * SIDE + x), (y + 1 < SIDE).then(|| (y + 1) * SIDE + x)].into_iter().flatten() {
                if !std::mem::replace(&mut seen[q], true) {
                    l.push(q);
                }
            }
        }
        out.push(l);
    }
    out
}
/// From the place, in pixels, east and south.
fn from_place(p: usize) -> (f32, f32) {
    let c = SIDE as f32 / 2.0;
    ((p % SIDE) as f32 - c, (p / SIDE) as f32 - c)
}
fn closest(l: &[usize]) -> (f32, f32) {
    let far = |d: &(f32, f32)| d.0 * d.0 + d.1 * d.1;
    l.iter().map(|p| from_place(*p)).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or_default()
}
fn towards((dx, dy): (f32, f32), v: Option<(f32, f32)>, km: f32) -> Nearest {
    let r = dx.hypot(dy);
    let bearing = ((dx.atan2(-dy).to_degrees() + 382.5) / 45.0) as usize % 8;
    Nearest { km: r * km, bearing, speed: v.filter(|_| r > 1.0).map(|v| -(v.0 * dx + v.1 * dy) / r * km * 6.0) }
}

/// Rain on its way here, sure or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Approach {
    /// About when it gets here.
    pub at: i64,
    /// Where it is now, and how fast it comes.
    pub near: Nearest,
    pub level: u8,
    /// The strongest echo, in dBZ.
    pub peak: u8,
}
/// Rain that may get here within `ahead` minutes: at least `least` likely at some moment.
pub fn approach(f: &Frame, v: &Flow, lat: f64, now: i64, (least, ahead): (f32, i64)) -> Option<Approach> {
    let l: Vec<(f32, u8)> = (0..=30).map(|m| chance(f, v, now + m * 120, (0.0, 0.0))).collect();
    let first = l.iter().take(ahead as usize / 2 + 1).position(|c| c.0 >= least)?;
    let top = (first..l.len()).max_by(|a, b| l[*a].0.total_cmp(&l[*b].0))?;
    // Between when it can first be here and when it most likely is.
    let at = now + (first + top) as i64 * 60;
    let k = (at - f.t + f.late) as f32 / 600.0;
    let c = SIDE as f32 / 2.0;
    let (x, y) = v.back((c, c), k);
    // It has moved on since the picture.
    let left = ((at - now) as f32 / 600.0 / k.max(0.1)).clamp(0.0, 1.0);
    let mut near = towards(((x - c) * left, (y - c) * left), None, km(lat, FINE));
    near.speed = (at - now >= 120).then(|| near.km / (at - now) as f32 * 3600.0);
    let peak = l[first..=top].iter().map(|c| c.1).max()?;
    Some(Approach { at, near, level: level(peak).max(2), peak })
}

/// The nearest rain within 200 km, from a picture at the fine scale. Specks are left out: far away
/// they are mostly aircraft, wind farms and noise.
pub fn nearest(f: &Frame, v: Option<(f32, f32)>, lat: f64) -> Option<Nearest> {
    let km = km(lat, FINE);
    let l = regions(f).into_iter().filter_map(|l| {
        let d = closest(&l);
        let (r, area) = (d.0.hypot(d.1) * km, l.len() as f32 * km * km);
        (r <= 200.0 && area >= if r < 30.0 { 4.0 } else { 30.0 }).then_some(d)
    });
    l.min_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1))).map(|d| towards(d, v, km))
}

/// A large area of rain, further away than an hour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    /// Of the picture it was seen in.
    pub t: i64,
    pub near: Nearest,
    /// km².
    pub area: f32,
    /// When it would be here if it kept moving as it does.
    pub eta: Option<i64>,
}
/// The large area that comes here first, or else the nearest one, from a picture at the wide scale.
pub fn front(f: &Frame, v: Option<(f32, f32)>, lat: f64) -> Option<Front> {
    let km = km(lat, WIDE);
    let way = v.map_or(0.0, |v| v.0.hypot(v.1));
    regions(f).into_iter().filter(|l| l.len() as f32 * km * km >= 500.0).map(|l| {
        // Slower than 10 km/h, or in more than twelve hours: no telling.
        let eta = v.filter(|_| way * km * 6.0 >= 10.0).and_then(|v| {
            l.iter().filter_map(|p| {
                let (x, y) = from_place(*p);
                let (along, miss) = (-(x * v.0 + y * v.1) / way, (x * v.1 - y * v.0).abs() / way * km);
                (along >= 0.0 && miss <= 15.0).then_some(along / way * 600.0)
            }).min_by(f32::total_cmp)
        }).filter(|s| *s <= 12.0 * 3600.0);
        Front { t: f.t, near: towards(closest(&l), v, km), area: l.len() as f32 * km * km, eta: eta.map(|s| f.t - f.late + s as i64) }
    }).min_by(|a, b| (a.eta.unwrap_or(i64::MAX), a.near.km).partial_cmp(&(b.eta.unwrap_or(i64::MAX), b.near.km)).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|f| f.eta.is_some() || f.near.km <= 700.0)
}

/// How made up showers move, in pixels in ten minutes.
pub const DRIFT: (f32, f32) = (22.0, -7.0);
/// A made up picture: bands of rain from the west, each over the place at a given time and stronger
/// or weaker by so many dBZ.
pub fn shower(t: i64, bands: &[(i64, i32)]) -> Frame {
    let mut g = vec![0u8; SIDE * SIDE];
    for (hit, gain) in bands {
        let k = (t - hit) as f32 / 600.0;
        let (cx, cy) = (512.0 + DRIFT.0 * k - 38.0, 512.0 + DRIFT.1 * k + 10.0);
        let top = if *gain > 0 { 62.0 } else { 54.0 };
        for (p, o) in g.iter_mut().enumerate() {
            let (x, y) = ((p % SIDE) as f32 - cx, (p / SIDE) as f32 - cy);
            let u = x + y * 0.45;
            // Far from the band there is nothing, and most of the picture is far.
            if u.abs() > 70.0 {
                continue;
            }
            let wave = 7.0 * (y * 0.055).sin() + 5.0 * (x * 0.09 + y * 0.031).cos() + 3.0 * (x * 0.21).sin() * (y * 0.17).sin();
            let d = (46.0 + *gain as f32 - (u / 36.0).powi(2) * 30.0 - (y / 150.0).powi(2) * 22.0 + wave).clamp(0.0, top) as u8;
            *o = (*o).max(if d < 6 { 0 } else { d });
        }
    }
    Frame::new(t, g)
}
/// An hour of pictures of a shower that comes over the place in about `minutes`.
pub fn sample(now: i64, minutes: f32) -> Vec<Frame> {
    (0..7).map(|i| shower(now - 200 - (6 - i) * 600, &[(now + (minutes * 60.0) as i64, 0)])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours_to_dbz() {
        assert_eq!(dbz(0, 0, 0, 0), 0);
        assert_eq!(dbz(206, 192, 135, 255), 8);
        assert_eq!(dbz(136, 221, 238, 255), 15);
        assert_eq!(dbz(0, 119, 170, 255), 25);
        // At the limit of what counts as rain, a step matters.
        assert_eq!([dbz(81, 197, 232, 255), dbz(54, 186, 229, 255), dbz(27, 174, 226, 255), dbz(0, 71, 104, 255)], [17, 18, 19, 34]);
        assert_eq!(dbz(255, 68, 0, 255), 45);
    }
    #[test]
    fn follows_and_foresees() {
        let now = 1_800_000_000;
        let f = sample(now, 20.0);
        let v = motion(&f).unwrap();
        assert!((v.0 - 22.0).abs() < 1.0 && (v.1 + 7.0).abs() < 1.0, "{v:?}");
        let e = estimate(&f[6], &v.into(), now);
        let m = (e.iter().find(|p| p.1 >= 2).unwrap().0 - now) / 60;
        assert!((10..=30).contains(&m), "{m}");
    }
    #[test]
    fn calm_weather() {
        let calm = |t| Frame::new(t, vec![0; SIDE * SIDE]);
        assert!(motion(&[]).is_none() && motion(&[calm(0)]).is_none() && motion(&[calm(0), calm(600)]).is_none());
        assert!(calm(0).soft().is_empty() && nearest(&calm(0), None, 48.0).is_none());
        assert!(estimate(&calm(0), &(90.0, 90.0).into(), 100).iter().all(|s| s.1 == 1));
        // Rain that has just appeared, or just gone, cannot be followed.
        let f = sample(1_800_000_000, 0.0);
        assert!(motion(&[calm(f[5].t), f[6].clone()]).is_none() && motion(&[f[5].clone(), calm(f[6].t)]).is_none());
    }
    #[test]
    fn rain_moves_and_changes() {
        // A square that moves east by 40 pixels in ten minutes and gets stronger.
        let at = |x0: usize, d: u8| {
            let mut g = vec![0u8; SIDE * SIDE];
            for y in 480..544 {
                g[y * SIDE + x0..][..64].fill(d);
            }
            Frame::new(0, g).soft()
        };
        let (a, b, v) = (at(460, 20), at(500, 40), Flow::from((40.0, 0.0)));
        let film = |since: f32, to: bool| Film { from: &a, to: to.then_some(&b[..]), since, until: 1.0 - since, flow: Some(&v) }.develop(200, 100, 1.0);
        // Where it is, on the line through the place, and how strong.
        let span = |px: &[u8]| {
            let l: Vec<usize> = (0..200).filter(|x| px[(50 * 200 + x) * 4 + 3] > 100).collect();
            (l[0] as i32 + 412, l[l.len() - 1] as i32 + 412)
        };
        let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() <= 3 && (a.1 - b.1).abs() <= 3;
        assert!(near(span(&film(0.0, true)), (460, 523)) && near(span(&film(0.5, true)), (480, 543)) && near(span(&film(1.0, true)), (500, 563)));
        // Even rain is flat: its colour, and a little shadow behind.
        let is = |px: &[u8], x: usize, d: f32| px[(50 * 200 + x) * 4..][..3].iter().zip(shade(d)).all(|(a, b)| (*a as f32 - b * 255.0).abs() < 2.0);
        assert!(is(&film(0.5, true), 100, 30.0));
        // After the last picture it only moves on. Nothing before, something after: it appears.
        assert!(near(span(&film(1.0, false)), (500, 563)));
        let born = Film { from: &[], to: Some(&b), since: 0.5, until: 0.5, flow: None }.develop(200, 100, 1.0);
        assert!(is(&born, 110, 20.0));
        // Lit on the upper left side, dark on the other. Close up it stays whole.
        let px = film(0.0, true);
        let sum = |x: usize, y: usize| px[(y * 200 + x) * 4..][..4].iter().map(|c| *c as i32).collect::<Vec<_>>();
        let (l, r) = (sum(49, 50), sum(110, 50));
        assert!(l[1] * r[3] > r[1] * l[3], "{l:?} {r:?}");
        let close = Film { from: &a, to: None, since: 0.0, until: 0.0, flow: None }.develop(200, 100, 0.25);
        assert!(is(&close, 100, 20.0));
    }
    #[test]
    fn clouds_coming() {
        let now = 1_800_000_000;
        // A square of 40 pixels, 200 pixels to the west.
        let mut g = vec![0u8; SIDE * SIDE];
        (492..532).for_each(|y| g[y * SIDE + 292..][..40].fill(36));
        let f = Frame::new(now, g);
        let to = |v: (f32, f32), at: i64| approach(&f, &v.into(), 48.0, at, (0.2, 45));
        // 60 pixels in ten minutes: here in about half an hour, less as time goes by.
        let a = to((60.0, 0.0), now).unwrap();
        let km = km(48.0, FINE);
        assert!((a.at - now - 2000).abs() < 300 && a.near.bearing == 6 && (a.near.km - 200.0 * km).abs() < 25.0 * km, "{a:?}");
        assert!((a.near.speed.unwrap() - 360.0 * km).abs() < 5.0, "{a:?}");
        let b = to((60.0, 0.0), now + 600).unwrap();
        assert!((a.at - b.at).abs() < 300 && b.near.km < a.near.km - 40.0 * km, "{b:?}");
        // The other way, past it, or too slow.
        assert!(to((-60.0, 0.0), now).is_none() && to((40.0, 60.0), now).is_none() && to((15.0, 0.0), now).is_none());
    }
    #[test]
    fn spell_over_the_spot() {
        let now = 1_800_000_000;
        // A band 80 pixels wide, 100 pixels west, moving east at 20 pixels in ten minutes.
        let mut g = vec![0u8; SIDE * SIDE];
        for y in 0..SIDE {
            for x in 332..412 {
                g[y * SIDE + x] = 30;
            }
        }
        let f = Frame::new(now, g);
        let s = spell(&f, &(20.0, 0.0).into(), now).unwrap();
        let m = |t: i64| (t - now) / 60;
        assert!((49..=52).contains(&m(s.from)) && s.until.is_none() && s.level == 3, "{} {:?}", m(s.from), s.until.map(m));
        let s = spell(&f, &(60.0, 0.0).into(), now).unwrap();
        assert!((15..=18).contains(&m(s.from)) && (29..=31).contains(&m(s.until.unwrap())), "{} {:?}", m(s.from), s.until.map(m));
        assert!(spell(&f, &(-20.0, 0.0).into(), now).is_none() && spell(&f, &(0.0, 0.0).into(), now).is_none());
    }
    #[test]
    fn nearest_rain() {
        let mut g = vec![0u8; SIDE * SIDE];
        for y in 500..524 {
            for x in 400..412 {
                g[y * SIDE + x] = 30;
            }
        }
        // A speck, closer.
        g[540 * SIDE + 480] = 30;
        g[540 * SIDE + 481] = 30;
        let p = nearest(&Frame::new(0, g), Some((10.0, 0.0)), 48.85).unwrap();
        assert_eq!(p.bearing, 6);
        assert!((38.0..43.0).contains(&p.km) && (23.0..26.0).contains(&p.speed.unwrap()), "{p:?}");
    }
    #[test]
    fn front_from_afar() {
        // A band 100 pixels west, moving east at 5 pixels in ten minutes: here in 200 minutes.
        let mut g = vec![0u8; SIDE * SIDE];
        for y in 300..700 {
            for x in 380..413 {
                g[y * SIDE + x] = 30;
            }
        }
        g[512 * SIDE + 500] = 40;
        let f = Frame::new(0, g);
        let a = front(&f, Some((5.0, 0.0)), 48.85).unwrap();
        assert!((195..=205).contains(&(a.eta.unwrap() / 60)) && a.near.bearing == 6 && (150.0..165.0).contains(&a.near.km), "{a:?}");
        assert!(front(&f, Some((-5.0, 0.0)), 48.85).unwrap().eta.is_none() && front(&f, None, 48.85).unwrap().eta.is_none());
        // Straight north, the band passes by.
        assert!(front(&f, Some((0.0, -5.0)), 48.85).unwrap().eta.is_none());
        assert!(front(&Frame::dry(0), None, 48.85).is_none());
    }
    #[test]
    fn world_edges() {
        // Tiles at the far ends of the map exist, or are at least numbered sanely.
        let (x, y) = world(48.8566, 2.3522, 7);
        assert_eq!(((x / 256.0) as i64, (y / 256.0) as i64), (64, 44));
        assert!((km(48.85, 8) - 0.403).abs() < 0.002);
    }
    /// How the forecasts would have done on radar pictures kept on disk: `HIST=folder cargo test --release
    /// replay -- --ignored --nocapture`. Each is 1280 by 1536 bytes of dBZ, 800 m apart, after a header.
    #[test]
    #[ignore]
    fn replay() {
        let dir = std::env::var("HIST").unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).collect();
        files.sort();
        let all: Vec<(i64, Vec<u8>)> = files.iter().map(|f| (f.file_stem().unwrap().to_str().unwrap().parse().unwrap(), std::fs::read(f).unwrap()[128..].to_vec())).collect();
        let at = |k: usize, x: usize, y: usize| all[k].1[y * 1536 + x] >= WET;
        let cut = |k: usize, x: usize, y: usize| Frame::new(all[k].0, (0..SIDE * SIDE).map(|p| all[k].1[(y + p / SIDE / 2 - 256) * 1536 + x + p % SIDE / 2 - 256]).collect());
        // Before: one motion for all, and the middle one of nine pixels.
        let old = |f: &Frame, v: (f32, f32), m: i64| {
            let k = m as f32 / 10.0;
            let (x, y) = ((512.0 - v.0 * k).round() as i64, (512.0 - v.1 * k).round() as i64);
            let mut n: Vec<u8> = (0..9).map(|i| f.at(x + i % 3 - 1, y + i / 3 - 1)).collect();
            n.sort();
            n[4] >= WET
        };
        // [who][how far ahead]: right, false, rain not foretold.
        let sum = std::sync::Mutex::new([[[0u32; 3]; 3]; 4]);
        let spots: Vec<(usize, usize)> = (0..21).flat_map(|j| (0..28).map(move |i| (256 + i * 36, 256 + j * 36))).collect();
        let took = std::sync::Mutex::new((0u32, 0f64));
        std::thread::scope(|sc| {
            for part in spots.chunks(spots.len().div_ceil(8)) {
                let (sum, took, all, at, cut, old) = (&sum, &took, &all, &at, &cut, &old);
                sc.spawn(move || for &(x, y) in part {
                    for i in 3..all.len() - 4 {
                        // Only where it is dry and rain is not far.
                        if at(i, x, y) || !(0..60).any(|d| at(i, x - d, y)) {
                            continue;
                        }
                        let f: Vec<Frame> = (i - 3..=i).map(|k| cut(k, x, y)).collect();
                        let now = std::time::Instant::now();
                        let Some(v) = Flow::new(&f) else { continue };
                        let ms = now.elapsed().as_secs_f64() * 1000.0;
                        let mut s = sum.lock().unwrap();
                        let mut t = took.lock().unwrap();
                        (t.0, t.1) = (t.0 + 1, t.1 + ms);
                        for k in 1..=3 {
                            let c = chance(&f[3], &v, f[3].t + k as i64 * 600, (0.0, 0.0)).0;
                            let came = (k - 1..=k + 1).any(|q| at(i + q, x, y));
                            for (who, said) in [old(&f[3], v.mean, k as i64 * 10), c >= 0.5, c >= 0.8, c >= 0.95].into_iter().enumerate() {
                                let s = &mut s[who][k - 1];
                                s[0] += (said && came) as u32;
                                s[1] += (said && !came) as u32;
                                s[2] += (!said && at(i + k, x, y)) as u32;
                            }
                        }
                    }
                });
            }
        });
        let t = took.into_inner().unwrap();
        println!("{} forecasts, {:.0} ms each", t.0, t.1 / t.0 as f64);
        for (who, l) in ["before", "likely 0.5", "sure 0.8", "0.95"].iter().zip(sum.into_inner().unwrap()) {
            println!("{who:12}{}", l.map(|s| format!("  false {:4.1} % caught {:3.0} %", 100.0 * s[1] as f32 / (s[0] + s[1]).max(1) as f32, 100.0 * s[0] as f32 / (s[0] + s[2]).max(1) as f32)).concat());
        }
    }
    #[test]
    fn local_motion_and_chance() {
        let now = 1_800_000_000;
        let f = sample(now, 20.0);
        let v = Flow::new(&f).unwrap();
        // Wherever there is rain to follow, it moves the same way.
        let g = v.at(420.0, 512.0);
        assert!((g[0] - DRIFT.0).abs() < 4.0 && (g[1] - DRIFT.1).abs() < 4.0, "{g:?}");
        let c = |m: i64| chance(&f[6], &v, now + m * 60, (0.0, 0.0)).0;
        assert!(c(0) < 0.2 && c(25) > 0.6 && c(70) < 0.3, "{} {} {}", c(0), c(25), c(70));
        assert_eq!(chance(&Frame::dry(now), &v, now, (0.0, 0.0)), (0.0, 0));
    }
}
