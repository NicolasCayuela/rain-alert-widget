//! The European radar picture: OPERA CIRRUS, highest echo over every square kilometre, every 5 minutes.
//! EUMETNET, CC BY 4.0. The files are tiled TIFFs, of which only the header and the tiles around the
//! place are fetched.
use crate::radar::{km, origin, SIDE};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Bytes `from..to` of a link: the status and the body. Called from several threads at once.
pub type Get<'a> = &'a (dyn Fn(&str, u64, u64) -> Result<(u16, Vec<u8>), String> + Sync);

/// Rain around a place, on the same pixels as the other radar pictures.
pub struct Grid {
    /// `SIDE` by `SIDE`, 0 where it is dry or where no radar looks.
    pub dbz: Vec<u8>,
    /// Whether a radar looks at the place itself.
    pub covered: bool,
}

/// The original and its backup.
const HOSTS: [&str; 2] = ["https://s3.r1.cloud.eumetsat.int/openradar-24h", "https://object-store.os-api.cci1.ecmwf.int/openradar-24h-backup"];
/// Seconds between two pictures there, and between two of ours.
const STEP: i64 = 300;
const OURS: i64 = 600;
/// Size of the full picture in pixels of 1 km, and side of its tiles.
const SIZE: (u32, u32) = (3800, 4400);
const TILE: usize = 512;
/// Two numbers of 4 bytes per pixel: dBZ and quality.
const RAW: usize = TILE * TILE * 8;
/// The tables of all scales end before 6 KB. The second try is for a day when they no longer do.
const HEADS: [u64; 2] = [8 << 10, 64 << 10];
/// Unneeded bytes that are cheaper to read than to ask around.
const GAP: u64 = 24 << 10;
const MOST: u64 = 7 << 20;
const AT_ONCE: usize = 6;
/// In our tiles of one byte per pixel: no radar looks here.
const BLIND: u8 = 255;

