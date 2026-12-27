//! Rain over Italy, from the radar mosaic of the Italian civil protection (Radar-DPC, CC BY-SA 4.0).
//! The European composite has no data from Italian radars.
use crate::radar::{origin, world, FINE, SIDE};
use serde_json::Value;

type Res<T> = std::result::Result<T, String>;
type Answer = Res<(u16, Vec<u8>)>;

const API: &str = "https://radar-api.protezionecivile.it/";
/// Seconds between two pictures, and how many of them make half an hour.
const STEP: i64 = 600;
const COUNT: i64 = 4;

pub struct Picture {
    /// Unix time in seconds, a multiple of ten minutes.
    pub t: i64,
    /// Whether a radar sees the place itself.
    pub covered: bool,
    /// `SIDE` by `SIDE` at zoom `FINE`. Dry and out of sight are both 0.
    pub dbz: Vec<u8>,
}

/// Whether the place lies on the mosaic. Its corners are out of sight all the same: see `covered`.
pub fn in_reach(lat: f64, lon: f64) -> bool {
    // Far from its meridian the projection means nothing.
    (35.0..=48.0).contains(&lat) && (4.0..=21.0).contains(&lon) && {
        let (x, y) = project(lat, lon, CENTRE);
        (-600e3..600e3).contains(&x) && (-750e3..650e3).contains(&y)
    }
}

/// The pictures of the last half hour, oldest first, without those whose time is in `held`.
/// `get` takes a link, `post` a link and a JSON text; both give the status and the body.
pub fn recent(lat: f64, lon: f64, held: &[i64], get: impl Fn(&str) -> Answer, post: impl Fn(&str, &str) -> Answer) -> Res<Vec<Picture>> {
    if !in_reach(lat, lon) {
        return Err("italy: out of reach".into());
    }
    let v = json(get(&format!("{API}findLastProductByType?type=SRI"))?)?;
    let last = v["lastProducts"][0]["time"].as_i64().filter(|t| (1..1 << 45).contains(t)).ok_or("italy: unexpected answer")? / 1000;
    let (mut out, mut failed) = (vec![], None);
    for t in (0..COUNT).rev().map(|k| (last / STEP - k) * STEP).filter(|t| !held.contains(t)) {
        // One picture missing is no reason to go without the others.
        match fetch(t, &get, &post).and_then(|b| read_tiff(&b)).and_then(|r| resample(&r, lat, lon)) {
            Ok((covered, dbz)) => out.push(Picture { t, covered, dbz }),
            Err(e) => failed = Some(e),
        }
    }
    failed.filter(|_| out.is_empty()).map_or(Ok(out), Err)
}

fn json((status, body): (u16, Vec<u8>)) -> Res<Value> {
    if status != 200 {
        return Err(format!("italy: HTTP {status}"));
    }
    serde_json::from_slice(&body).map_err(|_| "italy: unexpected answer".into())
}

