//! Météo-France (rain in the hour, forecasts, warnings, places), RainViewer (radar), IGN (map, addresses),
//! Open-Meteo (the model of the German weather service, as a second opinion), and beyond France BKG (map)
//! and Photon (streets and sights).
use crate::engine::{Place, Quarter};
use crate::{http, italy, opera};
use crate::radar::{self, Frame, SIDE};
use crate::sys::folder;
use serde_json::Value;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// RainViewer shows the rain of five minutes before the time it gives, against both the European and the
/// German radar.
const LATE: i64 = 300;
const MF: &str = "https://webservice.meteofrance.com";
/// Public token of the mobile app, the one the open source meteofrance-api library uses.
const TOKEN: &str = "__Wj7dVSTjV9YGu1guveLyDq0g7S7TfTjaHBTPTpO0kj8__";
type Res<T> = Result<T, String>;

pub enum Rain {
    Reading { name: String, updated: i64, slots: Vec<(i64, u8)> },
    Uncovered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sky {
    Sun,
    Night,
    Part,
    PartNight,
    Cloud,
    Fog,
    Shower,
    Rain,
    Snow,
    Storm,
}

#[derive(Clone, Debug)]
pub struct Hour {
    pub t: i64,
    pub temp: f32,
    pub mm: f32,
    pub snow: bool,
    pub sky: Sky,
    /// Wind and gusts, km/h.
    pub wind: f32,
    pub gust: f32,
}
#[derive(Clone, Debug)]
pub struct Day {
    pub t: i64,
    pub min: f32,
    pub max: f32,
    pub mm: f32,
    pub sky: Sky,
}
#[derive(Clone, Debug)]
pub struct Weather {
    pub temp: Option<f32>,
    pub feels: Option<f32>,
    pub sky: Sky,
    /// As Météo-France words it, in French.
    pub desc: String,
    /// km/h, and where it comes from.
    pub wind: (f32, String),
    pub gust: f32,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
    /// The nearest town.
    pub town: String,
}

pub struct Client;

impl Client {
    /// Servers drop a connection now and then: that is worth a second try.
    fn bytes(&self, url: &str, q: &[(&str, &str)]) -> Res<(u16, Vec<u8>)> {
        http::get(url, q).or_else(|_| {
            std::thread::sleep(Duration::from_millis(700));
            http::get(url, q)
        })
    }
    fn json(&self, url: &str, q: &[(&str, &str)]) -> Res<(u16, Value)> {
        let (s, b) = self.bytes(url, q)?;
        if s >= 500 || s == 429 {
            return Err(format!("HTTP {s}"));
        }
        Ok((s, serde_json::from_slice(&b).map_err(|e| format!("HTTP {s}, {e}"))?))
    }
    fn at(&self, path: &str, lat: f64, lon: f64) -> Res<(u16, Value)> {
        self.json(&format!("{MF}/{path}"), &[("lat", &format!("{lat:.4}")), ("lon", &format!("{lon:.4}")), ("lang", "fr"), ("token", TOKEN)])
    }
    pub fn rain(&self, lat: f64, lon: f64) -> Res<Rain> {
        match self.at("rain", lat, lon)? {
            (200, v) => read_rain(&v),
            (400 | 404, _) => Ok(Rain::Uncovered),
            (s, _) => Err(format!("rain: HTTP {s}")),
        }
    }
    /// The weather, and the department for the warnings.
    pub fn weather(&self, lat: f64, lon: f64, now: i64) -> Res<(Weather, String)> {
        let (s, f) = self.at("forecast", lat, lon)?;
        if s != 200 {
            return Err(format!("forecast: HTTP {s}"));
        }
        // Without a measure the forecast for this hour will do.
        let obs = self.at("v2/observation", lat, lon).map_or(Value::Null, |r| r.1);
        Ok((read_weather(&f, &obs, now), f["position"]["dept"].as_str().unwrap_or("").into()))
    }
    /// The next hours by quarter, from a model that owes nothing to Météo-France, and from AROME, its finest.
    pub fn model(&self, lat: f64, lon: f64) -> Res<[Vec<Quarter>; 2]> {
        let (a, o) = (format!("{lat:.4}"), format!("{lon:.4}"));
        let q = [("latitude", a.as_str()), ("longitude", &o), ("minutely_15", "precipitation,snowfall,weather_code"), ("models", "icon_seamless,meteofrance_arome_france_hd_15min"), ("forecast_minutely_15", "56"), ("timeformat", "unixtime")];
        let (s, v) = self.json("https://api.open-meteo.com/v1/forecast", &q)?;
        if s != 200 {
            return Err(format!("model: HTTP {s}"));
        }
        Ok(read_models(&v))
    }
    /// How likely rain is in the next two hours, every five minutes, from the radar of the German weather
    /// service and its own forecast. `None` out of its reach.
    pub fn nowcast(&self, lat: f64, lon: f64, now: i64) -> Res<Option<Vec<(i64, f32)>>> {
        if !in_reach(lat, lon) {
            return Ok(None);
        }
        let (a, o, t) = (format!("{lat:.3}"), format!("{lon:.3}"), crate::sys::iso(now));
        let (s, v) = self.json("https://api.brightsky.dev/radar", &[("lat", &a), ("lon", &o), ("distance", "12000"), ("format", "plain"), ("date", &t)])?;
        if s != 200 {
            return Err(format!("nowcast: HTTP {s}"));
        }
        Ok(Some(read_nowcast(&v, now)))
    }
    /// Phenomena under a yellow (2), orange (3) or red (4) warning, worst first.
    pub fn warnings(&self, dept: &str) -> Res<Vec<(usize, u8)>> {
        let (s, v) = self.json(&format!("{MF}/v3/warning/currentphenomenons"), &[("domain", dept), ("depth", "0"), ("token", TOKEN)])?;
        if s != 200 {
            return Err(format!("warnings: HTTP {s}"));
        }
        Ok(read_warnings(&v))
    }
    /// In France, towns from Météo-France, then exact spots from the national address base: streets,
    /// campuses, sights. In the rest of Europe, towns.
    pub fn places(&self, q: &str) -> Res<Vec<Place>> {
        let (towns, spots, abroad) = std::thread::scope(|sc| {
            let t = sc.spawn(|| self.towns(q));
            let a = sc.spawn(|| self.towns_abroad(q));
            let s = self.spots(q);
            (t.join().unwrap_or(Err("places: panic".into())), s, a.join().unwrap_or(Err("places: panic".into())))
        });
        if let (Err(e), Err(_), Err(_)) = (&towns, &spots, &abroad) {
            return Err(e.clone());
        }
        let (home, others) = towns.unwrap_or_default();
        // Météo-France knows the towns of Europe too, under fewer names.
        Ok(join(q, blend(q, home, spots.unwrap_or_default()), abroad.unwrap_or(others).into_iter().map(|p| (p, true)).collect()))
    }
    fn towns_abroad(&self, q: &str) -> Res<Vec<Place>> {
        let (s, v) = self.json("https://geocoding-api.open-meteo.com/v1/search", &[("name", q), ("count", "10"), ("language", language())])?;
        if s != 200 {
            return Err(format!("geocoder: HTTP {s}"));
        }
        Ok(read_towns_abroad(&v))
    }
    /// The streets and sights of the rest of Europe on top of what has been found, from OpenStreetMap.
    /// This server is run for free and shuts out whoever asks a lot: once per search and only if it is
    /// needed, without a second try, and after a refusal not for a while.
    pub fn further(&self, q: &str, found: Vec<Place>) -> Vec<Place> {
        static AGAIN: AtomicI64 = AtomicI64::new(0);
        let now = crate::sys::unix_now();
        if now < AGAIN.load(Ordering::Relaxed) {
            return found;
        }
        let r = http::get("https://photon.komoot.io/api/", &[("q", q), ("lang", language()), ("limit", "10"), ("bbox", "-32,27,45,72")]);
        match r.and_then(|(s, b)| if s == 200 { serde_json::from_slice(&b).map_err(|e| e.to_string()) } else { Err(format!("HTTP {s}")) }) {
            Ok(v) => join(q, found, read_abroad(&v)),
            Err(e) => {
                AGAIN.store(now + 900, Ordering::Relaxed);
                crate::sys::log(&format!("photon: {e}"));
                found
            }
        }
    }
    fn spots(&self, q: &str) -> Res<Vec<Place>> {
        let (s, v) = self.json("https://data.geopf.fr/geocodage/search", &[("q", q), ("index", "poi,address"), ("limit", "8")])?;
        if s != 200 {
            return Err(format!("geocoder: HTTP {s}"));
        }
        Ok(read_spots(&v))
    }
    fn towns(&self, q: &str) -> Res<(Vec<Place>, Vec<Place>)> {
        let (s, v) = self.json(&format!("{MF}/places"), &[("q", q), ("lang", "fr"), ("token", TOKEN)])?;
        if s != 200 {
            return Err(format!("places: HTTP {s}"));
        }
        Ok((read_places(&v), read_others(&v)))
    }
    /// The pictures of the last hour; those in `have` are not fetched again. `back`: which ones, counted
    /// from the newest, which comes first.
    pub fn radar(&self, lat: f64, lon: f64, scale: u8, have: &[Frame], back: &[usize]) -> Res<Vec<Frame>> {
        let (s, v) = self.json("https://api.rainviewer.com/public/weather-maps.json", &[])?;
        let host = v["host"].as_str().filter(|_| s == 200).ok_or(format!("radar: HTTP {s}"))?;
        let past = v["radar"]["past"].as_array().ok_or("radar: unexpected answer")?;
        let o = radar::origin(lat, lon, scale);
        // Smoothing eats a tenth to a third of the rain, and the odds were fitted on raw pictures.
        let smooth = u8::from(scale != radar::FINE);
        let mut out = vec![];
        let mut first = true;
        // The newest first: it tells whether the others are worth a look.
        for f in back.iter().filter_map(|b| past.iter().rev().nth(*b)) {
            let (Some(t), Some(path)) = (f["time"].as_i64(), f["path"].as_str()) else { continue };
            if let Some(f) = have.iter().find(|f| f.t == t) {
                out.push(f.clone());
                continue;
            }
            let mut grid = vec![0u8; SIDE * SIDE];
            let (z, newest) = (scale - 1, out.is_empty());
            // Half the resolution is as fine as the radar itself, and what gets shown. A tile without rain weighs next to nothing.
            let mut wet = false;
            let got = self.tiles(o, (SIDE, SIDE), 512, z, |_, _| true, |x, y| format!("{host}{path}/256/{z}/{x}/{y}/2/{smooth}_0.png"), |x, y, t| {
                let t = echoes(&t);
                wet |= t.iter().any(|d| *d > radar::TRACE);
                paste(&mut grid, SIDE, SIDE, &t, 512, x, y, 1);
            });
            if let Err(e) = got {
                if newest {
                    return Err(e);
                }
                // The newest is what counts. The older ones can wait for the next time.
                crate::sys::log(&format!("older pictures: {e}"));
                break;
            }
            // Calm now and calm at the last look: so it was in between, or nearly.
            if first && !wet && have.last().is_some_and(|h| h.calm() && t - h.t <= 1800) {
                let last = have.last().map_or(0, |h| h.t);
                out = have.iter().filter(|h| h.t > t - 3700).cloned().chain((last / 600 + 1..=t / 600).map(|k| Frame::dry(k * 600).late(LATE))).collect();
                return Ok(out);
            }
            first = false;
            out.push(Frame::new(t, grid).late(LATE));
        }
        out.sort_by_key(|f| f.t);
        if out.is_empty() { Err("radar: no picture".into()) } else { Ok(out) }
    }
    /// The last half hour from the national radars themselves: sharper, on time and twice as often, but heavier.
    /// Those in `have` are not fetched again. `None` where they do not look.
    pub fn sharp(&self, lat: f64, lon: f64, have: &[Frame], now: i64) -> Res<Option<Vec<Frame>>> {
        let held: Vec<i64> = have.iter().map(|f| f.t).collect();
        let kept = |new: Vec<Frame>| {
            let mut l: Vec<Frame> = have.iter().cloned().chain(new).collect();
            l.sort_by_key(|f| f.t);
            let last = l.last().map_or(0, |f| f.t);
            l.retain(|f| f.t >= last - 1800);
            l
        };
        if !italian(lat, lon) {
            let l = opera::frames(&http::part, lat, lon, radar::FINE, &held, now).map_err(|e| format!("sharp radar: {e}"))?;
            let seen = l.last().map_or(!have.is_empty(), |p| p.1.covered);
            return Ok(seen.then(|| kept(l.into_iter().map(|(t, g)| Frame::new(t, g.dbz)).collect())));
        }
        let l = italy::recent(lat, lon, &held, |u| http::get(u, &[]), http::post)?;
        let seen = l.last().map_or(!have.is_empty(), |p| p.covered);
        Ok(seen.then(|| kept(l.into_iter().map(|p| Frame::new(p.t, p.dbz)).collect())))
    }
    /// Whether a radar looks at this place at all: without one, a clear picture means nothing.
    pub fn watched(&self, lat: f64, lon: f64) -> Res<bool> {
        let (x, y) = radar::world(lat, lon, 7);
        let (s, b) = self.bytes(&format!("https://tilecache.rainviewer.com/v2/coverage/0/256/7/{}/{}/0/0_0.png", x as i64 / 256, y as i64 / 256), &[])?;
        // Black where there is none.
        let (w, _, px) = rgba(&b).filter(|t| s == 200 && (t.0, t.1) == (256, 256)).ok_or(format!("coverage: HTTP {s}"))?;
        Ok(px[(y as usize % 256 * w + x as usize % 256) * 4 + 3] < 128)
    }
    /// The map, from the disk if it has been fetched before.
    pub fn map(&self, lat: f64, lon: f64, zoom: u8, w: usize, h: usize) -> Res<Vec<u8>> {
        let dir = folder().join("cache");
        let file = dir.join(format!("{} {lat:.4} {lon:.4} {zoom} {w}x{h}.png", if ours(lat, lon) { "map2" } else { "bkg" }));
        if let Some((.., mut px)) = std::fs::read(&file).ok().and_then(|b| rgba(&b)).filter(|m| (m.0, m.1) == (w, h)) {
            px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            return Ok(px);
        }
        let px = self.fetch_map(lat, lon, zoom, w, h)?;
        let _ = std::fs::create_dir_all(&dir);
        // A handful of places and zooms: the oldest make room.
        let mut old: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
        old.sort();
        for (_, f) in &old[..old.len().saturating_sub(23)] {
            let _ = std::fs::remove_file(f);
        }
        if let Err(e) = crate::icons::write_png(&file, w as u32, h as u32, px.clone()) {
            crate::sys::log(&format!("map not kept: {e}"));
        }
        Ok(px)
    }
    /// What to call a point of the map: the address there, or the town where no street is near, or its numbers.
    pub fn name_at(&self, lat: f64, lon: f64) -> Place {
        let (la, lo) = (format!("{lat:.5}"), format!("{lon:.5}"));
        let found = if ours(lat, lon) {
            self.json("https://data.geopf.fr/geocodage/reverse", &[("lat", &la), ("lon", &lo), ("index", "address"), ("limit", "1")]).ok().and_then(|(s, v)| {
                let p = read_spots(&v).into_iter().next().filter(|_| s == 200)?;
                let far = v["features"][0]["properties"]["distance"].as_f64().unwrap_or(0.0) > 300.0;
                Some(if far && !p.hint.is_empty() { Place { name: p.hint.clone(), hint: String::new(), ..p } } else { p })
            })
        } else {
            http::get("https://photon.komoot.io/reverse", &[("lat", &la), ("lon", &lo), ("lang", language()), ("limit", "1")]).ok()
                .and_then(|(_, b)| read_abroad(&serde_json::from_slice(&b).ok()?).into_iter().next()).map(|p| p.0)
        };
        let (name, hint) = found.map_or_else(|| (format!("{lat:.3}, {lon:.3}"), String::new()), |p| (p.name, p.hint));
        Place { name, hint, lat, lon, located: false }
    }
    /// The map around the place, from IGN in France and from BKG elsewhere, darkened. BGRA, `w` by `h` pixels.
    pub fn fetch_map(&self, lat: f64, lon: f64, zoom: u8, w: usize, h: usize) -> Res<Vec<u8>> {
        let (cx, cy) = radar::world(lat, lon, zoom);
        let o = (cx.round() as i64 - w as i64 / 2, cy.round() as i64 - h as i64 / 2);
        let mut out: Vec<u8> = [30u8, 24, 20, 255].repeat(w * h);
        let ours = ours(lat, lon);
        let url = |x, y| if !ours {
            format!("https://sgx.geodatenzentrum.de/wmts_topplus_open/tile/1.0.0/web_light/default/WEBMERCATOR/{zoom}/{y}/{x}.png")
        } else {
            format!("https://data.geopf.fr/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=GEOGRAPHICALGRIDSYSTEMS.PLANIGNV2&STYLE=normal&TILEMATRIXSET=PM&TILEMATRIX={zoom}&TILECOL={x}&TILEROW={y}&FORMAT=image/png")
        };
        let mut some = false;
        self.tiles(o, (w, h), 256, zoom, |_, _| true, url, |x, y, mut t| {
            some = true;
            t.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&night([p[0], p[1], p[2]])));
            paste(&mut out, w, h, &t, 256, x, y, 4);
        })?;
        // An empty one would be kept for good.
        if some { Ok(out) } else { Err("HTTP 404".into()) }
    }
    #[allow(clippy::too_many_arguments)]
    /// Fetch every tile that touches an area and is worth having, side by side, and hand over each with its position in it.
    fn tiles(&self, o: (i64, i64), size: (usize, usize), n: usize, zoom: u8, want: impl Fn(i64, i64) -> bool, url: impl Fn(i64, i64) -> String + Sync, mut put: impl FnMut(i64, i64, Vec<u8>)) -> Res<()> {
        let (s, count) = (n as i64, 1i64 << zoom);
        let list: Vec<(i64, i64)> = (o.1.div_euclid(s)..=(o.1 + size.1 as i64 - 1).div_euclid(s))
            .filter(|y| (0..count).contains(y))
            .flat_map(|y| (o.0.div_euclid(s)..=(o.0 + size.0 as i64 - 1).div_euclid(s)).map(move |x| (x, y)))
            .filter(|t| want(t.0, t.1))
            .collect();
        let get = |(x, y): (i64, i64)| -> Res<Option<Vec<u8>>> {
            // The world goes round.
            let u = url(x.rem_euclid(count), y);
            let kept = TILES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|l| l.iter().find(|t| t.0 == u).map(|t| t.1.clone()));
            let (s, b) = match kept {
                Some(b) => (200, b),
                None => self.bytes(&u, &[])?,
            };
            if s == 404 || s == 400 {
                return Ok(None); // Outside of what they cover.
            }
            let t = rgba(&b).filter(|_| s == 200).and_then(|t| fit(t, n)).ok_or(format!("tile: HTTP {s}, {} bytes", b.len()))?;
            if let Some(l) = TILES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|l| !l.iter().any(|t| t.0 == u)) {
                if l.len() >= 60 {
                    l.remove(0);
                }
                l.push((u, b));
            }
            Ok(Some(t))
        };
        // Two at a time: every connection costs a few kilobytes of its own.
        // Handed over at once, so that no more than two are held in memory.
        for few in list.chunks(2) {
            let got: Vec<_> = std::thread::scope(|sc| {
                let h: Vec<_> = few.iter().map(|t| sc.spawn(|| get(*t))).collect();
                h.into_iter().map(|h| h.join().unwrap_or(Err("tile: panic".into()))).collect()
            });
            for ((x, y), t) in few.iter().zip(got) {
                if let Some(t) = t? {
                    put(x * s - o.0, y * s - o.1, t);
                }
            }
        }
        Ok(())
    }
}