/// The pictures of the last half hour, oldest first, without the times in `have` (which has to be about
/// the same place and scale). A caller that keeps half an hour of them gets a single new one each time.
/// An older picture that fails is left out, without the newest one it is an error.
pub fn frames(get: Get, lat: f64, lon: f64, zoom: u8, have: &[i64], now: i64) -> Result<Vec<(i64, Grid)>, String> {
    if !(lat.abs() < 85.0 && lon.abs() <= 180.0 && zoom <= 12) {
        return Err("no such place".into());
    }
    // The coarsest scale that is not much coarser than our pixels. Overviews keep one pixel in so many.
    let scale = [8, 4, 2].into_iter().find(|s| *s as f32 <= 1.9 * km(lat, zoom)).unwrap_or(1);
    let map = Map::new(lat, lon, zoom, scale);
    if map.tiles.is_empty() {
        return Err("outside the European radars".into());
    }
    let mut why = String::new();
    for host in HOSTS {
        match from(get, host, &map, have, now) {
            Ok(v) => return Ok(v),
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn from(get: Get, host: &str, map: &Map, have: &[i64], now: i64) -> Result<Vec<(i64, Grid)>, String> {
    // None is there before it is 5 minutes old.
    let first = (now - STEP).div_euclid(STEP) * STEP;
    let mut found = None;
    for t in (0..7).map(|k| first - k * STEP) {
        if have.contains(&t) {
            found = Some((t, None));
        } else if let Some(p) = header(get, host, t, map.scale)? {
            found = Some((t, Some(p)));
        } else {
            continue;
        }
        break;
    }
    let (newest, head) = found.ok_or("no recent picture")?;
    let older: Vec<i64> = (1..4).map(|k| newest - k * OURS).filter(|t| !have.contains(t)).collect();
    let mut pictures = each(&older, |t| Some((*t, header(get, host, *t, map.scale).ok()??)));
    pictures.push(head.map(|h| (newest, h)));
    let mut pictures: Vec<(i64, Table)> = pictures.into_iter().flatten().collect();
    pictures.sort_by_key(|p| p.0);

    let parts: Vec<_> = pictures.iter().flat_map(|(t, table)| spans(table, &map.tiles).into_iter().map(move |s| (*t, table, s))).collect();
    let got = each(&parts, |(t, table, s)| {
        let body = bytes(get, &link(host, *t), s.from, s.to)?.ok_or("picture gone")?;
        s.tiles.iter().map(|&i| {
            let (at, n) = table[i];
            let from = (at - s.from) as usize;
            let packed = body.get(from..from + n as usize).ok_or("tile cut short")?;
            Ok((*t, i, tile(packed)?))
        }).collect::<Result<Vec<_>, String>>()
    });
    let mut out = vec![];
    for (t, table) in &pictures {
        let mut mine: Vec<Option<Tile>> = (0..table.len()).map(|_| None).collect();
        let (mut n, mut why) = (0, "a request was lost".to_string());
        for r in &got {
            match r {
                Ok(v) => for (_, i, x) in v.iter().filter(|x| x.0 == *t) {
                    mine[*i] = Some(x.clone());
                    n += 1;
                },
                Err(e) => why = e.clone(),
            }
        }
        // Tiles of zero bytes are allowed: nothing to see there.
        if n == map.tiles.iter().filter(|i| table[**i].1 > 0).count() {
            out.push((*t, map.grid(&mine)));
        } else if *t == newest {
            return Err(why);
        }
    }
    Ok(out)
}

/// Runs `f` on a few threads. The results come in any order.
fn each<T: Sync, R: Send>(jobs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || std::iter::from_fn(|| jobs.get(next.fetch_add(1, Ordering::Relaxed))).map(&f).collect::<Vec<R>>();
    if jobs.len() < 2 {
        return work();
    }
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..jobs.len().min(AT_ONCE)).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

/// Year, month, day, hour and minute of a time in seconds.
fn date(t: i64) -> (i64, i64, i64, i64, i64) {
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Howard Hinnant's calendar, in which a year starts in March.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1, s / 3600, s / 60 % 60)
}
fn link(host: &str, t: i64) -> String {
    let (y, m, d, h, min) = date(t);
    format!("{host}/{y:04}/{m:02}/{d:02}/OPERA/COMP/OPERA@{y:04}{m:02}{d:02}T{h:02}{min:02}@0@DBZH.tiff")
}

/// `None` when there is no such file.
fn bytes(get: Get, url: &str, from: u64, to: u64) -> Result<Option<Vec<u8>>, String> {
    let (status, mut body) = get(url, from, to)?;
    match status {
        206 => Ok(Some(body)),
        // The whole file: somebody on the way does not know about ranges.
        200 => {
            body.truncate(to as usize);
            Ok(Some(body.split_off(body.len().min(from as usize))))
        }
        403 | 404 => Ok(None),
        s => Err(format!("status {s}")),
    }
}

/// Where the tiles are: offset and length.
type Table = Vec<(u64, u64)>;

fn header(get: Get, host: &str, t: i64, scale: u32) -> Result<Option<Table>, String> {
    let mut why = "";
    for n in HEADS {
        let Some(b) = bytes(get, &link(host, t), 0, n)? else { return Ok(None) };
        match table(&b, scale) {
            Ok(v) => return Ok(Some(v)),
            Err(e) => why = e,
        }
    }
    Err(why.into())
}

/// Finds the tiles of a scale. Only the exact layout of this product is accepted.
fn table(b: &[u8], scale: u32) -> Result<Table, &'static str> {
    const CUT: &str = "header cut short";
    let long = |i: usize| Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?));
    let short = |i: usize| Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?));
    if b.get(..4) != Some(b"II*\0") {
        return Err("not a TIFF");
    }
    let size = (SIZE.0 / scale, SIZE.1 / scale);
    let mut at = long(4).ok_or(CUT)? as usize;
    // The first one is the full picture, the overviews follow.
    for level in 0..8 {
        if at == 0 {
            break;
        }
        let n = short(at).ok_or(CUT)? as usize;
        let entries = b.get(at + 2..at + 2 + 12 * n).ok_or(CUT)?;
        let values = |tag: u16| -> Option<Vec<u32>> {
            let i = entries.chunks_exact(12).position(|e| e[..2] == tag.to_le_bytes())?;
            let e = at + 2 + 12 * i;
            let (wide, count) = (match short(e + 2)? { 3 => 2, 4 => 4, _ => return None }, long(e + 4)? as usize);
            if count > 4096 {
                return None;
            }
            let start = if count * wide <= 4 { e + 8 } else { long(e + 8)? as usize };
            (0..count).map(|k| if wide == 2 { short(start + 2 * k).map(u32::from) } else { long(start + 4 * k) }).collect()
        };
        let is = |tag, v: &[u32]| values(tag).as_deref() == Some(v);
        if level == 0 && !(is(256, &[SIZE.0]) && is(257, &[SIZE.1])) {
            return Err("another map");
        }
        if is(256, &[size.0]) && is(257, &[size.1]) {
            // Bits, zlib, two numbers per pixel side by side, no predictor, floats.
            let known = [(258, &[32u32, 32][..]), (259, &[8]), (277, &[2]), (284, &[1]), (317, &[1]), (322, &[TILE as u32]), (323, &[TILE as u32]), (339, &[3, 3])];
            if !known.iter().all(|(t, v)| is(*t, v)) {
                return Err("another format");
            }
            let (at, n) = (values(324).ok_or(CUT)?, values(325).ok_or(CUT)?);
            let tiles = size.0.div_ceil(TILE as u32) * size.1.div_ceil(TILE as u32);
            if at.len() != tiles as usize || n.len() != at.len() || n.iter().any(|n| *n as usize > RAW + RAW / 8) {
                return Err("odd tiles");
            }
            return Ok(at.into_iter().zip(n).map(|(a, n)| (a as u64, n as u64)).collect());
        }
        at = long(at + 2 + 12 * n).ok_or(CUT)? as usize;
    }
    Err("scale missing")
}

