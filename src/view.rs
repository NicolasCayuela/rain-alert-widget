//! How it looks: the radar map, the forecasts, the places, the settings. Sizes are in DIPs.
use crate::engine::{level_at, Form, Place, Spell, State, Votes};
use crate::i18n as say;
use crate::net::{Sky, Weather};
use crate::radar::{self, Flow, Frame, Front, Nearest, FINE, RAIN, SIDE, WIDE};
use crate::score::{Score, SOURCES};
use crate::sys::{clock, local, Settings};
use smooth_compose::{Align, Bitmap, Painter, TextStyle};
use smooth_shapes::color::{rgb, Color, Palette};
use smooth_shapes::{rect, Rect};
use std::rc::Rc;

pub const W: f32 = 340.0;
pub const MAP_W: f32 = 316.0;
pub const MAP_H: f32 = 220.0;
/// The time line has a surface of its own: only it moves along with the map.
pub const LINE_H: f32 = 40.0;
/// The hour shown, in the corner of the map.
pub const LABEL_X: f32 = 8.0;
pub const LABEL_W: f32 = 230.0;
pub const LABEL_H: f32 = 26.0;
const DARK: u32 = 0x0d1116;
const X: f32 = 12.0;
const RAIL: Rect = rect(48.0, 6.0, 258.0, 26.0);
const PLAY: Rect = rect(2.0, 5.0, 28.0, 28.0);
const PLUS: Rect = rect(MAP_W - 34.0, 8.0, 26.0, 26.0);
const MINUS: Rect = rect(MAP_W - 34.0, 38.0, 26.0, 26.0);
/// Top of the places and settings pages.
const PAGE: f32 = 54.0;
const PAGE_H: f32 = 570.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Alerts,
    Approach,
    Level,
    Lead,
    Night,
    Warnings,
    SnowHail,
    Sound,
    Ending,
    Rainy,
    Desktop,
    Theme,
    Startup,
    Updates,
    Language,
    Test,
    /// These two open a page.
    Trips,
    Score,
    Home,
    Work,
    Go,
    Back,
    Lunch,
    Length,
    Days,
}
pub const KEYS: [Key; 18] = [Key::Alerts, Key::Level, Key::Lead, Key::Approach, Key::Ending, Key::Rainy, Key::SnowHail, Key::Warnings, Key::Trips, Key::Score, Key::Night, Key::Sound, Key::Desktop, Key::Startup, Key::Updates, Key::Theme, Key::Language, Key::Test];
const TRIP_KEYS: [Key; 7] = [Key::Home, Key::Work, Key::Go, Key::Lunch, Key::Back, Key::Length, Key::Days];
/// How far the map to choose on goes out and in.
pub const CHART_ZOOM: (u8, u8) = (5, 17);
/// Which of the trips a line sets.
pub fn trip_of(k: Key) -> usize {
    match k { Key::Go => 0, Key::Back => 1, _ => 2 }
}
pub const LENGTHS: [i64; 4] = [5, 10, 20, 30];
pub const LEADS: [i64; 4] = [5, 10, 15, 30];

/// What the pointer can be on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Places,
    Locate,
    Refresh,
    Settings,
    Compact,
    /// In front of the other windows, or behind them.
    Raise,
    Plus,
    Minus,
    Play,
    Line,
    Map,
    Tab(bool),
    Credits,
    /// The button that installs a new version.
    Update,
    /// A line of the list of places, and the button at its end.
    Pick(usize),
    Forget(usize),
    /// Choose a place on a map: the way there, the map itself, and the end of it.
    OnMap,
    Chart,
    Choose,
    Close,
    /// A setting, and which of its choices.
    Set(Key, usize),
}

#[derive(Default)]
pub struct Search {
    pub text: String,
    pub found: Vec<Place>,
    pub message: Option<fn() -> &'static str>,
    /// What the saved places expect, in the same order.
    pub states: Vec<Option<State>>,
    /// Looking for home or work instead of a place to watch.
    pub end: Option<usize>,
}

/// A map to choose a place on. What is in the middle is what gets chosen.
pub struct Chart {
    pub lat: f64,
    pub lon: f64,
    pub zoom: u8,
    /// The last map that came, and what is in its middle.
    pub map: Option<(Rc<Bitmap>, f64, f64, u8)>,
    /// Choosing home or work.
    pub end: Option<usize>,
    /// Looking up what the place is called.
    pub naming: bool,
    pub failed: bool,
}
impl Chart {
    /// Move what is in the middle by so many points.
    pub fn shift(&mut self, dx: f32, dy: f32, dpi: f32) {
        let (x, y) = radar::world(self.lat, self.lon, self.zoom);
        (self.lat, self.lon) = radar::place_at(x + (dx * dpi) as f64, y + (dy * dpi) as f64, self.zoom);
    }
}

pub enum Page {
    Home,
    Places(Search),
    Chart(Chart),
    Settings,
    Trips,
    Score,
}

/// Where everything goes, depending on what there is to show.
pub struct Layout {
    pub update: Option<Rect>,
    pub warning: Option<Rect>,
    pub hour: Rect,
    pub spot: Rect,
    pub outlook: Rect,
    pub trust: Rect,
    pub map: Rect,
    pub nearest: Rect,
    pub line: Rect,
    pub tabs: Rect,
    pub strip: Rect,
    pub h: f32,
}

pub struct View {
    pub cfg: Settings,
    pub state: State,
    /// Takes the place of the detail line for a while.
    pub note: Option<&'static str>,
    pub updated: Option<i64>,
    pub slots: Vec<(i64, u8)>,
    pub spell: Option<Spell>,
    pub spell_form: Form,
    pub votes: Votes,
    /// Out of Météo-France's reach: the radar stands alone.
    pub abroad: bool,
    /// The radar could tell what will happen over the spot.
    pub foreseen: bool,
    pub weather: Option<Weather>,
    pub warnings: Vec<(usize, u8)>,
    /// The version that can be installed.
    pub update: Option<String>,
    pub frames: Vec<Frame>,
    /// Scale of the pictures, as a zoom level.
    pub scale: u8,
    pub motion: Option<Flow>,
    pub nearest: Option<Nearest>,
    pub front: Option<Front>,
    pub radar_failed: bool,
    pub map: Option<Rc<Bitmap>>,
    pub dpi: f32,
    pub now: i64,
    /// The moment shown, in seconds from now.
    pub t: f32,
    pub playing: bool,
    /// It lies in front of the other windows.
    pub raised: bool,
    pub page: Page,
    pub days: bool,
    pub startup: bool,
    pub score: Score,
    pub hover: Option<Zone>,
    /// The setting explained in a bubble.
    pub tip: Option<Key>,
    pub pal: Palette,
}

/// `theme`: 0 as Windows, 1 light, 2 dark.
pub fn palette(theme: u8) -> Palette {
    Palette::new(match theme { 1 => false, 2 => true, _ => !crate::sys::light() }, rgb(0x4cc9ff), 0.62)
}
/// The map is dark in both, and so is what is written on it.
fn on_map() -> Palette {
    palette(2)
}
/// The radar scale that suits a zoom of the map.
pub fn scale_for(zoom: u8) -> u8 {
    if zoom < 7 { WIDE } else { FINE }
}