/// The tiles as they came, while someone moves the map around: going back does not fetch them again.
static TILES: std::sync::Mutex<Option<Vec<(String, Vec<u8>)>>> = std::sync::Mutex::new(None);
/// Start or stop keeping them.
pub fn keep_tiles(on: bool) {
    let mut l = TILES.lock().unwrap_or_else(|e| e.into_inner());
    if on != l.is_some() {
        *l = on.then(Vec::new);
    }
}

/// The mainland, roughly and a little beyond, as longitudes and latitudes.
const FRANCE: [(f64, f64); 28] = [
    (-5.6, 48.9), (-1.5, 50.0), (1.4, 50.95), (2.5, 51.15), (3.3, 50.75), (4.2, 50.35), (4.9, 50.2), (5.9, 49.6), (6.4, 49.5), (8.3, 49.05),
    (7.65, 47.58), (7.0, 47.3), (6.1, 46.4), (6.9, 46.45), (7.1, 45.9), (7.25, 45.2), (6.7, 45.0), (7.0, 44.7), (7.1, 44.2), (7.75, 44.15),
    (7.55, 43.7), (5.0, 42.9), (3.3, 42.4), (1.5, 42.4), (0.7, 42.65), (-0.8, 42.85), (-1.9, 43.25), (-5.6, 47.8),
];
/// Whether the French map is the one for this place: the mainland, Corsica, and overseas.
pub fn ours(lat: f64, lon: f64) -> bool {
    if !(27.0..72.0).contains(&lat) || !(-32.0..45.0).contains(&lon) || ((41.3..43.1).contains(&lat) && (8.5..9.6).contains(&lon)) {
        return true;
    }
    within(&FRANCE, lat, lon)
}
/// Italy with its islands, as roughly. The European picture has none of its radars, and sees its rain from too far.
const ITALY: [(f64, f64); 19] = [
    (7.6, 43.7), (7.0, 44.7), (6.6, 45.1), (7.0, 45.9), (8.2, 46.3), (9.0, 45.85), (9.3, 46.45), (10.4, 46.6), (12.2, 47.05), (13.7, 46.55),
    (13.8, 45.55), (12.8, 44.5), (14.2, 42.8), (16.5, 42.1), (18.8, 40.1), (16.8, 37.0), (15.0, 36.4), (11.8, 37.5), (7.8, 38.7),
];
/// Whether the Italian radars are the ones to ask.
pub fn italian(lat: f64, lon: f64) -> bool {
    !ours(lat, lon) && within(&ITALY, lat, lon)
}
fn within(edge: &[(f64, f64)], lat: f64, lon: f64) -> bool {
    let next = edge.iter().cycle().skip(1);
    edge.iter().zip(next).filter(|(a, b)| (a.1 > lat) != (b.1 > lat) && lon < a.0 + (lat - a.1) / (b.1 - a.1) * (b.0 - a.0)).count() % 2 == 1
}