/// A piece of the file with some of the tiles in it.
struct Span {
    from: u64,
    to: u64,
    tiles: Vec<usize>,
}
fn spans(table: &Table, tiles: &[usize]) -> Vec<Span> {
    let mut want: Vec<_> = tiles.iter().map(|&i| (table[i].0, table[i].0 + table[i].1, i)).filter(|w| w.1 > w.0).collect();
    want.sort_unstable();
    let mut out: Vec<Span> = vec![];
    for (from, to, i) in want {
        match out.last_mut() {
            Some(s) if from <= s.to + GAP && to.max(s.to) - s.from <= MOST => {
                s.to = s.to.max(to);
                s.tiles.push(i);
            }
            _ => out.push(Span { from, to, tiles: vec![i] }),
        }
    }
    out
}

/// One byte per pixel.
#[derive(Clone)]
struct Tile(Vec<u8>);

fn tile(packed: &[u8]) -> Result<Tile, String> {
    let raw = fdeflate::decompress_to_vec_bounded(packed, RAW).map_err(|_| "damaged tile")?;
    if raw.len() != RAW {
        return Err("tile of another size".into());
    }
    let float = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    // Dry is not a number here, and -8888000 in the HDF5 files. Both end up as 0.
    let dbz = raw.chunks_exact(8).map(float).map(|v| if v < -9e6 { BLIND } else { v.round().clamp(0.0, 100.0) as u8 }).collect();
    Ok(Tile(dbz))
}

/// The map of the pictures: Lambert's azimuthal equal-area projection of the ellipsoid.
struct Laea {
    /// Sine and cosine of the latitude in the middle, on the sphere of the same area.
    mid: (f64, f64),
    qp: f64,
    radius: f64,
    d: f64,
}
const E2: f64 = 0.006_694_379_990_141_317;