fn style(size: f32, weight: u16, color: Color) -> TextStyle {
    TextStyle { size, weight, align: Align::Left, color, wrap: false }
}
fn aligned(align: Align, s: TextStyle) -> TextStyle {
    TextStyle { align, ..s }
}
/// One line of text, a little smaller rather than cut when it is long.
fn fitted(p: &mut Painter, s: &str, r: Rect, mut st: TextStyle) {
    while p.measure(s, st.size, st.weight) > r.w && st.size > 9.0 {
        st.size -= 0.5;
    }
    p.text(s, r, st);
}
fn level_color(p: &Palette, n: u8) -> Color {
    match n {
        4.. => p.bad,
        3 => p.warn,
        _ => p.accent,
    }
}
fn emoji(s: Sky) -> &'static str {
    match s {
        Sky::Sun => "☀️",
        Sky::Night => "🌙",
        Sky::Part => "⛅",
        Sky::PartNight | Sky::Cloud => "☁️",
        Sky::Fog => "🌫️",
        Sky::Shower => "🌦️",
        Sky::Rain => "🌧️",
        Sky::Snow => "🌨️",
        Sky::Storm => "⛈️",
    }
}
fn buttons() -> [(Zone, Rect); 5] {
    let at = |i: usize| rect(W - 162.0 + 30.0 * i as f32, 11.0, 28.0, 28.0);
    [(Zone::Raise, at(0)), (Zone::Locate, at(1)), (Zone::Refresh, at(2)), (Zone::Settings, at(3)), (Zone::Compact, at(4))]
}
/// The way from the list of places to the map.
fn map_button() -> Rect {
    rect(X, PAGE_H - 74.0, W - 2.0 * X, 40.0)
}
/// The map to choose on, and the button under it.
pub const CHART: Rect = rect(X, PAGE + 44.0, W - 2.0 * X, 330.0);
const CHOOSE: Rect = rect(X, PAGE + 44.0 + 330.0 + 38.0, W - 2.0 * X, 40.0);
fn close_button() -> Rect {
    rect(W - X - 40.0, PAGE, 40.0, 40.0)
}
fn place_row(i: usize) -> Rect {
    rect(X, PAGE + 74.0 + 44.0 * i as f32, W - 2.0 * X, 42.0)
}
fn score_row(i: usize) -> Rect {
    rect(X, PAGE + 66.0 + 72.0 * i as f32, W - 2.0 * X, 66.0)
}
fn setting_row(i: usize) -> Rect {
    rect(X, PAGE + 42.0 + ROW * i as f32, W - 2.0 * X, ROW - 3.0)
}
/// From one setting to the next.
const ROW: f32 = 38.0;
/// What a setting does, in a few words.
fn explained(k: Key) -> &'static str {
    match k {
        Key::Alerts => say::alerts_tip(),
        Key::Level => say::level_tip(),
        Key::Lead => say::lead_tip(),
        Key::Approach => say::approach_tip(),
        Key::Ending => say::ending_tip(),
        Key::Rainy => say::rainy_tip(),
        Key::Theme => say::theme_tip(),
        Key::SnowHail => say::snow_hail_tip(),
        Key::Warnings => say::warnings_tip(),
        Key::Trips => say::trips_tip(),
        Key::Score => say::score_tip(),
        Key::Night => say::night_tip(),
        Key::Sound => say::sound_tip(),
        Key::Desktop => say::desktop_tip(),
        Key::Startup => say::startup_tip(),
        Key::Updates => say::updates_tip(),
        Key::Language => say::language_tip(),
        Key::Test => say::test_tip(),
        // The trips page has its own text.
        Key::Home | Key::Work | Key::Go | Key::Back | Key::Lunch | Key::Length | Key::Days => "",
    }
}
fn segments(r: Rect, n: usize) -> Vec<Rect> {
    let w = match n { 2 => 66.0, 3 => 60.0, _ => 32.0 };
    (0..n).map(|k| rect(r.right() - 8.0 - w * (n - k) as f32, r.y + 5.5, w, 26.0)).collect()
}

/// What was worked out of the radar pictures to paint them, for the next time.
#[derive(Default)]
pub struct Rushes {
    /// The last ones, softened.
    soft: Vec<(Frame, Vec<u8>)>,
    /// How the rain moved from one to the next. The latest motion is not that of an hour ago.
    ways: Ways,
    /// For a single picture: wait for it.
    pub patient: bool,
}
/// `None` while it is being worked out, which takes a quarter of a second.
type Ways = std::sync::Arc<std::sync::Mutex<Vec<(Frame, Frame, Option<Option<Flow>>)>>>;
impl Rushes {
    fn way(&mut self, a: &Frame, b: &Frame) -> Option<Flow> {
        let mut l = self.ways.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = l.iter().find(|w| w.0.is(a) && w.1.is(b)) {
            return w.2.clone().flatten();
        }
        l.push((a.clone(), b.clone(), None));
        drop(l);
        let (a, b, ways) = (a.clone(), b.clone(), self.ways.clone());
        let work = move || {
            let f = Flow::new(&[a.clone(), b.clone()]);
            let mut l = ways.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(w) = l.iter_mut().find(|w| w.0.is(&a) && w.1.is(&b)) {
                w.2 = Some(f.clone());
            }
            f
        };
        if self.patient {
            return work();
        }
        std::thread::spawn(work);
        None
    }
    /// It does not rain any more.
    pub fn rest(&mut self) {
        self.soft.clear();
    }
}