/// A tile of side `n`, from one of that size or of half of it.
fn fit((w, h, px): (usize, usize, Vec<u8>), n: usize) -> Option<Vec<u8>> {
    if (w, h) == (n, n) {
        return Some(px);
    }
    if (w * 2, h * 2) != (n, n) {
        return None;
    }
    let mut out = Vec::with_capacity(n * n * 4);
    for row in px.chunks_exact(w * 4) {
        let at = out.len();
        row.chunks_exact(4).for_each(|p| out.extend_from_slice(&[p[0], p[1], p[2], p[3], p[0], p[1], p[2], p[3]]));
        out.extend_from_within(at..);
    }
    Some(out)
}

/// Strengths from colours. Neighbours are mostly alike, so the last answer is often the next one.
fn echoes(px: &[u8]) -> Vec<u8> {
    let mut last = ([0u8; 4], 0u8);
    px.chunks_exact(4).map(|p| {
        if last.0 != p {
            last = ([p[0], p[1], p[2], p[3]], radar::dbz(p[0], p[1], p[2], p[3]));
        }
        last.1
    }).collect()
}

/// White paper becomes night, black names become light, water turns a dull teal, unlike any rain.
fn night([r, g, b]: [u8; 3]) -> [u8; 4] {
    let l = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
    if l > 0.6 && b as i32 - r as i32 > 18 {
        return [44, 40, 28, 255];
    }
    let k = ((1.0 - l) * 1.25).min(1.0).powf(0.9);
    [(30.0 + 185.0 * k) as u8, (22.0 + 180.0 * k) as u8, (18.0 + 175.0 * k) as u8, 255]
}