fn authalic(sin: f64) -> f64 {
    let e = E2.sqrt();
    (1.0 - E2) * (sin / (1.0 - E2 * sin * sin) + (e * sin).atanh() / e)
}
impl Laea {
    fn new() -> Laea {
        let (sin, cos) = 55f64.to_radians().sin_cos();
        let qp = authalic(1.0);
        let radius = 6_378_137.0 * (qp / 2.0).sqrt();
        let s = authalic(sin) / qp;
        let mid = (s, (1.0 - s * s).sqrt());
        Laea { mid, qp, radius, d: 6_378_137.0 * cos / (1.0 - E2 * sin * sin).sqrt() / (radius * mid.1) }
    }
    /// Sine and cosine of a latitude on that sphere.
    fn lat(&self, lat: f64) -> (f64, f64) {
        let s = authalic(lat.to_radians().sin()) / self.qp;
        (s, (1.0 - s * s).max(0.0).sqrt())
    }
    fn lon(&self, lon: f64) -> (f64, f64) {
        (lon - 10.0).to_radians().sin_cos()
    }
    /// Column and row in the full picture, whole numbers being the edges of pixels.
    fn pixel(&self, lat: (f64, f64), lon: (f64, f64)) -> (f64, f64) {
        let b = self.radius * (2.0 / (1.0 + self.mid.0 * lat.0 + self.mid.1 * lat.1 * lon.1)).sqrt();
        let x = b * self.d * lat.1 * lon.0;
        let y = b / self.d * (self.mid.1 * lat.0 - self.mid.0 * lat.1 * lon.1);
        ((1_950_000.0 + x) / 1000.0, (2_100_000.0 - y) / 1000.0)
    }
}