impl View {
    /// The lines of the page shown.
    fn keys(&self) -> &'static [Key] {
        match self.page {
            Page::Settings => &KEYS,
            Page::Trips => &TRIP_KEYS,
            _ => &[],
        }
    }
    fn choices(&self, k: Key) -> Vec<String> {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        match k {
            Key::Level => own(&say::levels()),
            Key::Lead => LEADS.map(|l| l.to_string()).to_vec(),
            Key::Length => LENGTHS.map(|l| l.to_string()).to_vec(),
            Key::Theme => own(&say::themes()),
            Key::Language => own(&["Français", "English"]),
            Key::Days => own(&[say::weekdays(), say::every_day()]),
            Key::Go | Key::Back | Key::Lunch => {
                let at = self.cfg.trips[trip_of(k)].at;
                vec!["−".into(), format!("{:02}:{:02}", at / 60, at % 60), "+".into()]
            }
            _ => vec![],
        }
    }
    pub fn layout(&self) -> Layout {
        let w = W - 2.0 * X;
        let mut y = 122.0;
        let mut take = |h: f32, gap: f32| {
            let r = rect(X, y, w, h);
            y += h + gap;
            r
        };
        let update = self.update.is_some().then(|| take(26.0, 8.0));
        let warning = (!self.warnings.is_empty()).then(|| take(28.0, 8.0));
        let hour = take(62.0, 6.0);
        let spot = take(18.0, 0.0);
        let outlook = take(18.0, 0.0);
        let trust = take(18.0, 8.0);
        let map = take(MAP_H, 6.0);
        let nearest = take(18.0, 2.0);
        let line = take(LINE_H, 6.0);
        let tabs = take(26.0, 6.0);
        let strip = take(82.0, 0.0);
        let h = match self.page {
            Page::Home if self.cfg.compact => trust.bottom() + 12.0,
            Page::Home => strip.bottom() + if self.map_credits().is_empty() { 30.0 } else { 42.0 },
            Page::Places(_) => PAGE_H,
            Page::Chart(_) => CHOOSE.bottom() + 34.0,
            Page::Settings => setting_row(KEYS.len()).y + 6.0,
            Page::Trips => setting_row(TRIP_KEYS.len()).y + 92.0,
            Page::Score => score_row(SOURCES).y + 100.0,
        };
        Layout { update, warning, hour, spot, outlook, trust, map, nearest, line, tabs, strip, h }
    }
    /// The most room it can ever need.
    pub fn tallest(&mut self) -> f32 {
        let keep = (std::mem::replace(&mut self.warnings, vec![(1, 2)]), std::mem::replace(&mut self.cfg.compact, false), self.update.replace(String::new()));
        let h = self.layout().h.max(setting_row(KEYS.len()).y + 6.0);
        (self.warnings, self.cfg.compact, self.update) = keep;
        h
    }
    /// The map and what goes with it are on screen.
    pub fn full(&self) -> bool {
        matches!(self.page, Page::Home) && !self.cfg.compact
    }
    /// The list on the places page: the saved ones until something is typed.
    pub fn listed(&self) -> &[Place] {
        match &self.page {
            Page::Places(s) if s.text.is_empty() => &self.cfg.places,
            Page::Places(s) => &s.found,
            _ => &[],
        }
    }
    fn listing_saved(&self) -> bool {
        matches!(&self.page, Page::Places(s) if s.text.is_empty())
    }
    /// The saved places can be forgotten here, and one has to stay.
    fn forgetting(&self) -> bool {
        self.cfg.places.len() > 1 && matches!(&self.page, Page::Places(s) if s.text.is_empty() && s.end.is_none())
    }
    /// The first and last moments that can be shown.
    pub fn span(&self) -> (f32, f32) {
        let a = self.frames.first().map_or(0.0, |f| (f.seen() - self.now) as f32);
        // Without rain there is no motion to know, and none is needed.
        let sure = self.motion.is_some() || self.frames.last().is_some_and(|f| f.calm());
        (a.min(0.0), if sure { 3600.0 } else { 0.0 })
    }
    fn name_width(&self) -> f32 {
        // Close enough for a place to click.
        (self.cfg.place().name.chars().count() as f32 * 9.0).min(W - 220.0)
    }
    /// Where the data comes from, and the page each name leads to.
    fn credits(&self) -> Vec<(String, &'static str)> {
        let p = self.cfg.place();
        let ours = crate::net::ours(p.lat, p.lon);
        let all = [
            (true, "Météo-France", "https://meteofrance.com/"), (true, "RainViewer", "https://www.rainviewer.com/"), (true, "OPERA", "https://www.eumetnet.eu/"),
            (crate::net::in_reach(p.lat, p.lon), "DWD", "https://www.dwd.de/"), (!ours && crate::italy::in_reach(p.lat, p.lon), "Radar-DPC", "https://radar.protezionecivile.it/"),
            (true, "Open-Meteo", "https://open-meteo.com/"), (ours, "IGN", "https://geoservices.ign.fr/"),
            (true, say::licences(), "https://github.com/NicolasCayuela/rain-alert-widget#credits"),
        ];
        all.into_iter().filter(|c| c.0).map(|(_, n, u)| (n.into(), u)).collect()
    }
    /// The map abroad, on a line of its own, in the words and with the links that BKG asks for.
    fn map_credits(&self) -> Vec<(String, &'static str)> {
        let p = self.cfg.place();
        if crate::net::ours(p.lat, p.lon) {
            return vec![];
        }
        vec![(format!("© BKG {}", local(self.now).wYear), "https://www.bkg.bund.de"), ("dl-de/by-2-0".into(), "https://www.govdata.de/dl-de/by-2-0"), ("sources".into(), "https://sgx.geodatenzentrum.de/web_public/gdz/datenquellen/datenquellen_topplusopen.html")]
    }
    /// The page behind a point of the credits. Close enough for a name to click.
    pub fn credit_at(&self, x: f32, y: f32) -> &'static str {
        let below = self.map_credits();
        let l = if y > self.layout().h - 25.0 && !below.is_empty() { below } else { self.credits() };
        let all: usize = l.iter().map(|(n, _)| n.chars().count() + 3).sum();
        let each = ((W - 32.0) / all as f32).min(4.9);
        let mut end = 16.0;
        l.iter().find(|(n, _)| {
            end += (n.chars().count() as f32 + 3.0) * each;
            x < end
        }).unwrap_or(&l[l.len() - 1]).1
    }
    fn update_text(&self) -> Option<String> {
        self.update.as_ref().map(|v| format!("{} {v}", say::install()))
    }
    fn update_button(&self) -> Option<Rect> {
        // Close enough for a button to click.
        let n = self.update_text()?.chars().count() as f32;
        self.layout().update.map(|r| rect(r.x, r.y, 44.0 + n * 6.6, r.h))
    }
    pub fn zone(&self, x: f32, y: f32) -> Option<Zone> {
        if let Some(b) = buttons().iter().find(|b| b.1.contains(x, y)) {
            return Some(b.0);
        }
        if (4.0..42.0).contains(&y) && x > 8.0 && x < self.name_width() + 46.0 {
            return Some(Zone::Places);
        }
        if matches!(self.page, Page::Home) && self.update_button().is_some_and(|b| b.contains(x, y)) {
            return Some(Zone::Update);
        }
        match &self.page {
            Page::Places(_) => {
                if close_button().contains(x, y) {
                    return Some(Zone::Close);
                }
                if self.listed().len() < 8 + self.listing_saved() as usize && map_button().contains(x, y) {
                    return Some(Zone::OnMap);
                }
                let i = (0..self.listed().len()).find(|i| place_row(*i).contains(x, y))?;
                Some(if self.forgetting() && x > W - X - 38.0 { Zone::Forget(i) } else { Zone::Pick(i) })
            }
            Page::Chart(_) => {
                let on = |r: Rect| r.offset(CHART.x, CHART.y);
                [(close_button(), Zone::Close), (on(PLUS), Zone::Plus), (on(MINUS), Zone::Minus), (CHART, Zone::Chart), (CHOOSE, Zone::Choose)].iter().find(|z| z.0.contains(x, y)).map(|z| z.1)
            }
            Page::Settings | Page::Trips | Page::Score => {
                if close_button().contains(x, y) {
                    return Some(Zone::Close);
                }
                let keys = self.keys();
                let i = (0..keys.len()).find(|i| setting_row(*i).contains(x, y))?;
                let n = self.choices(keys[i]).len();
                if n == 0 {
                    return Some(Zone::Set(keys[i], 0));
                }
                segments(setting_row(i), n).iter().position(|s| s.contains(x, y)).map(|k| Zone::Set(keys[i], k))
            }
            Page::Home if self.cfg.compact => None,
            Page::Home => {
                let l = self.layout();
                let within = |r: Rect, b: Rect| r.offset(b.x, b.y);
                let half = rect(l.tabs.x, l.tabs.y, l.tabs.w / 2.0, l.tabs.h);
                [
                    (within(PLUS, l.map), Zone::Plus), (within(MINUS, l.map), Zone::Minus), (within(PLAY, l.line), Zone::Play), (within(RAIL, l.line), Zone::Line), (l.map, Zone::Map),
                    (half, Zone::Tab(false)), (half.offset(half.w, 0.0), Zone::Tab(true)), (rect(X, l.strip.bottom() + 4.0, W - 2.0 * X, l.h - l.strip.bottom() - 10.0), Zone::Credits),
                ].iter().find(|z| z.0.contains(x, y)).map(|z| z.1)
            }
        }
    }
    /// The setting whose line is under a point, wherever on the line. No gap from one to the next.
    pub fn setting_at(&self, x: f32, y: f32) -> Option<Key> {
        let there = matches!(self.page, Page::Settings);
        KEYS.iter().enumerate().find(|(i, _)| there && { let r = setting_row(*i); rect(r.x, r.y - 1.5, r.w, ROW).contains(x, y) }).map(|(_, k)| *k)
    }
    /// Next to the line it explains, never over it.
    fn draw_tip(&self, p: &mut Painter) {
        let Some((i, k)) = self.tip.and_then(|t| KEYS.iter().position(|k| *k == t).map(|i| (i, t))) else { return };
        let (c, r, s) = (&self.pal, setting_row(i), explained(k));
        let w = r.w - 24.0;
        let h = p.height(s, 12.0, 400, w).ceil() + 16.0;
        let y = if r.bottom() + 2.0 + h > self.layout().h - 4.0 { r.y - 2.0 - h } else { r.bottom() + 2.0 };
        let b = rect(r.x, y, r.w, h);
        p.fill(b.inset(-1.0, -1.0), 11.0, c.accent.mix(c.solid, 0.45));
        p.fill(b, 10.0, c.solid.mix(Color::WHITE, 0.1));
        p.text(s, rect(b.x + 12.0, b.y + 8.0, w, h - 8.0), TextStyle { wrap: true, ..style(12.0, 400, c.text) });
    }
    /// The moment under a point of the time line. "Now" is easy to hit.
    pub fn time_at(&self, x: f32) -> f32 {
        let (a, b) = self.span();
        let t = a + ((x - X - RAIL.x) / RAIL.w).clamp(0.0, 1.0) * (b - a);
        if t.abs() < (b - a) * 0.025 { 0.0 } else { t }
    }
    /// Whether rain is on the map, or will be within the hour.
    pub fn lively(&self) -> bool {
        let Some(f) = self.frames.last().filter(|f| !f.calm()) else { return false };
        let k = 2f32.powi(self.scale as i32 - self.cfg.zoom as i32) * self.dpi;
        let v = self.motion.as_ref().map_or((0.0, 0.0), |m| m.mean);
        let side = |half: f32, v: f32| {
            let c = SIDE as f32 / 2.0;
            let far = v * 7.0;
            (((c - half - far.max(0.0)).max(0.0) as i64), ((c + half - far.min(0.0)).min(SIDE as f32) as i64))
        };
        let ((x0, x1), (y0, y1)) = (side(MAP_W / 2.0 * k, v.0), side(MAP_H / 2.0 * k, v.1));
        (y0..y1).any(|y| (x0..x1).any(|x| f.at(x, y) >= RAIN))
    }

    /// Everything but the map and the time line.
    pub fn draw_base(&self, p: &mut Painter) {
        let c = &self.pal;
        self.draw_header(p);
        match &self.page {
            Page::Places(s) => return self.draw_places(p, s),
            Page::Chart(s) => return self.draw_chart(p, s),
            Page::Settings | Page::Trips => {
                self.draw_settings(p);
                return self.draw_tip(p);
            }
            Page::Score => return self.draw_score(p),
            Page::Home => {}
        }
        let l = self.layout();
        let mut room = W - 32.0;
        if let Some(w) = &self.weather {
            if let Some(t) = w.temp {
                let t = format!("{}°", say::degrees(t));
                p.text(&t, rect(16.0, 40.0, W - 32.0, 40.0), aligned(Align::Right, style(30.0, 300, c.text)));
                room -= p.measure(&t, 30.0, 300) + 8.0;
            }
            fitted(p, &say::conditions(w), rect(16.0, 98.0, W - 32.0, 18.0), style(12.0, 400, c.dim));
        }
        let title = say::title(&self.state);
        let mut size = 24.0;
        while p.measure(&title, size, 600) > room && size > 15.0 {
            size -= 1.0;
        }
        let color = if self.state.raining() { level_color(c, self.state.level) } else { c.text };
        p.text(&title, rect(16.0, 44.0 + (24.0 - size) * 0.7, room, 34.0), style(size, 600, color));
        fitted(p, &self.note.map_or_else(|| say::detail(&self.state), Into::into), rect(16.0, 78.0, W - 32.0, 20.0), style(13.0, 500, c.text.alpha(0.85)));

        if let (Some(r), Some(t)) = (self.update_button(), self.update_text()) {
            p.fill(r, 13.0, if self.hover == Some(Zone::Update) { c.accent } else { c.accent.alpha(0.88) });
            p.icon('\u{E896}', rect(r.x + 10.0, r.y, 16.0, r.h), 12.0, c.on_accent);
            p.text(&t, rect(r.x + 32.0, r.y + 4.0, r.w - 34.0, 18.0), style(12.5, 600, c.on_accent));
        }
        if let Some(r) = l.warning {
            let color = match self.warnings[0].1 { 2 => rgb(0xfacc15), 3 => rgb(0xfb923c), _ => c.bad };
            // Yellow on white cannot be read.
            let color = if c.dark { color } else { color.mix(Color::BLACK, 0.45) };
            p.fill(r, 9.0, color.alpha(0.16));
            p.icon('\u{E7BA}', rect(r.x + 8.0, r.y, 18.0, r.h), 12.0, color);
            fitted(p, &say::warning(&self.warnings), rect(r.x + 32.0, r.y + 5.5, r.w - 40.0, 18.0), style(12.0, 500, color));
        }
        self.draw_hour(p, l.hour);
        if self.foreseen {
            let s = style(12.0, 500, self.spell.map_or(c.dim, |s| level_color(c, s.level)));
            fitted(p, &say::spot(self.spell.as_ref(), self.spell_form, self.now), l.spot.inset(4.0, 0.0), s);
        }
        if let Some(w) = &self.weather {
            fitted(p, &say::outlook(w, self.now), l.outlook.inset(4.0, 0.0), style(12.0, 400, c.dim));
        }
        let (yes, all) = self.votes.count();
        let color = if yes > 0 && yes < all { c.warn } else { c.good };
        fitted(p, &say::agreement(&self.votes), l.trust.inset(4.0, 0.0), style(12.0, 400, color.alpha(0.9)));
        if self.cfg.compact {
            return;
        }
        if !self.frames.is_empty() {
            let hours = self.weather.as_ref().map_or(&[][..], |w| &w.hours);
            let front = self.front.filter(|f| self.now - f.t < 75 * 60);
            let (near, front) = match self.nearest {
                // What is close matters most, unless a front is on its way behind it.
                Some(n) if n.km < 60.0 || front.is_none_or(|f| f.eta.is_none()) => (Some(n), None),
                n => (n, front),
            };
            let s = front.map_or_else(|| say::nearest(near.as_ref()), |f| say::front(&f, hours, self.now));
            fitted(p, &s, l.nearest.inset(4.0, 0.0), style(12.0, 500, if near.is_some() || front.is_some() { c.dim } else { c.faint }));
        }
        self.draw_forecast(p, &l);
        let when = self.updated.map_or(String::new(), |t| format!("  ·  {}", clock(t)));
        let color = if self.hover == Some(Zone::Credits) { c.dim } else { c.faint };
        let line = |l: Vec<(String, &str)>| l.into_iter().map(|c| c.0).collect::<Vec<_>>().join(" · ");
        let (data, map) = (line(self.credits()), line(self.map_credits()));
        let last = rect(16.0, l.h - 24.0, W - 32.0, 16.0);
        if map.is_empty() {
            fitted(p, &(data + &when), last, style(10.0, 400, color));
        } else {
            fitted(p, &data, last.offset(0.0, -13.0), style(10.0, 400, color));
            fitted(p, &(map + &when), last, style(10.0, 400, color));
        }
    }

    fn draw_header(&self, p: &mut Painter) {
        let c = &self.pal;
        let name = &self.cfg.place().name;
        let w = p.measure(name, 15.0, 600).min(W - 220.0);
        if self.hover == Some(Zone::Places) {
            p.fill(rect(8.0, 10.0, w + 36.0, 30.0), 10.0, c.glow);
        }
        p.text(name, rect(16.0, 14.0, w + 2.0, 22.0), style(15.0, 600, c.text));
        p.icon('\u{E70D}', rect(22.0 + w, 16.0, 12.0, 20.0), 9.0, c.dim);
        for (z, r) in buttons() {
            if self.hover == Some(z) || (z == Zone::Settings && matches!(self.page, Page::Settings | Page::Trips | Page::Score)) {
                p.fill(r, 9.0, c.track);
            }
            let glyph = match z {
                Zone::Locate => {
                    // Cross hairs.
                    let (x, y) = r.center_point();
                    p.stroke(rect(x - 5.5, y - 5.5, 11.0, 11.0), 5.5, 1.2, c.dim);
                    p.circle(x, y, 2.0, c.dim);
                    for (dx, dy, w, h) in [(-0.6, -8.0, 1.2, 3.0), (-0.6, 5.0, 1.2, 3.0), (-8.0, -0.6, 3.0, 1.2), (5.0, -0.6, 3.0, 1.2)] {
                        p.fill(rect(x + dx, y + dy, w, h), 0.0, c.dim);
                    }
                    continue;
                }
                // A pin, upright while it holds the widget in front.
                Zone::Raise => if self.raised { '\u{E840}' } else { '\u{E718}' },
                Zone::Refresh => '\u{E72C}',
                Zone::Settings => '\u{E713}',
                _ if self.cfg.compact => '\u{E70D}',
                _ => '\u{E70E}',
            };
            p.icon(glyph, r, if z == Zone::Compact { 11.0 } else { 14.0 }, if z == Zone::Raise && self.raised { c.accent } else { c.dim });
        }
    }

    /// The hour to come, in steps of five minutes.
    fn draw_hour(&self, p: &mut Painter, r: Rect) {
        let c = &self.pal;
        p.fill(r, 12.0, c.card);
        let (x0, base) = (r.x + 10.0, r.y + 40.0);
        let step = (r.w - 20.0) / 12.0;
        for i in 0..12 {
            let (h, color) = match level_at(&self.slots, self.now + i * 300 + 150) {
                None | Some(0) => (3.0, c.track),
                Some(1) => (3.0, c.accent.alpha(0.35)),
                Some(n) => ([12.0, 21.0, 30.0][n.min(4) as usize - 2], level_color(c, n)),
            };
            p.fill(rect(x0 + step * i as f32 + 2.0, base - h, step - 4.0, h), 2.5, color);
        }
        let s = style(10.0, 400, c.faint);
        let y = r.y + 44.0;
        p.text(say::now(), rect(x0 + 2.0, y, 80.0, 14.0), s);
        p.text(&clock(self.now + 1800), rect(r.cx() - 40.0, y, 80.0, 14.0), aligned(Align::Center, s));
        p.text(&clock(self.now + 3600), rect(r.right() - 92.0, y, 80.0, 14.0), aligned(Align::Right, s));
    }

    fn draw_forecast(&self, p: &mut Painter, l: &Layout) {
        let c = &self.pal;
        let o = l.tabs;
        p.fill(o, 9.0, c.well);
        for (days, s) in [(false, say::next_hours()), (true, say::next_days())] {
            let r = rect(o.x + if days { o.w / 2.0 } else { 0.0 }, o.y, o.w / 2.0, o.h).inset(2.0, 2.0);
            let on = self.days == days;
            if on || self.hover == Some(Zone::Tab(days)) {
                p.fill(r, 7.0, if on { c.raised } else { c.glow });
            }
            p.text(s, rect(r.x, r.y + 3.0, r.w, 16.0), aligned(Align::Center, style(12.0, 500, if on { c.text } else { c.dim })));
        }
        let b = l.strip;
        let Some(w) = &self.weather else {
            return p.text(say::loading_forecast(), rect(b.x, b.y + 30.0, b.w, 20.0), aligned(Align::Center, style(12.0, 400, c.faint)));
        };
        struct Cell {
            head: String,
            sky: Sky,
            temps: (f32, Option<f32>),
            mm: f32,
        }
        let cells: Vec<Cell> = if self.days {
            let days = w.days.iter().filter(|d| d.t + 86_400 > self.now).take(6);
            days.enumerate().map(|(i, d)| {
                // Noon, so that no time zone can shift the date.
                let n = local(d.t + 43_200);
                Cell { head: if i == 0 { say::today().into() } else { say::day(n.wDayOfWeek, n.wDay) }, sky: d.sky, temps: (d.max, Some(d.min)), mm: d.mm }
            }).collect()
        } else {
            w.hours.iter().filter(|h| h.t > self.now).take(8).map(|h| Cell { head: say::hour(local(h.t).wHour), sky: h.sky, temps: (h.temp, None), mm: h.mm }).collect()
        };
        let step = b.w / cells.len().max(1) as f32;
        for (i, cell) in cells.iter().enumerate() {
            let r = rect(b.x + step * i as f32, b.y, step, b.h);
            let mid = |p: &mut Painter, s: &str, y: f32, f: TextStyle| p.text(s, rect(r.x - 6.0, r.y + y, r.w + 12.0, 26.0), aligned(Align::Center, f));
            mid(p, &cell.head, 2.0, style(11.0, 400, c.dim));
            mid(p, emoji(cell.sky), 18.0, style(17.0, 400, c.text));
            let high = format!("{}°", say::degrees(cell.temps.0));
            if let Some(low) = cell.temps.1 {
                p.text(&high, rect(r.x, r.y + 44.0, r.w / 2.0 + 1.0, 20.0), aligned(Align::Right, style(13.0, 600, c.text)));
                p.text(&format!("{}°", say::degrees(low)), rect(r.x + r.w / 2.0 + 4.0, r.y + 45.0, r.w / 2.0, 20.0), style(12.0, 400, c.faint));
            } else {
                mid(p, &high, 44.0, style(13.0, 600, c.text));
            }
            if cell.mm >= 0.1 {
                mid(p, &say::water(cell.mm), 63.0, style(10.0, 600, c.accent));
            } else {
                mid(p, "–", 63.0, style(10.0, 400, c.faint));
            }
        }
    }

    fn draw_places(&self, p: &mut Painter, s: &Search) {
        let c = &self.pal;
        p.text("© OpenStreetMap contributors · GeoNames · IGN", rect(X + 4.0, PAGE_H - 24.0, W - 32.0, 16.0), style(10.5, 400, c.faint));
        let field = rect(X, PAGE, W - 2.0 * X, 40.0);
        p.fill(field, 12.0, c.well);
        p.stroke(field, 12.0, 1.0, c.accent.alpha(0.6));
        p.icon('\u{E721}', rect(field.x + 10.0, field.y, 18.0, 40.0), 14.0, c.dim);
        let inside = rect(field.x + 36.0, field.y + 10.0, field.w - 80.0, 22.0);
        if s.text.is_empty() {
            p.text(say::search_hint(), inside.offset(4.0, 0.0), style(14.0, 400, c.faint));
        }
        // Long text: its end is what matters while typing.
        let mut shown = s.text.as_str();
        while p.measure(shown, 14.0, 400) > inside.w {
            let mut l = shown.chars();
            l.next();
            shown = l.as_str();
        }
        let w = p.measure(shown, 14.0, 400);
        p.text(shown, rect(inside.x, inside.y, w + 4.0, inside.h), style(14.0, 400, c.text));
        p.fill(rect(inside.x + w + 1.0, inside.y + 1.0, 1.5, 18.0), 0.0, c.accent);
        p.icon('\u{E711}', close_button(), 11.0, if self.hover == Some(Zone::Close) { c.text } else { c.dim });

        // Always there for the saved ones, and under the results as long as they leave room.
        if self.listed().len() < 8 + self.listing_saved() as usize {
            let r = map_button();
            p.fill(r, 11.0, if self.hover == Some(Zone::OnMap) { c.track } else { c.card });
            p.icon('\u{E707}', rect(r.x + 12.0, r.y, 18.0, r.h), 14.0, c.accent);
            p.text(say::on_map(), rect(r.x + 38.0, r.y + 10.5, r.w - 70.0, 20.0), style(13.0, 500, c.text));
            p.icon('\u{E76C}', rect(r.right() - 30.0, r.y, 20.0, r.h), 9.0, c.faint);
        }
        let saved = self.listing_saved();
        let head = match s.message {
            Some(m) => m(),
            None if saved && s.end.is_some() => [say::pick_home(), say::pick_work()][s.end.unwrap_or(0).min(1)],
            None if saved => say::saved(),
            None if s.found.is_empty() => "",
            None => say::results(),
        };
        p.text(head, rect(X + 4.0, PAGE + 52.0, W - 32.0, 18.0), style(12.0, 500, c.dim));
        for (i, place) in self.listed().iter().enumerate() {
            let r = place_row(i);
            let on = saved && s.end.is_none() && i == self.cfg.active;
            if on {
                p.fill(r, 10.0, c.accent.alpha(0.14));
            }
            if matches!(self.hover, Some(Zone::Pick(j) | Zone::Forget(j)) if j == i) {
                p.fill(r, 10.0, c.glow);
            }
            let mut left = r.x + 12.0;
            if saved {
                // The bell says where the alerts come from.
                p.icon(if on { '\u{EA8F}' } else { '\u{E81D}' }, rect(left, r.y, 16.0, r.h), 13.0, if on { c.accent } else { c.faint });
                left += 26.0;
            }
            // Abroad it holds a town and a country.
            let hint = p.measure(&place.hint, 12.0, 400).clamp(80.0, 170.0) + 2.0;
            let right = r.right() - if saved { 116.0 } else { hint + 20.0 };
            p.text(&place.name, rect(left, r.y + if saved { 4.0 } else { 11.0 }, right - left, 20.0), style(14.0, 500, c.text));
            if saved {
                p.text(&place.hint, rect(left, r.y + 22.0, right - left, 16.0), style(11.0, 400, c.faint));
                if let Some(st) = s.states.get(i).copied().flatten() {
                    let color = if st.raining() { level_color(c, st.level) } else { c.dim };
                    p.text(&say::short(&st), rect(right, r.y + 11.0, 74.0, 20.0), aligned(Align::Right, style(12.0, 600, color)));
                }
                if self.forgetting() {
                    p.icon('\u{E74D}', rect(r.right() - 38.0, r.y, 34.0, r.h), 12.0, if self.hover == Some(Zone::Forget(i)) { c.bad } else { c.faint });
                }
            } else {
                p.text(&place.hint, rect(r.right() - 12.0 - hint, r.y + 12.0, hint, 20.0), aligned(Align::Right, style(12.0, 400, c.dim)));
            }
        }
    }

    fn draw_chart(&self, p: &mut Painter, s: &Chart) {
        let c = &self.pal;
        let title = match s.end { Some(e) => [say::pick_home(), say::pick_work()][e.min(1)], None => say::on_map() };
        fitted(p, title, rect(16.0, PAGE + 8.0, W - 76.0, 26.0), style(17.0, 600, c.text));
        p.icon('\u{E711}', close_button(), 11.0, if self.hover == Some(Zone::Close) { c.text } else { c.dim });
        let m = on_map();
        p.inner(CHART, |p| {
            let a = p.area();
            p.clip(a);
            p.fill(a, 0.0, rgb(0x14181e));
            if let Some((b, lat, lon, zoom)) = &s.map {
                // Where that map lies by now, until the next one comes.
                let k = 2f64.powi(s.zoom as i32 - *zoom as i32);
                let (from, to) = (radar::world(*lat, *lon, s.zoom), radar::world(s.lat, s.lon, s.zoom));
                let (w, h) = (b.w as f32 / self.dpi * k as f32, b.h as f32 / self.dpi * k as f32);
                let (dx, dy) = (((from.0 - to.0) as f32) / self.dpi, ((from.1 - to.1) as f32) / self.dpi);
                p.image_linear(b, rect(a.cx() + dx - w / 2.0, a.cy() + dy - h / 2.0, w, h), 1.0);
            }
            let (x, y) = a.center_point();
            p.circle(x, y, 11.0, rgb(0x2f8cff).alpha(0.25));
            p.circle(x, y, 6.0, Color::WHITE);
            p.circle(x, y, 4.2, rgb(0x1f7bff));
            for (r, glyph, z, end) in [(PLUS, '\u{E710}', Zone::Plus, s.zoom == CHART_ZOOM.1), (MINUS, '\u{E738}', Zone::Minus, s.zoom == CHART_ZOOM.0)] {
                p.fill(r, 8.0, rgb(DARK));
                if self.hover == Some(z) && !end {
                    p.fill(r, 8.0, m.raised);
                }
                p.icon(glyph, r, 11.0, if end { m.faint } else { m.text });
            }
            p.unclip();
        });
        p.stroke(CHART, 0.0, 1.0, c.line);
        fitted(p, if s.failed { say::no_map() } else { say::map_help() }, rect(X + 4.0, CHART.bottom() + 9.0, CHART.w - 8.0, 20.0), aligned(Align::Center, style(12.0, 400, if s.failed { c.warn } else { c.dim })));
        p.fill(CHOOSE, 12.0, if self.hover == Some(Zone::Choose) { c.accent } else { c.accent.alpha(0.88) });
        p.text(if s.naming { say::naming() } else { say::choose_here() }, rect(CHOOSE.x, CHOOSE.y + 10.0, CHOOSE.w, 22.0), aligned(Align::Center, style(14.0, 600, c.on_accent)));
        let from = if crate::net::ours(s.lat, s.lon) { "IGN".to_string() } else { format!("© BKG {} · dl-de/by-2-0", local(self.now).wYear) };
        p.text(&format!("{from} · © OpenStreetMap contributors"), rect(X + 4.0, CHOOSE.bottom() + 10.0, W - 32.0, 16.0), style(10.5, 400, c.faint));
    }

    fn draw_settings(&self, p: &mut Painter) {
        let c = &self.pal;
        let g = &self.cfg;
        p.text(if matches!(self.page, Page::Trips) { say::trips() } else { say::settings() }, rect(16.0, PAGE + 6.0, 200.0, 26.0), style(18.0, 600, c.text));
        p.icon('\u{E711}', close_button(), 11.0, if self.hover == Some(Zone::Close) { c.text } else { c.dim });
        for (i, k) in self.keys().iter().copied().enumerate() {
            let r = setting_row(i);
            let list = self.choices(k);
            let place = |i: usize| g.ends[i].as_ref().map_or(say::choose().to_string(), |p: &Place| p.name.clone());
            let mut times: Vec<_> = g.trips.iter().filter(|t| t.on).map(|t| t.at).collect();
            times.sort();
            let count: Vec<_> = times.iter().map(|t| format!("{:02}:{:02}", t / 60, t % 60)).collect();
            // What stands at the end of a line that leads somewhere.
            let leads = match k {
                Key::Trips => Some(if count.is_empty() { say::none().into() } else { count.join(" · ") }),
                Key::Score => Some(self.score.tally[0].caught().map_or(String::new(), |c| format!("{c}{}%", if say::english() { "" } else { " " }))),
                Key::Home => Some(place(0)),
                Key::Work => Some(place(1)),
                _ => None,
            };
            p.fill(r, 11.0, if list.is_empty() && self.hover == Some(Zone::Set(k, 0)) { c.track } else { c.card });
            let (name, switch, chosen) = match k {
                Key::Alerts => (say::alerts(), Some(g.alerts), None),
                Key::Approach => (say::approach(), Some(g.approach), None),
                Key::Level => (say::from_level(), None, Some(g.min_level as usize - 2)),
                Key::Lead => (say::reminder(), None, LEADS.iter().position(|l| *l == g.lead)),
                Key::Night => (say::night(), Some(g.quiet_nights), None),
                Key::Warnings => (say::warnings(), Some(g.warnings), None),
                Key::SnowHail => (say::snow_hail(), Some(g.snow_hail), None),
                Key::Sound => (say::sound(), Some(g.sound), None),
                Key::Startup => (say::startup(), Some(self.startup), None),
                Key::Updates => (say::updates(), Some(g.updates), None),
                Key::Language => (say::language(), None, Some(g.english as usize)),
                Key::Test => (say::test(), None, None),
                Key::Ending => (say::ending(), Some(g.ending), None),
                Key::Rainy => (say::rainy(), Some(g.rainy), None),
                Key::Desktop => (say::desktop(), Some(g.desktop), None),
                Key::Theme => (say::theme(), None, Some(g.theme as usize)),
                Key::Trips => (say::trips(), None, None),
                Key::Score => (say::score(), None, None),
                Key::Home => (say::home(), None, None),
                Key::Work => (say::work(), None, None),
                Key::Go => (say::go(), None, g.trips[0].on.then_some(1)),
                Key::Back => (say::back(), None, g.trips[1].on.then_some(1)),
                Key::Lunch => (say::lunch(), None, g.trips[2].on.then_some(1)),
                Key::Length => (say::trip_minutes(), None, LENGTHS.iter().position(|l| *l == g.trip_minutes)),
                Key::Days => (say::trip_days(), None, Some(g.weekends as usize)),
            };
            p.text(name, rect(r.x + 12.0, r.y + 9.0, r.w - 60.0, 20.0), style(13.0, 500, c.text));
            if let Some(on) = switch {
                let b = rect(r.right() - 48.0, r.y + 8.5, 36.0, 20.0);
                p.fill(b, 10.0, if on { c.accent } else { c.track });
                p.circle(if on { b.right() - 10.0 } else { b.x + 10.0 }, b.cy(), 7.0, if on { c.on_accent } else { Color::WHITE });
            } else if k == Key::Test {
                p.icon('\u{EA8F}', rect(r.right() - 42.0, r.y, 30.0, r.h), 14.0, c.dim);
            }
            if let Some(mut t) = leads {
                let room = r.w - 124.0;
                if p.measure(&t, 12.0, 400) > room {
                    while p.measure(&t, 12.0, 400) > room - 10.0 {
                        t.pop();
                    }
                    t += "…";
                }
                p.text(&t, rect(r.right() - 34.0 - room, r.y + 10.0, room, 18.0), aligned(Align::Right, style(12.0, 400, c.dim)));
                p.icon('\u{E76C}', rect(r.right() - 30.0, r.y, 20.0, r.h), 9.0, c.faint);
            }
            let s = segments(r, list.len());
            if let (Some(a), Some(z)) = (s.first(), s.last()) {
                p.fill(rect(a.x, a.y, z.right() - a.x, a.h), 8.0, c.well);
            }
            for (j, (s, t)) in s.iter().zip(&list).enumerate() {
                let on = chosen == Some(j);
                if on || self.hover == Some(Zone::Set(k, j)) {
                    p.fill(s.inset(2.0, 2.0), 6.0, if on { c.accent } else { c.track });
                }
                p.text(t, rect(s.x, s.y + 5.0, s.w, 16.0), aligned(Align::Center, style(11.5, 500, if on { c.on_accent } else { c.dim })));
            }
        }
        if matches!(self.page, Page::Trips) {
            let y = setting_row(TRIP_KEYS.len()).y;
            p.text(say::trips_help(), rect(16.0, y + 4.0, W - 32.0, 80.0), TextStyle { wrap: true, ..style(11.5, 400, c.dim) });
        }
    }

    fn draw_score(&self, p: &mut Painter) {
        let c = &self.pal;
        p.text(say::score(), rect(16.0, PAGE + 6.0, 240.0, 26.0), style(18.0, 600, c.text));
        p.text(&format!("{} · {}", self.cfg.place().name, say::since(self.score.since)), rect(16.0, PAGE + 36.0, W - 32.0, 18.0), style(12.0, 400, c.dim));
        p.icon('\u{E711}', close_button(), 11.0, if self.hover == Some(Zone::Close) { c.text } else { c.dim });
        let mut rows = vec![(0, say::this_widget()), (1, "Météo-France"), (2, "Radar"), (3, "ICON")];
        rows.retain(|r| r.0 != 1 || !self.abroad);
        let end = score_row(rows.len()).y;
        for (row, (i, name)) in rows.into_iter().enumerate() {
            let (r, t) = (score_row(row), self.score.tally[i]);
            p.fill(r, 11.0, if i == 0 { c.accent.alpha(0.14) } else { c.card });
            p.text(name, rect(r.x + 12.0, r.y + 8.0, 120.0, 20.0), style(13.0, 600, c.text));
            for (j, (what, n, of, share, color)) in [(say::caught(), t.hit, t.seen, t.caught(), c.accent), (say::false_alarms(), t.wrong, t.said, t.false_alarms(), c.warn)].into_iter().enumerate() {
                let w = (r.w - 36.0) / 2.0;
                let x = r.x + 12.0 + (w + 12.0) * j as f32;
                // Too little to judge by yet: say how far along it is.
                let text = share.map_or_else(|| format!("{what} : {n}/{of}"), |s| format!("{what} : {s} %"));
                p.text(&if say::english() { text.replace(" :", ":").replace(" %", "%") } else { text }, rect(x, r.y + 28.0, w + 8.0, 18.0), style(11.0, 400, c.dim));
                p.fill(rect(x, r.y + 50.0, w, 4.0), 2.0, c.track);
                if let Some(s) = share.filter(|s| *s > 0) {
                    p.fill(rect(x, r.y + 50.0, w * s as f32 / 100.0, 4.0), 2.0, color);
                }
            }
        }
        p.text(say::score_help(), rect(16.0, end + 4.0, W - 32.0, 90.0), TextStyle { wrap: true, ..style(11.5, 400, c.dim) });
    }

    pub fn draw_line(&self, p: &mut Painter) {
        let c = &self.pal;
        p.fill(PLAY, 14.0, if self.hover == Some(Zone::Play) { c.raised } else { c.track });
        p.icon(if self.playing { '\u{E769}' } else { '\u{E768}' }, PLAY, 12.0, c.text);
        let (a, b) = self.span();
        if b - a < 60.0 {
            return;
        }
        let x = |t: f32| RAIL.x + (t - a) / (b - a) * RAIL.w;
        let y = RAIL.y + 8.0;
        p.fill(rect(RAIL.x, y - 2.0, RAIL.w, 4.0), 2.0, c.track);
        // What is to come is an estimate, and looks lighter.
        p.fill(rect(x(0.0), y - 2.0, x(b) - x(0.0), 4.0), 2.0, c.accent.alpha(0.3));
        let at = x(self.t.clamp(a, b));
        p.fill(rect(RAIL.x, y - 2.0, at - RAIL.x, 4.0), 2.0, c.accent);
        p.fill(rect(x(0.0) - 0.75, y - 6.0, 1.5, 12.0), 0.0, c.dim);
        if !c.dark {
            p.circle(at, y, 7.5, c.accent);
        }
        p.circle(at, y, 6.0, Color::WHITE);
        let label = |s: &str, x: f32, al: Align| p.text(s, rect(x - 50.0, y + 8.0, 100.0, 14.0), aligned(al, style(10.0, 400, c.faint)));
        label(say::hour_ago(), RAIL.x + 50.0, Align::Left);
        if b > 0.0 {
            label(say::now(), x(0.0), Align::Center);
            label(say::hour_ahead(), RAIL.right() - 50.0, Align::Right);
        } else {
            label(say::now(), RAIL.right() - 50.0, Align::Right);
        }
    }

    /// The whole map at once, for pictures of the widget.
    pub fn draw_map(&self, p: &mut Painter) {
        self.draw_ground(p);
        if let Some(b) = self.rain(self.t, 0.0, &mut Rushes { patient: true, ..Default::default() }) {
            p.image_linear(&b, rect(0.0, 0.0, MAP_W, MAP_H), 1.0);
        }
        self.draw_front(p);
        p.inner(rect(LABEL_X, LABEL_X, LABEL_W, LABEL_H), |p| self.draw_label(p));
    }
    pub fn draw_ground(&self, p: &mut Painter) {
        p.fill(p.area(), 0.0, rgb(0x14181e));
        if let Some(m) = &self.map {
            p.image(m, rect(0.0, 0.0, m.w as f32 / self.dpi, m.h as f32 / self.dpi), 0.0, 1.0);
        }
    }
    /// The pictures before and after a moment, in seconds from now, and that moment, on their clock.
    pub fn rain_at(&self, t: f32) -> Option<(&Frame, Option<&Frame>, i64)> {
        // Which may be a little behind.
        let t = self.now + t as i64 + self.frames.iter().map(|f| f.t - f.seen()).max().unwrap_or(0);
        let i = self.frames.iter().rposition(|f| f.t <= t).unwrap_or(0);
        let (a, b) = (self.frames.get(i)?, self.frames.get(i + 1));
        Some((a, b.filter(|_| t >= a.t), t))
    }
    /// How far the rain as a whole moves on the map in some seconds.
    /// `way`: its motion, in pixels in ten minutes.
    pub fn drift(&self, way: (f32, f32), s: f32) -> (f32, f32) {
        let k = 2f32.powi(self.cfg.zoom as i32 - self.scale as i32) / self.dpi * s / 600.0;
        (way.0 * k, way.1 * k)
    }
    /// How the rain as a whole moves at a moment.
    pub fn way(&self, t: f32, rushes: &mut Rushes) -> (f32, f32) {
        let own = self.rain_at(t).and_then(|(a, b, _)| Some(rushes.way(a, b?)?.mean));
        own.or(self.motion.as_ref().map(|m| m.mean)).unwrap_or_default()
    }
    /// The rain of a moment, for the whole map and `more` around it. `rushes`: what is known
    /// of the pictures from the last time.
    pub fn rain(&self, t: f32, more: f32, rushes: &mut Rushes) -> Option<Rc<Bitmap>> {
        let (a, b, t) = self.rain_at(t)?;
        if a.calm() && b.is_none_or(Frame::calm) {
            return None;
        }
        let way = b.and_then(|b| rushes.way(a, b));
        rushes.ways.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| self.frames.iter().any(|f| f.is(&w.0)));
        let soft = &mut rushes.soft;
        soft.retain(|s| s.0.is(a) || b.is_some_and(|b| s.0.is(b)));
        for f in [Some(a), b].into_iter().flatten() {
            if !soft.iter().any(|s| s.0.is(f)) {
                soft.push((f.clone(), f.soft()));
            }
        }
        let get = |f: &Frame| soft.iter().find(|s| s.0.is(f)).map_or(&[][..], |s| &s.1[..]);
        let film = radar::Film { from: get(a), to: b.map(get), since: (t - a.t) as f32 / 600.0, until: b.map_or(0.0, |b| (b.t - t) as f32 / 600.0), flow: way.as_ref().or(self.motion.as_ref()) };
        // Two thirds of the size is still finer than the radar, and half the work.
        let (w, h) = (((MAP_W + 2.0 * more) / 1.5).round() as usize, ((MAP_H + 2.0 * more) / 1.5).round() as usize);
        let step = 2f32.powi(self.scale as i32 - self.cfg.zoom as i32) * self.dpi * 1.5;
        Some(Bitmap::new(w as u32, h as u32, film.develop(w, h, step)))
    }
    /// What is written over the rain.
    pub fn draw_front(&self, p: &mut Painter) {
        let c = &on_map();
        // Solid: names of the map must not show through.
        let dark = rgb(DARK);
        let zoom = self.cfg.zoom;
        let h = MAP_H;
        let (cx, cy) = (MAP_W / 2.0, h / 2.0);
        // Distances from the place.
        let km = radar::km(self.cfg.place().lat, zoom) * self.dpi;
        for d in match zoom { 5 => [200.0, 400.0], 6 => [100.0, 200.0], 7 => [50.0, 100.0], 8 => [25.0, 50.0], 9 => [10.0, 25.0], _ => [5.0, 10.0] } {
            let r = d / km;
            p.stroke(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r, 1.0, Color::WHITE.alpha(0.20));
            if r < h / 2.0 - 8.0 {
                let l = rect(cx - 24.0, cy + r - 7.0, 48.0, 14.0);
                p.fill(l, 7.0, dark);
                p.text(&format!("{d} km"), l.offset(0.0, 0.5), aligned(Align::Center, style(9.5, 500, c.dim)));
            }
        }
        p.circle(cx, cy, 11.0, rgb(0x2f8cff).alpha(0.25));
        p.circle(cx, cy, 6.0, Color::WHITE);
        p.circle(cx, cy, 4.2, rgb(0x1f7bff));
        for (r, glyph, z, end) in [(PLUS, '\u{E710}', Zone::Plus, zoom == 10), (MINUS, '\u{E738}', Zone::Minus, zoom == 5)] {
            p.fill(r, 8.0, dark);
            if self.hover == Some(z) && !end {
                p.fill(r, 8.0, c.raised);
            }
            p.icon(glyph, r, 11.0, if end { c.faint } else { c.text });
        }
        let r = rect(8.0, h - 26.0, 100.0, 18.0);
        p.fill(r, 9.0, dark);
        p.text(say::light(), rect(r.x + 8.0, r.y + 2.5, 30.0, 12.0), style(8.5, 400, c.dim));
        p.fill_gradient(rect(r.x + 35.0, r.y + 7.0, 32.0, 4.0), 2.0, &[(0.0, rgb(0x60cdff)), (0.3, rgb(0x375af0)), (0.45, rgb(0x32bebe)), (0.6, rgb(0xfad746)), (0.8, rgb(0xff7328)), (1.0, rgb(0xe61e41))], true);
        p.text(say::heavy(), rect(r.x + 71.0, r.y + 2.5, 28.0, 12.0), style(8.5, 400, c.dim));
        p.stroke(p.area(), 14.0, 1.0, c.line);
    }
    /// The moment shown, in the corner of the map.
    pub fn draw_label(&self, p: &mut Painter) {
        let c = &on_map();
        let ahead = self.t >= 30.0;
        let s = match () {
            _ if !self.frames.is_empty() => say::moment(&clock(self.now + self.t as i64), (self.t / 60.0).round() as i32, ahead),
            _ if self.radar_failed => say::no_radar().into(),
            _ => say::loading_radar().into(),
        };
        let l = p.measure(&s, 12.0, 600) + 20.0;
        p.fill(rect(0.0, 0.0, l, 26.0), 13.0, rgb(DARK));
        p.text(&s, rect(10.0, 4.5, l, 18.0), style(12.0, 600, if ahead { c.accent } else { c.text }));
    }
}