#[allow(clippy::too_many_arguments)]
/// Copy a square of side `n` into a picture, cut to what fits. `c` bytes per pixel.
fn paste(dst: &mut [u8], w: usize, h: usize, src: &[u8], n: usize, x: i64, y: i64, c: usize) {
    let (x0, x1) = (x.max(0), (x + n as i64).min(w as i64));
    if x0 >= x1 {
        return;
    }
    for j in y.max(0)..(y + n as i64).min(h as i64) {
        let s = ((j - y) as usize * n + (x0 - x) as usize) * c;
        let d = (j as usize * w + x0 as usize) * c;
        let l = (x1 - x0) as usize * c;
        dst[d..d + l].copy_from_slice(&src[s..s + l]);
    }
}

/// Any PNG as RGBA.
fn rgba(b: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    // None of ours is larger; a damaged one may claim to be as large as the memory.
    if r.info().width as u64 * r.info().height as u64 > 1 << 23 {
        return None;
    }
    let mut px = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut px).ok()?;
    let px = match i.color_type {
        png::ColorType::Rgba => px,
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => return None,
    };
    Some((i.width as usize, i.height as usize, px))
}

pub fn read_rain(v: &Value) -> Res<Rain> {
    // Corsica is said to be dry all the time, because the product does not exist there.
    if v["position"]["rain_product_available"].as_i64() == Some(0) {
        return Ok(Rain::Uncovered);
    }
    let mut slots: Vec<(i64, u8)> = v["forecast"].as_array().ok_or("rain: unexpected answer")?.iter().filter_map(|f| Some((f["dt"].as_i64()?, f["rain"].as_u64().unwrap_or(0).min(4) as u8))).collect();
    slots.sort();
    slots.dedup_by_key(|s| s.0);
    Ok(Rain::Reading { name: v["position"]["name"].as_str().unwrap_or("").into(), updated: v["updated_on"].as_i64().unwrap_or(0), slots })
}

fn sky(v: &Value) -> Sky {
    let d = v["desc"].as_str().unwrap_or("").to_lowercase();
    let night = v["icon"].as_str().unwrap_or("").ends_with('n');
    let has = |l: &[&str]| l.iter().any(|m| d.contains(m));
    match () {
        _ if has(&["orage", "foudre"]) => Sky::Storm,
        _ if has(&["neige", "verglas", "grésil"]) => Sky::Snow,
        _ if has(&["averse"]) => Sky::Shower,
        _ if has(&["pluie", "bruine"]) => Sky::Rain,
        _ if has(&["brum", "brouillard"]) => Sky::Fog,
        _ if has(&["couvert", "très nuageux"]) => Sky::Cloud,
        _ if has(&["nuage", "eclaircie", "éclaircie", "voil", "variable"]) => if night { Sky::PartNight } else { Sky::Part },
        _ if night => Sky::Night,
        _ => Sky::Sun,
    }
}

pub fn read_weather(f: &Value, obs: &Value, now: i64) -> Weather {
    let n = |v: &Value| v.as_f64().map(|x| x as f32);
    let empty = vec![];
    let hours = f["forecast"].as_array().unwrap_or(&empty);
    let days = f["daily_forecast"].as_array().unwrap_or(&empty);
    let fallen = |v: &Value, span: &str| [&v["rain"][span], &v["snow"][span]].into_iter().filter_map(n).reduce(|a, b| a + b);
    // Abroad, and far ahead, a step is three hours long and only every other one has an amount, for both.
    let mut six = 0.0;
    let mut water = |v: &Value| fallen(v, "1h").or_else(|| fallen(v, "3h")).unwrap_or_else(|| {
        let now = fallen(v, "6h").map(|w| w / 2.0);
        let mm = now.unwrap_or(six);
        six = if now.is_some() { mm } else { 0.0 };
        mm
    });
    let here = hours.iter().rfind(|h| h["dt"].as_i64().is_some_and(|t| t <= now) && h["T"]["value"].is_number()).or(hours.first()).unwrap_or(&Value::Null);
    let o = &obs["properties"]["gridded"];
    let wind = if n(&o["wind_speed"]).is_some() { (&o["wind_speed"], &o["wind_icon"]) } else { (&here["wind"]["speed"], &here["wind"]["icon"]) };
    let measured = o["weather_description"].is_string();
    let now_sky = if measured { serde_json::json!({"desc": o["weather_description"], "icon": o["weather_icon"]}) } else { here["weather"].clone() };
    Weather {
        temp: n(&o["T"]).or(n(&here["T"]["value"])),
        feels: n(&here["T"]["windchill"]),
        sky: sky(&now_sky),
        desc: now_sky["desc"].as_str().unwrap_or("").into(),
        wind: (n(wind.0).unwrap_or(0.0) * 3.6, wind.1.as_str().filter(|s| s.len() <= 3).unwrap_or("").into()),
        gust: n(&o["wind_speed_gust"]).or(n(&here["wind"]["gust"])).unwrap_or(0.0) * 3.6,
        hours: hours.iter().filter_map(|h| Some(Hour { t: h["dt"].as_i64()?, temp: n(&h["T"]["value"])?, mm: water(h), snow: n(&h["snow"]["1h"]).unwrap_or(0.0) > 0.0 || sky(&h["weather"]) == Sky::Snow, sky: sky(&h["weather"]), wind: n(&h["wind"]["speed"]).unwrap_or(0.0) * 3.6, gust: n(&h["wind"]["gust"]).unwrap_or(0.0) * 3.6 })).collect(),
        days: days.iter().filter_map(|j| Some(Day { t: j["dt"].as_i64()?, min: n(&j["T"]["min"])?, max: n(&j["T"]["max"])?, mm: n(&j["precipitation"]["24h"]).unwrap_or(0.0), sky: sky(&j["weather12H"]) })).collect(),
        town: f["position"]["name"].as_str().unwrap_or("").into(),
    }
}

/// ICON and AROME. Where one of them has nothing to say, the answer does not name the other.
fn read_models(v: &Value) -> [Vec<Quarter>; 2] {
    let [icon, arome] = ["_icon_seamless", "_meteofrance_arome_france_hd_15min"].map(|m| read_model(v, m));
    [if icon.is_empty() && arome.is_empty() { read_model(v, "") } else { icon }, arome]
}
pub fn read_model(v: &Value, name: &str) -> Vec<Quarter> {
    let m = &v["minutely_15"];
    let n = |k: &str, i: usize| m[format!("{k}{name}")][i].as_f64().unwrap_or(0.0) as f32;
    m["time"].as_array().into_iter().flatten().enumerate().filter_map(|(i, t)| {
        // AROME ends before the other, or may be missing.
        if m[format!("precipitation{name}")][i].is_null() {
            return None;
        }
        let code = m[format!("weather_code{name}")][i].as_i64().unwrap_or(0);
        // Amounts are those of the quarter that ends at the given time. 96 and 99: thunderstorm with hail.
        Some(Quarter { t: t.as_i64()? - 900, mm: n("precipitation", i), snow: n("snowfall", i) > 0.0 || matches!(code, 71..=77 | 85 | 86), hail: matches!(code, 96 | 99) })
    }).collect()
}