/// For every pixel of ours, the one of theirs.
struct Map {
    scale: u32,
    /// Tile times `TILE` squared, plus the position in it. `u32::MAX` outside of the picture.
    from: Vec<u32>,
    /// The tiles needed, and the one with the place and where in it.
    tiles: Vec<usize>,
    place: Option<(usize, usize)>,
}
impl Map {
    fn new(lat: f64, lon: f64, zoom: u8, scale: u32) -> Map {
        let p = Laea::new();
        let (x0, y0) = origin(lat, lon, zoom);
        let n = (256u64 << zoom) as f64;
        let lons: Vec<_> = (0..SIDE).map(|x| p.lon((x0 as f64 + x as f64 + 0.5) / n * 360.0 - 180.0)).collect();
        let (w, h, s) = ((SIZE.0 / scale) as usize, (SIZE.1 / scale) as usize, scale as f64);
        let mut from = Vec::with_capacity(SIDE * SIDE);
        let mut used = vec![false; w.div_ceil(TILE) * h.div_ceil(TILE)];
        for y in 0..SIDE {
            let lat = p.lat((std::f64::consts::PI * (1.0 - 2.0 * (y0 as f64 + y as f64 + 0.5) / n)).sinh().atan().to_degrees());
            from.extend(lons.iter().map(|lon| {
                let (x, y) = p.pixel(lat, *lon);
                // An overview keeps the upper left pixel out of `scale` by `scale`.
                let (x, y) = (((x - 0.5) / s + 0.5).floor(), ((y - 0.5) / s + 0.5).floor());
                if !(x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64) {
                    return u32::MAX;
                }
                let (x, y) = (x as usize, y as usize);
                let t = y / TILE * w.div_ceil(TILE) + x / TILE;
                used[t] = true;
                (t * TILE * TILE + y % TILE * TILE + x % TILE) as u32
            }));
        }
        let place = from[SIDE / 2 * SIDE + SIDE / 2];
        Map {
            scale,
            from,
            tiles: (0..used.len()).filter(|i| used[*i]).collect(),
            place: (place != u32::MAX).then_some((place as usize / (TILE * TILE), place as usize % (TILE * TILE))),
        }
    }
    fn grid(&self, tiles: &[Option<Tile>]) -> Grid {
        let at = |i: u32| tiles.get(i as usize / (TILE * TILE)).and_then(Option::as_ref).map_or(BLIND, |t| t.0[i as usize % (TILE * TILE)]);
        Grid {
            dbz: self.from.iter().map(|i| match at(*i) { BLIND => 0, d => d }).collect(),
            covered: self.place.is_some_and(|(t, i)| at((t * TILE * TILE + i) as u32) != BLIND),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const PARIS: (f64, f64) = (48.8566, 2.3522);
    /// 2026-12-26 20:36 UTC, in between two pictures.
    const NOW: i64 = 1_798_317_360;

    #[test]
    fn projection() {
        let p = Laea::new();
        for (lat, lon, x, y) in [
            (67.0228327624372, -39.5357864125034, 0.0, 0.0), (67.6210371071631, 57.8119647501499, 3800.0, 0.0),
            (31.7462153182675, -10.4345768386404, 0.0, 4400.0), (31.987650276733, 29.421038635578, 3800.0, 4400.0), (55.0, 10.0, 1950.0, 2100.0),
        ] {
            let q = p.pixel(p.lat(lat), p.lon(lon));
            assert!((q.0 - x).abs() < 1e-3 && (q.1 - y).abs() < 1e-3, "{q:?} instead of {x} {y}");
        }
    }

    #[test]
    fn links() {
        assert_eq!(link("h", NOW), "h/2026/12/26/OPERA/COMP/OPERA@20261226T2036@0@DBZH.tiff");
        assert_eq!((date(0), date(951_782_400)), ((1970, 1, 1, 0, 0), (2000, 2, 29, 0, 0)));
    }

    /// A file with the full picture and the overview of 2 km. All tiles share the same bytes, in which
    /// the dBZ is the column modulo 64; dry on the first row and blind on the second.
    fn tiff() -> Vec<u8> {
        let mut raw = Vec::with_capacity(RAW);
        for i in 0..TILE * TILE {
            let v = match i / TILE { 0 => f32::NAN, 1 => -9_999_000.0, _ => (i % 64) as f32 };
            raw.extend(v.to_le_bytes().into_iter().chain(0.5f32.to_le_bytes()));
        }
        let packed = fdeflate::compress_to_vec(&raw);
        let mut b = b"II*\0\x08\0\0\0".to_vec();
        for (w, h, last) in [(3800u32, 4400u32, false), (1900, 2200, true)] {
            let n = w.div_ceil(512) * h.div_ceil(512);
            let start = b.len() as u32;
            let tables = start + 2 + 12 * 12 + 4;
            let next = tables + 8 * n;
            let tags = [(256, 1, w), (257, 1, h), (258, 2, 32 | 32 << 16), (259, 1, 8), (277, 1, 2), (284, 1, 1), (317, 1, 1),
                (322, 1, 512), (323, 1, 512), (324, n, tables), (325, n, tables + 4 * n), (339, 2, 3 | 3 << 16)];
            b.extend((tags.len() as u16).to_le_bytes());
            for (tag, count, v) in tags {
                b.extend((tag as u16).to_le_bytes());
                b.extend(if tag == 324 || tag == 325 { 4u16 } else { 3 }.to_le_bytes());
                b.extend((count as u32).to_le_bytes());
                b.extend((v as u32).to_le_bytes());
            }
            b.extend(if last { 0 } else { next }.to_le_bytes());
            b.extend((0..n).flat_map(|_| 8192u32.to_le_bytes()));
            b.extend((0..n).flat_map(|_| (packed.len() as u32).to_le_bytes()));
        }
        b.resize(8192, 0);
        b.extend(packed);
        b
    }
    fn part(b: &[u8], from: u64, to: u64) -> Vec<u8> {
        b[(from as usize).min(b.len())..(to as usize).min(b.len())].to_vec()
    }

    #[test]
    fn made_up_picture() {
        let b = tiff();
        let asked = Mutex::new(vec![]);
        let get = |url: &str, from: u64, to: u64| {
            asked.lock().unwrap().push(url[url.len() - 17..url.len() - 12].to_string());
            // The one of 20:30 is not there yet.
            Ok(if url.contains("T2030") { (404, vec![]) } else { (206, part(&b, from, to)) })
        };
        let v = frames(&get, PARIS.0, PARIS.1, 8, &[], NOW).unwrap();
        let newest = NOW / 300 * 300 - 600;
        assert_eq!(v.iter().map(|f| f.0).collect::<Vec<_>>(), [3, 2, 1, 0].map(|k| newest - k * 600));
        assert!(v.iter().all(|f| f.1.dbz.len() == SIDE * SIDE && f.1.covered));
        let p = Laea::new();
        let at = p.pixel(p.lat(PARIS.0), p.lon(PARIS.1));
        assert!((v[0].1.dbz[SIDE / 2 * SIDE + SIDE / 2] as f64 - (at.0.floor() as usize % 512 % 64) as f64).abs() <= 1.0);
        // With the picture ten minutes later only that one is missing, and nothing right away.
        let have: Vec<i64> = v.iter().map(|f| f.0).collect();
        assert_eq!(frames(&get, PARIS.0, PARIS.1, 8, &have, NOW + 300).unwrap().iter().map(|f| f.0).collect::<Vec<_>>(), [newest + 600]);
        asked.lock().unwrap().clear();
        assert!(frames(&get, PARIS.0, PARIS.1, 8, &have, NOW).unwrap().is_empty());
        assert_eq!(asked.lock().unwrap().len(), 1);
        // The wider scale, from a server that sends all of it.
        let get = |_: &str, _: u64, _: u64| Ok((200, b.clone()));
        assert_eq!(frames(&get, PARIS.0, PARIS.1, 6, &[], NOW).unwrap().len(), 4);
        assert!(frames(&get, 0.0, -120.0, 8, &[], NOW).is_err() && frames(&get, f64::NAN, 0.0, 8, &[], NOW).is_err());
    }

    #[test]
    fn cut_and_hostile() {
        let b = tiff();
        for n in 0..1044 {
            assert!(table(&b[..n], 2).is_err());
        }
        for n in [0, 700, 8192, 8200, b.len() - 1] {
            assert!(frames(&|_: &str, x, y| Ok((206, part(&b[..n], x, y))), 48.0, 2.0, 8, &[], NOW).is_err());
        }
        // Any byte of the header may be anything, and the packed data too.
        for i in 0..1500 {
            for v in [0, 1, 0x7f, 0xff] {
                let mut c = b[..8192].to_vec();
                c[i] = v;
                for scale in [1, 2, 4] {
                    if let Ok(t) = table(&c, scale) {
                        spans(&t, &(0..t.len()).collect::<Vec<_>>());
                    }
                }
            }
        }
        let packed = &b[8192..];
        for i in (0..packed.len()).step_by(packed.len() / 40) {
            let mut c = packed.to_vec();
            c[i] ^= 0x55;
            let _ = tile(&c);
        }
        assert!(tile(&fdeflate::compress_to_vec(&vec![0; RAW + 8])).is_err());
        assert!(tile(&fdeflate::compress_to_vec(&vec![0; RAW - 8])).is_err());
        // An older picture may be missing, the newest one may not.
        let newest = link(HOSTS[0], NOW / 300 * 300 - 300);
        let get = |url: &str, x, y| if url == newest { Ok((206, part(&b, x, y))) } else { Err("down".to_string()) };
        assert_eq!(frames(&get, 48.0, 2.0, 8, &[], NOW).unwrap().len(), 1);
        assert_eq!(frames(&|_: &str, _, _| Err("down".into()), 48.0, 2.0, 8, &[], NOW).err().unwrap(), "down");
    }
}