/// The file of one time. Its link is signed and good for five minutes, so it is used at once.
fn fetch(t: i64, get: &impl Fn(&str) -> Answer, post: &impl Fn(&str, &str) -> Answer) -> Res<Vec<u8>> {
    let v = json(post(&format!("{API}downloadProduct"), &format!(r#"{{"productType":"SRI","productDate":{}}}"#, t * 1000))?)?;
    let url = v["url"].as_str().filter(|u| u.starts_with("https://")).ok_or("italy: unexpected answer")?;
    let (status, body) = get(url)?;
    if status == 200 { Ok(body) } else { Err(format!("italy: file: HTTP {status}")) }
}

/// A grid of numbers as a GeoTIFF gives it.
pub struct Raster {
    pub w: usize,
    pub h: usize,
    /// Row by row from the north.
    pub v: Vec<f32>,
    /// Outer corner of the first cell, and the size of a cell, in metres.
    pub corner: (f64, f64),
    pub cell: (f64, f64),
    /// The numbers of the projection, in the order of the file: here latitude and longitude of its centre.
    pub centre: (f64, f64),
}

/// Reads what the mosaic is made of: one band of 32 bit floats in strips, plain or packed with LZW,
/// little endian, on a transverse Mercator grid. Anything else is refused.
pub fn read_tiff(b: &[u8]) -> Res<Raster> {
    tiff(b).ok_or_else(|| "italy: unreadable picture".into())
}

/// More cells than any mosaic of a country at 1 km.
const MOST: usize = 4 << 20;

fn tiff(b: &[u8]) -> Option<Raster> {
    let part = |at: usize, n: usize| b.get(at..at.checked_add(n)?);
    let u16at = |at: usize| Some(u16::from_le_bytes(part(at, 2)?.try_into().ok()?));
    let u32at = |at: usize| Some(u32::from_le_bytes(part(at, 4)?.try_into().ok()?));
    let f64at = |at: usize| Some(f64::from_le_bytes(part(at, 8)?.try_into().ok()?)).filter(|v| v.is_finite());
    if part(0, 4)? != b"II*\0" {
        return None;
    }
    let dir = u32at(4)? as usize;
    let tags = part(dir.checked_add(2)?, u16at(dir)? as usize * 12)?;
    // Type, count, and where the values are: in the entry itself when they fit.
    let tag = |id: u16| {
        let i = tags.chunks_exact(12).position(|e| e[..2] == id.to_le_bytes())?;
        let at = dir + 2 + i * 12;
        let (kind, n) = (u16at(at + 2)?, u32at(at + 4)? as usize);
        let size = match kind { 3 => 2, 4 => 4, 12 => 8, _ => return None };
        let at = if n.checked_mul(size)? <= 4 { at + 8 } else { u32at(at + 8)? as usize };
        part(at, n * size)?;
        Some((kind, n, at))
    };
    let whole = |id: u16, i: usize| match tag(id)? {
        (3, n, at) if i < n => Some(u16at(at + 2 * i)? as usize),
        (4, n, at) if i < n => Some(u32at(at + 4 * i)? as usize),
        _ => None,
    };
    let real = |id: u16, i: usize| tag(id).filter(|t| t.0 == 12 && i < t.1).and_then(|t| f64at(t.2 + 8 * i));
    let (w, h) = (whole(256, 0)?, whole(257, 0)?);
    let plain = [(258, 32), (277, 1), (317, 1), (339, 3)].iter().all(|(id, v)| match whole(*id, 0) {
        // Left out, bands and predictor are 1.
        None => *v == 1 && tag(*id).is_none(),
        Some(got) => got == *v,
    });
    if !plain || w == 0 || h == 0 || w.checked_mul(h)? > MOST {
        return None;
    }
    // The projection: transverse Mercator on WGS 84, in metres, the grid named by the corners of its cells.
    let (_, n, keys) = tag(34735).filter(|t| t.0 == 3)?;
    let key = |id: u16| (1..n / 4).map(|i| keys + 8 * i).find(|at| u16at(*at) == Some(id)).and_then(|at| Some((u16at(at + 2)?, u16at(at + 6)?)));
    let param = |id: u16| key(id).filter(|k| k.0 == 34736).and_then(|k| real(34736, k.1 as usize));
    if [(1025, 1), (2048, 4326), (3075, 1), (3076, 9001)].iter().any(|(id, v)| key(*id) != Some((0, *v))) {
        return None;
    }
    let centre = (param(3081)?, param(3080)?);
    let cell = (real(33550, 0)?, real(33550, 1)?);
    let tie = |i| real(33922, i);
    let corner = (tie(3)? - tie(0)? * cell.0, tie(4)? + tie(1)? * cell.1);
    if !(cell.0 > 0.0 && cell.1 > 0.0 && centre.0.abs() < 90.0 && centre.1.abs() <= 180.0) {
        return None;
    }
    let packed = match whole(259, 0)? { 1 => false, 5 => true, _ => return None };
    let rows = whole(278, 0).unwrap_or(h).clamp(1, h);
    let mut raw = Vec::with_capacity(w * h * 4);
    for i in 0..h.div_ceil(rows) {
        let strip = part(whole(273, i)?, whole(279, i)?)?;
        let want = raw.len() + rows.min(h - i * rows) * w * 4;
        if packed { unpack(strip, &mut raw, want)? } else { raw.extend(strip.get(..want - raw.len())?) }
    }
    let v = raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Some(Raster { w, h, v, corner, cell, centre })
}

/// The LZW of TIFF. Adds to `out` until it is `want` long; `None` if the data ends or breaks before that.
fn unpack(b: &[u8], out: &mut Vec<u8>, want: usize) -> Option<()> {
    const CLEAR: usize = 256;
    // Every entry is a stretch of what is already written: where it starts and how long it is.
    let mut table: Vec<(usize, usize)> = Vec::with_capacity(4096);
    let (mut acc, mut bits, mut input) = (0u32, 0u32, b.iter());
    let mut before: Option<(usize, usize)> = None;
    while out.len() < want {
        // Codes widen one early.
        let width = match 258 + table.len() { 0..=510 => 9, 511..=1022 => 10, 1023..=2046 => 11, _ => 12 };
        while bits < width {
            acc = acc << 8 | *input.next()? as u32;
            bits += 8;
        }
        bits -= width;
        let code = (acc >> bits) as usize & ((1 << width) - 1);
        if code == CLEAR {
            table.clear();
            before = None;
            continue;
        }
        // The entry this code completes: the one before and the byte that follows it.
        if let Some((at, n)) = before.filter(|_| table.len() < 4096 - 258) {
            table.push((at, n + 1));
        }
        let at = out.len();
        if code < CLEAR {
            out.push(code as u8);
        } else {
            // The end mark is refused here too, as it comes too soon.
            let (from, n) = *table.get(code.checked_sub(258)?)?;
            // One by one, since the stretch may run into what is being written.
            for k in from..from + n.min(want - at) {
                out.push(out[k]);
            }
        }
        before = Some((at, out.len() - at));
    }
    Some(())
}

/// Latitude and longitude of the centre of the mosaic.
const CENTRE: (f64, f64) = (42.0, 12.5);

/// Transverse Mercator on WGS 84 (Krüger's series), in metres east and north of the centre.
fn project(lat: f64, lon: f64, centre: (f64, f64)) -> (f64, f64) {
    const F: f64 = 1.0 / 298.257223563;
    const N: f64 = F / (2.0 - F);
    const A: f64 = 6378137.0 / (1.0 + N) * (1.0 + N * N / 4.0 + N * N * N * N / 64.0);
    const S: [f64; 3] = [N / 2.0 - 2.0 / 3.0 * N * N + 5.0 / 16.0 * N * N * N, 13.0 / 48.0 * N * N - 3.0 / 5.0 * N * N * N, 61.0 / 240.0 * N * N * N];
    let on = |lat: f64, l: f64| {
        let e = 2.0 * N.sqrt() / (1.0 + N);
        let s = lat.to_radians().sin();
        let t = (s.atanh() - e * (e * s).atanh()).sinh();
        let (x, y) = ((l.sin() / t.hypot(l.cos())).asinh(), t.atan2(l.cos()));
        let sum = |f: &dyn Fn(f64) -> f64| (0..3).map(|i| S[i] * f(2.0 * (i + 1) as f64)).sum::<f64>();
        (A * (x + sum(&|k| (k * y).cos() * (k * x).sinh())), A * (y + sum(&|k| (k * y).sin() * (k * x).cosh())))
    };
    let (x, y) = on(lat, (lon - centre.1).to_radians());
    (x, y - on(centre.0, 0.0).1)
}

/// Z = 200 R^1.6, from mm/h.
fn dbz(r: f32) -> u8 {
    // Below 0, and not a number, become 0.
    if r > 0.0 { (10.0 * 200f32.log10() + 16.0 * r.log10()).round().clamp(0.0, 70.0) as u8 } else { 0 }
}

/// Whether the place is in sight, and the picture around it, each pixel from the cell its middle is in.
fn resample(r: &Raster, lat: f64, lon: f64) -> Res<(bool, Vec<u8>)> {
    if (r.centre.0 - CENTRE.0).abs() > 1e-6 || (r.centre.1 - CENTRE.1).abs() > 1e-6 {
        return Err("italy: unexpected projection".into());
    }
    let cell = |x: f64, y: f64| {
        let (i, j) = ((x - r.corner.0) / r.cell.0, (r.corner.1 - y) / r.cell.1);
        (i >= 0.0 && j >= 0.0 && i < r.w as f64 && j < r.h as f64).then(|| r.v[j as usize * r.w + i as usize])
    };
    let (x, y) = project(lat, lon, CENTRE);
    let covered = cell(x, y).is_some_and(|v| v >= 0.0);
    // Projected every 16 pixels and drawn straight in between, which is less than two metres off.
    const GAP: usize = 16;
    const N: usize = SIDE / GAP + 1;
    let (ox, oy) = origin(lat, lon, FINE);
    let size = world(0.0, 180.0, FINE).0;
    let nodes: Vec<(f64, f64)> = (0..N * N).map(|k| {
        let (x, y) = (ox as f64 + (k % N * GAP) as f64, oy as f64 + (k / N * GAP) as f64);
        project((std::f64::consts::PI * (1.0 - 2.0 * y / size)).sinh().atan().to_degrees(), x / size * 360.0 - 180.0, CENTRE)
    }).collect();
    let mix = |a: (f64, f64), b: (f64, f64), t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let part = |i: usize| ((i % GAP) as f64 + 0.5) / GAP as f64;
    let mut out = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        let row: Vec<_> = (0..N).map(|i| mix(nodes[y / GAP * N + i], nodes[(y / GAP + 1) * N + i], part(y))).collect();
        out.extend((0..SIDE).map(|x| {
            let (e, n) = mix(row[x / GAP], row[x / GAP + 1], part(x));
            cell(e, n).map_or(0, dbz)
        }));
    }
    Ok((covered, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A small file as the service makes them: `strips` hold one row each.
    fn file(w: u32, strips: &[Vec<u8>], packing: u32) -> Vec<u8> {
        let mut b = b"II*\0\0\0\0\0".to_vec();
        let at: Vec<u32> = strips.iter().map(|s| { let at = b.len() as u32; b.extend(s); at }).collect();
        let sizes = strips.iter().map(|s| s.len() as u32).collect();
        let shorts = |l: &[u16]| l.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let longs = |l: Vec<u32>| l.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let reals = |l: &[f64]| l.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let keys = [1, 1, 0, 6, 1025, 0, 1, 1, 2048, 0, 1, 4326, 3075, 0, 1, 1, 3076, 0, 1, 9001, 3080, 34736, 1, 0, 3081, 34736, 1, 1];
        let tags: Vec<(u16, u16, Vec<u8>)> = vec![
            (256, 4, longs(vec![w])), (257, 4, longs(vec![strips.len() as u32])), (258, 3, shorts(&[32])), (259, 4, longs(vec![packing])),
            (273, 4, longs(at)), (277, 3, shorts(&[1])), (278, 4, longs(vec![1])), (279, 4, longs(sizes)), (339, 3, shorts(&[3])),
            (33550, 12, reals(&[1000.0, 1000.0, 0.0])), (33922, 12, reals(&[0.0, 0.0, 0.0, -600e3, 650e3, 0.0])),
            (34735, 3, shorts(&keys)), (34736, 12, reals(&[12.5, 42.0])),
        ];
        let mut dir = (tags.len() as u16).to_le_bytes().to_vec();
        for (id, kind, v) in tags {
            let n = v.len() as u32 / match kind { 3 => 2, 4 => 4, _ => 8 };
            dir.extend([id, kind].iter().flat_map(|v| v.to_le_bytes()));
            dir.extend(n.to_le_bytes());
            if v.len() <= 4 {
                dir.extend(v.iter().copied().chain([0; 4]).take(4));
            } else {
                dir.extend((b.len() as u32).to_le_bytes());
                b.extend(v);
            }
        }
        let at = b.len() as u32;
        b[4..8].copy_from_slice(&at.to_le_bytes());
        b.extend(dir);
        b
    }
    fn row(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    /// The plainest possible packing: every byte as it is, cleared before the codes widen.
    fn pack(b: &[u8]) -> Vec<u8> {
        let codes = b.chunks(200).flat_map(|c| std::iter::once(256).chain(c.iter().map(|b| *b as u32))).chain([257]);
        let bits: Vec<u8> = codes.flat_map(|c| (0..9).rev().map(move |i| (c >> i & 1) as u8)).collect();
        bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |a, (i, b)| a | b << (7 - i))).collect()
    }

    #[test]
    fn projection() {
        // Snyder's other series, worked out separately, agrees to the decimetre.
        for (lat, lon, x, y) in [(47.0, 8.0, -342227.6, 565448.8), (46.0, 13.5, 77463.2, 444935.3), (45.0, 7.0, -433657.8, 348048.0), (37.0, 14.0, 133521.8, -554073.9)] {
            let p = project(lat, lon, CENTRE);
            assert!((p.0 - x).hypot(p.1 - y) < 0.3, "{lat} {lon}: {p:?}");
        }
        assert!(in_reach(41.9, 12.5) && in_reach(45.46, 9.19) && in_reach(38.12, 13.36));
        assert!(!in_reach(48.85, 2.35) && !in_reach(41.9, -167.5) && !in_reach(f64::NAN, 12.0) && !in_reach(90.0, 12.5));
    }
    #[test]
    fn strength() {
        assert_eq!([-9999.0, 0.0, f32::NAN, 0.01, 1.0, 10.0, 1e6, f32::INFINITY].map(dbz), [0, 0, 0, 0, 23, 39, 70, 70]);
    }
    #[test]
    fn packing() {
        // The example of the TIFF specification, with its end mark.
        let mut out = vec![];
        let b = [0x80, 0x01, 0xE0, 0x40, 0x80, 0x44, 0x08, 0x0C, 0x06, 0x80, 0x80];
        assert_eq!(unpack(&b, &mut out, 9), Some(()));
        assert_eq!(out, [7, 7, 7, 8, 8, 7, 7, 6, 6]);
        // Asked for more than there is, it stops at the end mark.
        assert_eq!(unpack(&b, &mut vec![], 10), None);
    }
    #[test]
    fn pictures() {
        let rows = [vec![-9999.0, 0.0, 2.5], vec![1.0, 0.005, 40.0]];
        let plain = file(3, &rows.iter().map(|r| row(r)).collect::<Vec<_>>(), 1);
        let packed = file(3, &rows.iter().map(|r| pack(&row(r))).collect::<Vec<_>>(), 5);
        for b in [&plain, &packed] {
            let r = read_tiff(b).unwrap();
            assert_eq!((r.w, r.h, r.corner, r.cell, r.centre, r.v), (3, 2, (-600e3, 650e3), (1e3, 1e3), CENTRE, rows.concat()));
            // Cut or spoilt anywhere, it is refused or read, but never brings us down.
            for i in 0..b.len() {
                assert!(read_tiff(&b[..i]).is_err());
                for v in [0, 1, 0x7f, 0xff] {
                    let mut c = b.clone();
                    c[i] = v;
                    let _ = read_tiff(&c);
                }
            }
        }
        // Whatever the corner and the cells, no pixel is looked for outside.
        for (corner, cell) in [((1e300, -1e300), (1e-300, 1e-300)), ((0.0, 0.0), (1e300, 1e300)), ((-600e3, 650e3), (1e3, 1e3))] {
            let r = Raster { w: 3, h: 2, v: rows.concat(), corner, cell, centre: CENTRE };
            assert_eq!(resample(&r, 41.9, 12.5).unwrap().1.len(), SIDE * SIDE);
        }
    }
    #[test]
    fn asking() {
        // The whole mosaic dry, but for one cell with the place in it.
        let (lat, lon) = (41.9, 12.5);
        let (x, y) = project(lat, lon, CENTRE);
        let (i, j) = (((x + 600e3) / 1e3) as usize, ((650e3 - y) / 1e3) as usize);
        let rows: Vec<_> = (0..1400).map(|k| { let mut r = vec![0.0; 1200]; if k == j { r[i] = 10.0 } pack(&row(&r)) }).collect();
        let tif = file(1200, &rows, 5);
        let asked = RefCell::new(vec![]);
        let get = |u: &str| Ok((200, if u.contains("findLast") { br#"{"lastProducts":[{"time":1798317300000}]}"#.to_vec() } else { tif.clone() }));
        let post = |_: &str, b: &str| {
            asked.borrow_mut().push(b.to_string());
            if b.contains("1798315800000") { Ok((500, vec![])) } else { Ok((200, br#"{"url":"https://x/y"}"#.to_vec())) }
        };
        let l = recent(lat, lon, &[1798316400], get, post).unwrap();
        assert_eq!(asked.borrow().len(), 3);
        assert_eq!(l.iter().map(|p| p.t).collect::<Vec<_>>(), [1798315200, 1798317000]);
        let wet: Vec<_> = (0..SIDE * SIDE).filter(|k| l[1].dbz[*k] > 0).map(|k| (k % SIDE, k / SIDE)).collect();
        assert!(l[1].covered && (4..=9).contains(&wet.len()) && wet.iter().all(|(x, y)| x.abs_diff(512) < 4 && y.abs_diff(512) < 4), "{wet:?}");
        let held: Vec<i64> = (0..4).map(|k| 1798317000 - k * 600).collect();
        assert!(recent(lat, lon, &held, get, |_, _| panic!("nothing to ask for")).unwrap().is_empty());
        assert!(recent(lat, lon, &[], |_| Ok((200, b"[]".to_vec())), post).is_err());
        assert!(recent(lat, lon, &[], get, |_, _| Ok((403, vec![]))).is_err());
    }
    #[test]
    #[ignore]
    fn live() {
        for (name, lat, lon) in [("Rome", 41.8933, 12.4829), ("Milan", 45.4642, 9.1896), ("Palermo", 38.1157, 13.3613)] {
            let (from, bytes) = (std::time::Instant::now(), RefCell::new(0));
            let count = |r: Answer| r.inspect(|a| *bytes.borrow_mut() += a.1.len());
            let l = recent(lat, lon, &[], |u| count(crate::http::get(u, &[])), |u, b| count(crate::http::post(u, b))).unwrap();
            println!("{name}: {} bytes, {:?}", bytes.borrow(), from.elapsed());
            for p in &l {
                println!("  {} covered {} wet {} most {:?}", p.t, p.covered, p.dbz.iter().filter(|d| **d >= 15).count(), p.dbz.iter().max());
            }
            assert!(!l.is_empty() && l.iter().all(|p| p.covered && p.t % 600 == 0));
        }
    }
}