/// Where the composite of the German radars has data, on the French side: the westernmost longitude
/// for each half degree from 46.5 north.
pub fn in_reach(lat: f64, lon: f64) -> bool {
    const WEST: [f64; 11] = [6.8, 6.0, 5.75, 5.65, 5.85, 4.8, 4.3, 4.1, 4.15, 4.5, 4.5];
    let k = (lat - 46.5) / 0.5;
    if !(0.0..=10.0).contains(&k) || lon > 14.0 {
        return false;
    }
    let i = (k as usize).min(9);
    // A little inside, where what is about to come can be seen too.
    lon > WEST[i].max(WEST[i + 1]) + 0.15
}
/// Squares of a kilometre in hundredths of a millimetre in five minutes, the place at `latlon_position`.
pub fn read_nowcast(v: &Value, now: i64) -> Vec<(i64, f32)> {
    let at = |k: &str| v["latlon_position"][k].as_f64();
    let (Some(x), Some(y)) = (at("x"), at("y")) else { return vec![] };
    v["radar"].as_array().into_iter().flatten().filter_map(|f| {
        let t = crate::sys::from_iso(f["timestamp"].as_str()?)?;
        let rows = f["precipitation_5"].as_array()?;
        // As for our own radar: the further ahead, the wider the area that counts.
        let s = (2.0 * ((t - now).max(0) as f64 / 600.0).powf(0.8)).max(0.6);
        let (mut wet, mut all) = (0.0, 0.0);
        for (j, row) in rows.iter().enumerate() {
            for (i, p) in row.as_array()?.iter().enumerate() {
                let (dx, dy) = (i as f64 + 0.5 - x, j as f64 + 0.5 - y);
                let w = (-(dx * dx + dy * dy) / (2.0 * s * s)).exp();
                all += w;
                if p.as_f64().unwrap_or(0.0) >= 2.0 {
                    wet += w;
                }
            }
        }
        (all > 0.0).then_some((t, (wet / all) as f32))
    }).collect()
}

pub fn read_warnings(v: &Value) -> Vec<(usize, u8)> {
    let mut l: Vec<(usize, u8)> = v["phenomenons_max_colors"].as_array().into_iter().flatten().filter_map(|p| {
        let c = p["phenomenon_max_color_id"].as_u64()?.min(4) as u8;
        let i: usize = p["phenomenon_id"].as_str()?.parse().ok()?;
        ((1..=9).contains(&i) && c >= 2).then_some((i, c))
    }).collect();
    l.sort_by_key(|p| (std::cmp::Reverse(p.1), p.0));
    l
}

pub fn read_places(v: &Value) -> Vec<Place> {
    v.as_array().into_iter().flatten().filter(|p| p["country"] == "FR").filter_map(|p| {
        let s = |k: &str| p[k].as_str().unwrap_or("");
        let hint = if s("postCode").is_empty() { s("admin2") } else { s("postCode") };
        Some(Place { name: s("name").into(), hint: hint.into(), lat: p["lat"].as_f64()?, lon: p["lon"].as_f64()?, located: false })
    }).take(8).collect()
}

/// The countries of Europe, and those the same radars reach.
const EUROPE: &str = "AD AL AT AX BA BE BG BY CH CY CZ DE DK EE ES FI FO GB GE GG GI GR HR HU IE IM IS IT JE LI LT LU LV MC MD ME MK MT NL NO PL PT RO RS RU SE SI SK SM TR UA VA XK";
fn european(code: &str) -> bool {
    code.len() == 2 && EUROPE.split(' ').any(|c| c == code)
}

fn language() -> &'static str {
    if crate::i18n::english() { "en" } else { "fr" }
}

/// The other towns Météo-France gives, with the code of their country.
fn read_others(v: &Value) -> Vec<Place> {
    v.as_array().into_iter().flatten().filter_map(|p| {
        let code = p["country"].as_str().filter(|c| european(c))?;
        Some(Place { name: p["name"].as_str()?.into(), hint: code.into(), lat: p["lat"].as_f64()?, lon: p["lon"].as_f64()?, located: false })
    }).collect()
}
pub fn read_towns_abroad(v: &Value) -> Vec<Place> {
    let mut out: Vec<Place> = vec![];
    for p in v["results"].as_array().into_iter().flatten() {
        let s = |k: &str| p[k].as_str().unwrap_or("");
        let (Some(lat), Some(lon), true) = (p["latitude"].as_f64(), p["longitude"].as_f64(), european(s("country_code"))) else { continue };
        // The region too when the country is not enough to tell them apart.
        let twin = out.iter().any(|o| o.name == s("name") && o.hint == s("country"));
        let hint = if twin && !s("admin1").is_empty() { format!("{}, {}", s("admin1"), s("country")) } else { s("country").into() };
        out.push(Place { name: s("name").into(), hint, lat, lon, located: false });
    }
    out
}

/// Whether what was typed has been found: the name of a town as far as it goes, or an exact spot by three
/// words at least. If not, it may be a street or a sight abroad.
pub fn settled(q: &str, found: &[Place]) -> bool {
    let asked = words(q);
    // Too little to go by, or a postcode.
    if q.chars().count() < 4 || !q.chars().any(char::is_alphabetic) {
        return true;
    }
    found.iter().any(|p| {
        let name = words(&p.name);
        let has = words(&format!("{} {}", p.name, p.hint));
        let town = asked.len() <= name.len() && asked.iter().zip(&name).all(|(a, n)| n.starts_with(a.as_str())) && (postcode(p) || !ours(p.lat, p.lon));
        town || (asked.len() >= 3 && asked.iter().all(|w| has.iter().any(|h| h.starts_with(w.as_str()))))
    })
}
/// A French town goes by its postcode.
fn postcode(p: &Place) -> bool {
    !p.hint.is_empty() && p.hint.chars().all(|c| c.is_ascii_digit())
}

pub fn read_abroad(v: &Value) -> Vec<(Place, bool)> {
    let mut out: Vec<(Place, bool)> = vec![];
    for f in v["features"].as_array().into_iter().flatten() {
        let s = |k: &str| f["properties"][k].as_str().unwrap_or("");
        let c = &f["geometry"]["coordinates"];
        let (Some(lon), Some(lat), true) = (c[0].as_f64(), c[1].as_f64(), european(s("countrycode"))) else { continue };
        let town = s("type") == "city";
        // A house without a name goes by its address.
        let name = if s("name").is_empty() { format!("{} {}", s("street"), s("housenumber")).trim().to_string() } else { s("name").into() };
        let city = [s("city"), s("county"), s("state")].into_iter().find(|c| !c.is_empty()).filter(|c| !town && *c != name);
        let hint = city.map_or(s("country").into(), |c| format!("{c}, {}", s("country")));
        // A street comes in as many pieces as it was drawn in.
        if !name.is_empty() && !out.iter().any(|(p, _)| p.name == name && p.hint == hint) {
            out.push((Place { name, hint, lat, lon, located: false }, town));
        }
    }
    out
}

pub fn read_spots(v: &Value) -> Vec<Place> {
    v["features"].as_array().into_iter().flatten().filter_map(|f| {
        let p = &f["properties"];
        // Points of interest give lists, addresses give plain text.
        let s = |k: &str| p[k].as_str().or(p[k][0].as_str()).unwrap_or("");
        let c = &f["geometry"]["coordinates"];
        let name = s("name");
        (!name.is_empty()).then_some(())?;
        Some(Place { name: name.into(), hint: s("city").into(), lat: c[1].as_f64()?, lon: c[0].as_f64()?, located: false })
    }).collect()
}

/// Lower case, without accents, in words.
fn words(s: &str) -> Vec<String> {
    let plain: String = s.to_lowercase().chars().map(|c| match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' | 'ą' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'ę' | 'ě' => 'e',
        'î' | 'ï' | 'í' => 'i',
        'ô' | 'ö' | 'ó' | 'õ' | 'ø' | 'ő' => 'o',
        'ù' | 'û' | 'ü' | 'ú' | 'ů' | 'ű' => 'u',
        'ç' | 'ć' | 'č' => 'c',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'š' | 'ś' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        'ÿ' => 'y',
        c => c,
    }).collect();
    plain.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1 && !["de", "du", "des", "la", "le", "les"].contains(w)).map(Into::into).collect()
}

/// Towns first when a town is what was typed, exact spots first otherwise. No doubles.
fn blend(q: &str, towns: Vec<Place>, spots: Vec<Place>) -> Vec<Place> {
    let q = q.trim().to_lowercase();
    let typed_town = q.chars().all(|c| c.is_ascii_digit()) || towns.first().is_some_and(|t| t.name.to_lowercase().starts_with(&q) || !q.contains(' '));
    let mut spots: Vec<Place> = spots.into_iter().filter(|s| s.name != s.hint).collect();
    // The geocoder puts any street before any station: what has more of the words typed goes first.
    let asked = words(&q);
    spots.sort_by_cached_key(|s| {
        let has = words(&format!("{} {}", s.name, s.hint));
        std::cmp::Reverse(asked.iter().filter(|w| has.iter().any(|h| h.starts_with(*w))).count())
    });
    let keep = if typed_town { 4 } else { 1 };
    let t = towns.into_iter().take(if spots.is_empty() { 8 } else { keep });
    let mut out: Vec<Place> = vec![];
    let mut add = |p: Place| {
        if out.len() < 8 && !out.iter().any(|o| o.same(&p)) {
            out.push(p);
        }
    };
    if typed_town {
        t.for_each(&mut add);
        spots.into_iter().for_each(add);
    } else {
        spots.into_iter().for_each(&mut add);
        t.for_each(add);
    }
    out
}

/// French places first, unless what was typed says more about one elsewhere: more of its words, or the
/// very name of a town. Room is kept for a few of the others.
fn join(q: &str, home: Vec<Place>, abroad: Vec<(Place, bool)>) -> Vec<Place> {
    let asked = words(q);
    let score = |p: &Place, town: bool| {
        let has = words(&format!("{} {}", p.name, p.hint));
        // A town by its very name, then one whose name begins like that: "lisbon" is Lisbonne.
        let name = words(&p.name);
        let begins = !asked.is_empty() && name.len() == asked.len() && name.iter().zip(&asked).all(|(n, a)| n.starts_with(a.as_str()));
        (asked.iter().filter(|w| has.iter().any(|h| h.starts_with(*w))).count(), if town { (name == asked) as u8 + begins as u8 } else { 0 })
    };
    let best = home.iter().map(|p| score(p, postcode(p))).max().unwrap_or_default();
    let mut abroad: Vec<_> = abroad.into_iter().filter(|a| !home.iter().any(|h| h.name == a.0.name && h.hint == a.0.hint)).map(|(p, town)| (score(&p, town), p)).collect();
    abroad.sort_by_key(|a| std::cmp::Reverse(a.0));
    let (before, after): (Vec<_>, Vec<_>) = abroad.into_iter().partition(|a| a.0 > best);
    let before: Vec<Place> = before.into_iter().map(|a| a.1).take(5).collect();
    let after: Vec<Place> = after.into_iter().map(|a| a.1).collect();
    let keep = 8 - before.len() - if before.is_empty() { after.len().min(3) } else { 0 };
    // The same limits as for the settings, or it would be gone at the next start.
    before.into_iter().chain(home.into_iter().take(keep)).chain(after).filter(|p| p.lat.abs() <= 85.0 && p.lon.abs() <= 180.0).take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn tiles_of_both_sizes() {
        let px: Vec<u8> = (0..16).collect();
        let b = fit((2, 2, px.clone()), 4).unwrap();
        let at = |x: usize, y: usize| b[(y * 4 + x) * 4];
        assert_eq!((b.len(), at(0, 0), at(1, 1), at(2, 0), at(3, 3)), (64, 0, 0, 4, 12));
        assert_eq!(fit((2, 2, px.clone()), 2), Some(px.clone()));
        assert_eq!(fit((2, 2, px), 8), None);
    }
    /// Every source for real: `cargo test sources -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sources() {
        let (lat, lon, now) = (48.8534, 2.3488, crate::sys::unix_now());
        println!("model {:?}", Client.model(lat, lon).map(|m| m.map(|m| m.len())));
        println!("nowcast {:?}", Client.nowcast(48.58, 7.75, now));
        println!("rain {:?}", Client.rain(lat, lon).map(|_| ()));
        println!("weather {:?}", Client.weather(lat, lon, now).map(|w| w.1));
        println!("warnings {:?}", Client.warnings("75"));
        println!("places {:?}", Client.places("gare de lyon paris").map(|p| p.len()));
        println!("radar {:?}", Client.radar(lat, lon, 8, &[], &radar::HOUR).map(|f| f.iter().map(Frame::calm).collect::<Vec<_>>()));
        println!("map {:?}", Client.fetch_map(lat, lon, 9, 300, 200).map(|m| m.len()));
    }
    #[test]
    fn corsica_is_not_covered() {
        let v = json!({"position":{"name":"Ajaccio","rain_product_available":0},"updated_on":1,"forecast":[{"dt":1,"rain":1}]});
        assert!(matches!(read_rain(&v), Ok(Rain::Uncovered)));
    }
    /// The capitals of the neighbours for real: `cargo test capitals -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn capitals() {
        let now = crate::sys::unix_now();
        for (q, name, code, lat, lon) in [("madrid", "Madrid", "Espagne", 40.4168, -3.7038), ("dublin", "Dublin", "Irlande", 53.3498, -6.2603), ("zurich", "Zurich", "Suisse", 47.3769, 8.5417), ("bruxelles", "Bruxelles", "Belgique", 50.8503, 4.3517), ("londres", "Londres", "Royaume-Uni", 51.5074, -0.1278), ("rome", "Rome", "Italie", 41.9028, 12.4964), ("helsinki", "Helsinki", "Finlande", 60.1699, 24.9384)] {
            assert!(!ours(lat, lon) && matches!(Client.rain(lat, lon), Ok(Rain::Uncovered)), "{name}");
            let (w, dept) = Client.weather(lat, lon, now).unwrap();
            assert!(w.temp.is_some() && w.hours.len() > 24 && !w.desc.is_empty() && !w.town.is_empty() && dept.is_empty(), "{name}");
            let m = Client.model(lat, lon).unwrap().map(|m| m.len());
            assert!(m[0] > 40, "{name} {m:?}");
            assert_eq!(Client.watched(lat, lon), Ok(true), "{name}");
            let l = Client.places(q).unwrap();
            println!("{name}: {m:?}, {:?}", l.iter().map(|p| format!("{} ({})", p.name, p.hint)).collect::<Vec<_>>());
            assert!(l[0].name.starts_with(name.split(' ').next().unwrap()) && l[0].hint.ends_with(code), "{name}");
            let map = Client.fetch_map(lat, lon, 8, 300, 200).unwrap();
            // Names, roads and coasts, not one plain colour.
            assert!(map.chunks_exact(4).filter(|p| p[..] != map[..4]).count() > 1000, "{name}");
        }
        assert_eq!(Client.watched(50.45, 30.52), Ok(false));
        for q in ["vienne", "paris", "brest", "tour eiffel", "gare de lyon paris", "grafton street dublin"] {
            let l = Client.places(q).unwrap();
            println!("{q}: settled {}, {:?}", settled(q, &l), l.iter().map(|p| format!("{} ({})", p.name, p.hint)).collect::<Vec<_>>());
        }
        // Photon is left out: it soon shuts out whoever asks at every build.
    }
    #[test]
    fn which_map() {
        for (lat, lon) in [(48.85, 2.35), (50.63, 3.06), (48.58, 7.75), (43.7, 7.27), (43.3, 5.37), (48.39, -4.49), (42.7, 2.9), (41.93, 8.74), (-21.0, 55.5), (43.48, -1.56)] {
            assert!(ours(lat, lon), "{lat} {lon}");
        }
        for (lat, lon) in [(40.42, -3.7), (53.35, -6.26), (47.38, 8.54), (50.85, 4.35), (51.51, -0.13), (41.9, 12.5), (49.61, 6.13), (46.95, 7.44), (52.52, 13.4), (38.72, -9.14)] {
            assert!(!ours(lat, lon), "{lat} {lon}");
        }
    }
    #[test]
    fn france_first_then_europe() {
        let p = |name: &str, hint: &str| Place { name: name.into(), hint: hint.into(), lat: 1.0, lon: 2.0, located: false };
        let names = |q: &str, home: Vec<Place>, abroad: Vec<(Place, bool)>| join(q, home, abroad).into_iter().map(|p| p.hint).collect::<Vec<_>>();
        let vienna = || vec![(p("Vienne", "Autriche"), true)];
        // The same name on both sides, and French places enough to fill the list.
        assert_eq!(names("vienne", (0..8).map(|i| p("Vienne", &format!("3820{i}"))).collect(), vienna()), ["38200", "38201", "38202", "38203", "38204", "38205", "38206", "Autriche"]);
        assert_eq!(names("vienne", vec![p("Rue de Vienne", "Paris")], vienna()), ["Autriche", "Paris"]);
        // The capital by its English name, before hamlets; but a French town that begins like that comes first.
        let lisbon = || vec![(p("Lisbonne", "Portugal"), true)];
        assert_eq!(names("lisbon", vec![p("Lisbonne", "Cesseville"), p("Lisbonne", "Regniowez")], lisbon()), ["Portugal", "Cesseville", "Regniowez"]);
        assert_eq!(names("lis", vec![p("Lisieux", "14100")], lisbon()), ["14100", "Portugal"]);
        assert_eq!(names("prado madrid", vec![p("Rue du Prado", "Marseille")], vec![(p("Musée", "Rome, Italie"), false), (p("Museo del Prado", "Madrid, Espagne"), false)]), ["Madrid, Espagne", "Marseille", "Rome, Italie"]);
        assert_eq!(names("paris", vec![p("Paris", "75000")], vec![(p("Paris", "Copenhague, Danemark"), false)]), ["75000", "Copenhague, Danemark"]);
        assert_eq!((names("rome", vec![], vec![]).len(), names("", vec![p("Paris", "75000")], vienna()).len()), (0, 2));
    }
    #[test]
    fn when_to_look_further() {
        let p = |name: &str, hint: &str, lat, lon| Place { name: name.into(), hint: hint.into(), lat, lon, located: false };
        let (paris, madrid) = (p("Paris", "75000", 48.85, 2.35), p("Madrid", "Espagne", 40.42, -3.7));
        let (street, station) = (p("Rue de Madrid", "Paris", 48.88, 2.32), p("Gare de Lyon", "Paris", 48.84, 2.37));
        assert!(settled("pari", &[paris.clone()]) && settled("madrid", &[street.clone(), madrid.clone()]) && settled("gare de lyon paris", &[station]) && settled("28014", &[]) && settled("big", &[]));
        assert!(!settled("prado madrid", &[madrid, street]) && !settled("tour eiffel", &[paris]) && !settled("grafton street dublin", &[]));
        // Found twice, shown once.
        let twice = p("Prado", "Madrid, Espagne", 40.41, -3.69);
        assert_eq!(join("prado madrid", vec![twice.clone()], vec![(twice, false)]).len(), 1);
    }
    #[test]
    fn places_abroad() {
        let f = |p: Value| json!({"properties": p, "geometry": {"coordinates": [-3.69, 40.41]}});
        let v = json!({"features": [
            f(json!({"name": "Madrid", "type": "city", "state": "Madrid", "country": "Espagne", "countrycode": "ES"})),
            f(json!({"name": "Museo del Prado", "type": "house", "city": "Madrid", "country": "Espagne", "countrycode": "ES"})),
            f(json!({"name": "Museo del Prado", "type": "house", "city": "Madrid", "country": "Espagne", "countrycode": "ES"})),
            f(json!({"street": "Calle Mayor", "housenumber": "1", "type": "house", "country": "Espagne", "countrycode": "ES"})),
            f(json!({"name": "Paris", "type": "city", "country": "France", "countrycode": "FR"})), {"properties": {}}]});
        let l = read_abroad(&v);
        assert_eq!(l.iter().map(|(p, town)| (p.name.as_str(), p.hint.as_str(), *town)).collect::<Vec<_>>(), [("Madrid", "Espagne", true), ("Museo del Prado", "Madrid, Espagne", false), ("Calle Mayor 1", "Espagne", false)]);
        let v = json!([{"name":"Rome","country":"IT","lat":41.9,"lon":12.5},{"name":"Rome","country":"US","lat":34.2,"lon":-85.1},{"name":"Brest","country":"FR","lat":48.4,"lon":-4.5}]);
        let l = read_others(&v);
        assert_eq!((l.len(), l[0].hint.as_str()), (1, "IT"));
        let town = |name: &str, code: &str, region: &str, country: &str| json!({"name":name,"country_code":code,"admin1":region,"country":country,"latitude":51.5,"longitude":-0.1});
        let v = json!({"results":[town("Londres","GB","Angleterre","Royaume-Uni"),town("Londres","AR","Catamarca","Argentine"),town("Londres","GB","Ecosse","Royaume-Uni"),town("Paris","FR","","France")]});
        assert_eq!(read_towns_abroad(&v).iter().map(|p| p.hint.as_str()).collect::<Vec<_>>(), ["Royaume-Uni", "Ecosse, Royaume-Uni"]);
        assert!(read_abroad(&Value::Null).is_empty() && read_others(&Value::Null).is_empty() && read_towns_abroad(&Value::Null).is_empty());
    }
    #[test]
    fn closest_name_first() {
        let p = |name: &str, hint: &str, lat| Place { name: name.into(), hint: hint.into(), lat, lon: 2.0, located: false };
        let l = blend("gare de lyon paris", vec![], vec![p("Rue de Lyon", "Paris", 1.0), p("Place de Paris", "Lyon", 2.0), p("Gare de Lyon", "Paris", 3.0)]);
        assert_eq!(l[0].name, "Gare de Lyon");
        assert_eq!(words("12 Rue de l'Église-Neuve"), ["12", "rue", "eglise", "neuve"]);
    }
    #[test]
    fn odd_answers() {
        assert!(read_rain(&json!({"error": 400})).is_err() && read_rain(&Value::Null).is_err());
        let Ok(Rain::Reading { slots, updated, .. }) = read_rain(&json!({"forecast":[{"dt":600,"rain":9},{"dt":300},{"rain":2},{"dt":300,"rain":1}]})) else { panic!() };
        assert_eq!((slots, updated), (vec![(300, 0), (600, 4)], 0));
        let w = read_weather(&Value::Null, &Value::Null, 0);
        assert!(w.temp.is_none() && w.hours.is_empty() && w.days.is_empty());
        assert!(read_places(&Value::Null).is_empty() && read_warnings(&Value::Null).is_empty());
        assert!(rgba(b"not a picture").is_none());
    }
    #[test]
    fn second_model() {
        let v = json!({"minutely_15":{"time":[900,1800,2700],"precipitation":[0.0,0.4,0.0],"snowfall":[0.0,0.3,0.0],"weather_code":[3,73,96]}});
        let q = read_model(&v, "");
        assert_eq!(q.iter().map(|q| (q.t, q.snow, q.hail, q.wet())).collect::<Vec<_>>(), [(0, false, false, false), (900, true, false, true), (1800, false, true, true)]);
        // Out of AROME's reach nothing is named after its model.
        assert_eq!(read_models(&v).map(|m| m.len()), [3, 0]);
        let both = json!({"minutely_15":{"time":[900],"precipitation_icon_seamless":[0.0],"precipitation_meteofrance_arome_france_hd_15min":[0.4]}});
        assert_eq!(read_models(&both).map(|m| m.len()), [1, 1]);
        assert!(read_model(&Value::Null, "").is_empty() && read_model(&v, "_other").is_empty());
    }
    /// What each radar foretells right now: `PLACES="lat,lon lat,lon" cargo test --release foretell -- --ignored
    /// --nocapture`. To be compared with what the pictures of the next hour show.
    #[test]
    #[ignore]
    fn foretell() {
        let list = std::env::var("PLACES").unwrap_or("48.85,2.35".into());
        for p in list.split_whitespace() {
            let (lat, lon) = p.split_once(',').map(|(a, b)| (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap())).unwrap();
            let now = crate::sys::unix_now();
            let tell = |l: Res<Vec<Frame>>| match l {
                Ok(l) => {
                    let last = l.last().unwrap();
                    let v = radar::Flow::new(&l);
                    let s = v.as_ref().and_then(|v| radar::spell(last, v, now));
                    format!("{} {} {}", now - last.t, radar::falls(last).1 as u8, s.map_or("- -".into(), |s| format!("{} {:.2}", s.from, s.chance)))
                }
                Err(e) => format!("? ? ? {}", e.replace(' ', "_")),
            };
            let sharp = Client.sharp(lat, lon, &[], now).and_then(|l| l.ok_or("not seen".into()));
            let far = Client.nowcast(lat, lon, now).ok().flatten().map_or("-".into(), |l| l.iter().filter(|q| q.0 <= now + 2400).map(|q| q.1).fold(0.0, f32::max).to_string());
            println!("AT {lat} {lon} {now} | {} | {} | {far}", tell(Client.radar(lat, lon, radar::FINE, &[], &radar::FEW)), tell(sharp));
        }
    }
    #[test]
    fn italian_radar() {
        let it = |l: &[(f64, f64)]| l.iter().map(|p| italian(p.0, p.1)).collect::<Vec<_>>();
        // Rome, Milan, Turin, Genoa, Venice, Trieste, Bolzano, Florence, Naples, Bari, Lecce, Palermo, Cagliari, Sassari.
        let l = [(41.9, 12.5), (45.46, 9.19), (45.07, 7.69), (44.41, 8.93), (45.44, 12.33), (45.65, 13.77), (46.5, 11.35), (43.77, 11.25), (40.85, 14.27), (41.12, 16.87), (40.35, 18.17), (38.12, 13.36), (39.22, 9.12), (40.73, 8.56)];
        assert_eq!(it(&l), [true; 14]);
        // Nice, Ajaccio, Zurich, Geneva, Innsbruck, Ljubljana, Split, Tunis, Valletta.
        assert_eq!(it(&[(43.7, 7.27), (41.92, 8.74), (47.37, 8.54), (46.2, 6.14), (47.27, 11.39), (46.05, 14.5), (43.5, 16.44), (36.8, 10.18), (35.9, 14.51)]), [false; 9]);
    }
    #[test]
    fn german_radar() {
        // Metz, Strasbourg and Lille's neighbour; not Paris, Reims, Lyon.
        assert!(in_reach(49.12, 6.18) && in_reach(48.58, 7.75) && in_reach(50.45, 4.45));
        assert!(!in_reach(48.85, 2.35) && !in_reach(49.25, 4.03) && !in_reach(45.76, 4.84));
        let grid = |w: usize| (0..25).map(|_| (0..25).map(|x| if x < w { 5 } else { 0 }).collect::<Vec<_>>()).collect::<Vec<_>>();
        let v = json!({"latlon_position": {"x": 12.4, "y": 12.4}, "radar": [
            {"timestamp": "2026-12-26T20:35:00+00:00", "precipitation_5": grid(3)}, {"timestamp": "2026-12-26T20:55:00+00:00", "precipitation_5": grid(25)}, {"timestamp": "x"}]});
        let t = crate::sys::from_iso("2026-12-26T20:35:00+00:00").unwrap();
        let q = read_nowcast(&v, t);
        assert!(q.len() == 2 && q[0] == (t, q[0].1) && q[0].1 < 0.01 && q[1].0 == t + 1200 && q[1].1 > 0.99, "{q:?}");
        assert_eq!(crate::sys::iso(t), "2026-12-26T20:35Z");
        assert!(read_nowcast(&Value::Null, 0).is_empty());
    }
    #[test]
    fn exact_spots() {
        let v = json!({"features":[
            {"properties":{"name":["Tour Eiffel"],"city":["Paris"]},"geometry":{"coordinates":[2.294,48.858]}},
            {"properties":{"name":"5 Rue de Rivoli","city":"Paris"},"geometry":{"coordinates":[2.36,48.855]}},
            {"properties":{"name":"Paris","city":"Paris"},"geometry":{"coordinates":[2.35,48.85]}},
            {"properties":{},"geometry":null}]});
        let s = read_spots(&v);
        assert_eq!((s.len(), s[0].name.as_str(), s[0].hint.as_str(), s[1].lon), (3, "Tour Eiffel", "Paris", 2.36));
        let town = Place { name: "Paris".into(), hint: "75000".into(), lat: 48.85, lon: 2.35, located: false };
        let names = |q| blend(q, vec![town.clone()], s.clone()).into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names("paris"), ["Paris", "Tour Eiffel", "5 Rue de Rivoli"]);
        assert_eq!(names("tour eiffel paris"), ["Tour Eiffel", "5 Rue de Rivoli", "Paris"]);
    }
    #[test]
    fn french_places_only() {
        let v = json!([{"name":"Brest","country":"BY","lat":52.0,"lon":23.0},{"name":"Brest","country":"FR","postCode":"29200","lat":48.4,"lon":-4.5}]);
        let l = read_places(&v);
        assert_eq!((l.len(), l[0].hint.as_str()), (1, "29200"));
    }
    #[test]
    fn weather_and_warnings() {
        let f = json!({"forecast":[{"dt":1,"T":{"value":6.7,"windchill":5.0},"wind":{"speed":10,"icon":"O"},"rain":{"1h":0.4},"weather":{"icon":"p14bisj","desc":"Averses"}},{"dt":2,"T":{"value":null}}],
            "daily_forecast":[{"dt":1,"T":{"min":2,"max":9},"precipitation":{"24h":3.2},"weather12H":{"icon":"p1j","desc":"Ensoleillé"}},{"dt":2,"T":{"min":null,"max":null}}]});
        let m = read_weather(&f, &Value::Null, 5);
        assert_eq!((m.temp, m.wind.0, m.hours.len(), m.days.len(), m.hours[0].sky, m.days[0].sky), (Some(6.7), 36.0, 1, 1, Sky::Shower, Sky::Sun));
        // Beyond France: amounts for six hours, on every other step.
        let step = |t: i64, rain: Value| json!({"dt":t,"T":{"value":5},"rain":rain,"weather":{"icon":"p1j","desc":"Couvert"}});
        let far = json!({"forecast":[step(0, json!({"6h":3.0})), step(10800, Value::Null), step(21600, json!({"6h":0})), step(32400, Value::Null), step(43200, Value::Null)]});
        assert_eq!(read_weather(&far, &Value::Null, 5).hours.iter().map(|h| h.mm).collect::<Vec<_>>(), [1.5, 1.5, 0.0, 0.0, 0.0]);
        let v = json!({"phenomenons_max_colors":[{"phenomenon_id":"1","phenomenon_max_color_id":2},{"phenomenon_id":"3","phenomenon_max_color_id":3},{"phenomenon_id":"5","phenomenon_max_color_id":1},{"phenomenon_id":"42","phenomenon_max_color_id":4}]});
        assert_eq!(read_warnings(&v), [(3, 3), (1, 2)]);
    }
    #[test]
    fn pasting_never_overflows() {
        let mut d = vec![0u8; 16];
        for (x, y) in [(-9, 0), (-1, -1), (3, 3), (9, 9), (0, -7)] {
            paste(&mut d, 4, 4, &[1; 4], 2, x, y, 1);
        }
        assert_eq!((d[0], d[15], d.iter().map(|v| *v as u32).sum::<u32>()), (1, 1, 2));
    }
}
