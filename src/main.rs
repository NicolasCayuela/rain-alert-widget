#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Rain alert: a radar on the desktop, and a notification when rain is on its way.
mod engine;
mod http;
mod i18n;
mod icons;
mod italy;
mod learn;
mod odds;
mod net;
mod opera;
mod radar;
mod score;
mod sound;
mod sim;
mod sys;
mod update;
mod view;

use engine::{advise, analyse, level_at, merge, model_wet, quiet, resumes, Alarm, Day, Form, Kind, Notice, Place, Quarter, State, Votes};
use i18n as say;
use icons::Logo;
use net::{Client, Rain, Weather};
use radar::{Flow, Frame, Front, FINE, WIDE};
use learn::Learn;
use odds::{odds, Odds, POSSIBLE};
use score::Score;
use smooth_compose::{Backdrop, Bitmap, Gfx, Glass, GlassStyle, Layer, Shape};
use smooth_motion::Motion;
use smooth_shapes::{rect, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use update::Release;
use sys::{log, unix_now, Settings};
use view::{palette, scale_for, Chart, Key, Page, Rushes, Search, View, Zone, LEADS, LABEL_H, LABEL_W, LABEL_X, LENGTHS, LINE_H, MAP_H, MAP_W, W};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::{ContainerVisual, Desktop::DesktopWindowTarget};
use windows_numerics::{Vector2, Vector3};

const CLASS: PCWSTR = w!("RainAlertWidget");
const WM_NEWS: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
/// A button of a notification was clicked: 1 show the radar, 2 mute.
const WM_LINK: u32 = WM_APP + 3;
/// Called up from the tray, the widget lies above the other windows instead of below.
static RAISED: AtomicBool = AtomicBool::new(false);
/// Sent by the taskbar when it starts over and has forgotten our icon.
static TASKBAR: AtomicU32 = AtomicU32::new(0);
/// The search someone is still waiting for.
static LOOKUP: AtomicU32 = AtomicU32::new(0);
/// The map to choose on that someone is still waiting for.
static CHARTED: AtomicU32 = AtomicU32::new(0);
const CLOCK: usize = 1;
const SHOW: usize = 2;
const TYPING: usize = 3;
const HOVER: usize = 4;
const TIP: usize = 5;
const PERCH: usize = 6;
/// Clouds on their way are told from how likely on, and how many minutes ahead. Replayed, one in five
/// brings no rain; a fixed 30 km around the place makes that four in five.
const COMING: (f32, i64) = (0.2, 45);
/// The same once the score has said so: only to tell where the clouds are.
const HINTED: (f32, i64) = (0.03, 60);
/// Milliseconds between two steps of the animation, and what a step is worth in seconds of weather.
const STEP_MS: u32 = 125;
const STEP: f32 = 75.0;
/// How long the rain takes to fade out before the hour starts over, and in after.
const TURN_MS: u64 = 350;
/// Seconds of weather between two painted pictures: a multiple of a step.
const BETWEEN: f32 = 300.0;

type Res<T> = std::result::Result<T, String>;
type Track = Option<Flow>;

/// What the threads bring back. The number tells answers about a place we have left since.
enum News {
    Rain(u32, Res<Rain>),
    Radar(u32, u8, Res<(Vec<Frame>, Track)>),
    /// The pictures alerts rest on while rain is around.
    Sharp(u32, Vec<Frame>, Track),
    Weather(u32, Weather),
    Front(u32, Option<Front>),
    /// A version newer than this one, if there is.
    Update(Option<Release>),
    Installed(Res<()>),
    Model(u32, [Vec<Quarter>; 2]),
    /// How likely the German radar finds rain, by time.
    Nowcast(u32, Vec<(i64, f32)>),
    /// No radar looks at that place.
    Blind(u32),
    Warnings(u32, Vec<(usize, u8)>),
    Map(u32, u8, Res<(u32, u32, Vec<u8>)>),
    Found(u32, Res<Vec<Place>>),
    Outlook(u32, usize, State),
    /// The map to choose a place on, around a point at a zoom, and what the chosen one is called.
    Chart(u32, (f64, f64, u8), Res<(u32, u32, Vec<u8>)>),
    Chosen(u32, Place),
    Position(std::result::Result<(f64, f64), &'static str>),
    /// The simulation has ended.
    Over,
}

/// How long what other places expect is worth showing without asking again.
const GLANCE: Duration = Duration::from_secs(180);

/// A letter box to the interface.
#[derive(Clone)]
struct Post(Sender<News>, isize);
impl Post {
    fn send(&self, n: News) {
        let _ = self.0.send(n);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.1 as _)), WM_NEWS, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone)]
struct Target {
    id: u32,
    lat: f64,
    lon: f64,
    /// The map shows the country, and needs the coarse radar too.
    wide: bool,
    /// The screen is off.
    away: bool,
}

/// Seconds between two readings: of the rain within the hour, and of everything slower.
const BUSY: i64 = 300;
const QUIET: i64 = 600;
const SLOW: i64 = 1800;
/// The same with the screen off and no rain in sight. A dry hour is known an hour ahead.
const AWAY: i64 = 900;
const AWAY_SLOW: i64 = 3600;
/// What is due within this time comes along with the rest: one wake-up and one connection for both.
const SOON: i64 = 120;

/// The one thread that fetches. Each source is asked no sooner than it can have something new, and
/// less often while neither the forecast nor the radar shows any rain around.
/// Seconds until the next try. A connection that is down is tried every minute, a service that refuses
/// less and less often: there may be many of us.
fn later(fails: &mut u32, e: &str, most: i64) -> i64 {
    *fails = if e.contains("HTTP") { *fails + 1 } else { 1 };
    (60i64 << (*fails - 1).min(5)).min(most)
}

fn watch(orders: Receiver<Target>, post: Post) {
    let client = Client;
    let Ok(mut now) = orders.recv() else { return };
    update::clean();
    // Once a day, after everything that matters more.
    let mut check = 0;
    let mut at = 0;
    let mut fine: Vec<Frame> = vec![];
    let mut wide: Vec<Frame> = vec![];
    // When each is due again.
    let (mut rain, mut radar, mut slow) = (0, 0, 0);
    let (mut read, mut read_slow) = (0, 0);
    // Until then Météo-France is known to have nothing for this place.
    let mut abroad = 0;
    // The front that brings the rain of the next hours, looked for only if some is forecast.
    let (mut front, mut rainy, mut far) = (0, false, vec![]);
    let (mut dry, mut failed) = (false, false);
    // The sharp radar, only while rain may come within the hour. `keen`: when to look there again.
    let (mut sharp, mut keen, mut looked): (Vec<Frame>, i64, bool) = (vec![], 0, false);
    let mut before = 0;
    // Failures in a row of rain, radar and weather, and when the models are due.
    let (mut fails, mut models) = ([0u32; 3], 0);
    loop {
        let Target { id, lat, lon, away, .. } = now;
        if at != id {
            at = id;
            fine.clear();
            wide.clear();
            (rain, radar, slow, abroad, dry) = (0, 0, 0, 0, false);
            (front, rainy) = (0, false);
            far.clear();
            sharp.clear();
            (keen, looked) = (0, false);
            (fails, models) = ([0; 3], 0);
        }
        let t = unix_now();
        if t < before - 60 {
            // The clock has been set back: nothing of this would be due for as long.
            (rain, radar, slow, front, keen, check, abroad, models) = (0, 0, 0, 0, 0, 0, 0, 0);
        }
        before = t;
        let soon = if t >= rain.min(radar).min(slow) { t + SOON } else { t };
        if soon >= slow {
            read_slow = t;
            slow = t + if away && dry { AWAY_SLOW } else { SLOW };
            if t >= models {
                match client.model(lat, lon) {
                    Ok(m) => {
                        post.send(News::Model(id, m));
                        // Not again when only the weather is.
                        models = t + SLOW - 2 * SOON;
                    }
                    Err(e) => log(&e),
                }
            }
            match client.weather(lat, lon, t) {
                Ok((w, dept)) => {
                    fails[2] = 0;
                    rainy = w.hours.iter().any(|h| h.mm >= 0.1 && (t - 3600..t + 12 * 3600).contains(&h.t));
                    post.send(News::Weather(id, w));
                    if !dept.is_empty() {
                        match client.warnings(&dept) {
                            Ok(w) => post.send(News::Warnings(id, w)),
                            Err(e) => log(&e),
                        }
                    }
                }
                Err(e) => {
                    slow = t + later(&mut fails[2], &e, 1800);
                    log(&format!("weather: {e}"));
                }
            }
        }
        if soon >= rain {
            read = t;
            match client.nowcast(lat, lon, t) {
                Ok(n) => post.send(News::Nowcast(id, n.unwrap_or_default())),
                Err(e) => {
                    // An old one could speak against rain it knows nothing of.
                    post.send(News::Nowcast(id, vec![]));
                    log(&e);
                }
            }
            // Outside France the answer stays the same for hours.
            let r = if t < abroad { Ok(Rain::Uncovered) } else { client.rain(lat, lon) };
            if t >= abroad && matches!(r, Ok(Rain::Uncovered)) {
                match client.watched(lat, lon) {
                    Ok(seen) => {
                        if !seen {
                            post.send(News::Blind(id));
                        }
                        if !net::ours(lat, lon) {
                            abroad = t + 6 * 3600;
                        }
                    }
                    Err(e) => log(&e),
                }
            }
            dry = match &r {
                Ok(Rain::Reading { slots, .. }) => slots.iter().all(|s| s.1 < 2),
                Ok(Rain::Uncovered) => fine.last().is_none_or(Frame::calm),
                Err(_) => false,
            };
            if r.is_ok() {
                fails[0] = 0;
            }
            rain = t + if let Err(e) = &r { later(&mut fails[0], e, 900) } else if dry && fine.last().is_none_or(Frame::calm) { if away { AWAY } else { QUIET } } else { BUSY };
            post.send(News::Rain(id, r));
        }
        if !now.wide {
            wide = vec![];
        }
        if t >= radar || (now.wide && wide.is_empty()) {
            let mut ok = true;
            let mut wait = 60;
            for (scale, have) in [(FINE, &mut fine), (WIDE, &mut wide)] {
                if scale == WIDE && !now.wide {
                    continue;
                }
                match client.radar(lat, lon, scale, have, &radar::HOUR) {
                    Ok(f) => {
                        let new = f.last().map(|f| f.t) != have.last().map(|f| f.t);
                        *have = f;
                        // Nothing new is no news, and spares working out the motion again.
                        if new || failed {
                            let motion = if scale == FINE { Flow::new(have) } else { radar::motion(have).map(Flow::from) };
                            if scale == WIDE {
                                post.send(News::Front(id, have.last().and_then(|f| radar::front(f, motion.as_ref().map(|m| m.mean), lat))));
                                front = t + SLOW;
                            }
                            post.send(News::Radar(id, scale, Ok((have.clone(), motion))));
                        }
                    }
                    Err(e) => {
                        ok = false;
                        wait = later(&mut fails[1], &e, 300);
                        post.send(News::Radar(id, scale, Err(e)));
                    }
                }
            }
            failed = !ok;
            if ok {
                fails[1] = 0;
            }
            let last = fine.last().map_or(0, |f| f.t);
            // A picture every ten minutes; every other one will do when the sky is clear all around.
            let next = last + if dry && fine.last().is_some_and(Frame::calm) { 1200 } else { 600 } + 45;
            radar = if ok { next.clamp(t + 120, t + 1800) } else { t + wait };
            if fine.last().is_some_and(|f| !f.calm()) {
                rain = rain.min(t + BUSY);
            }
        }
        // Rain that may be here within the hour is followed as closely as the radars allow.
        // Without a recent look around, it may well be close.
        let near = fine.last().is_none_or(|f| radar::threat(f, lat) || (failed && t - f.t > 1500));
        if !near {
            sharp.clear();
        } else if t >= keen {
            match client.sharp(lat, lon, &sharp, t) {
                Ok(Some(l)) => {
                    looked = true;
                    let last = l.last().map_or(0, |f| f.t);
                    if sharp.last().map(|f| f.t) != Some(last) {
                        // Motion is measured over ten minutes.
                        let even: Vec<Frame> = l.iter().filter(|f| (last - f.t) % 600 == 0).cloned().collect();
                        post.send(News::Sharp(id, even.clone(), Flow::new(&even)));
                    }
                    sharp = l;
                    // They come in five to seven minutes after their time. A late one is worth another look soon.
                    keen = (last + if net::italian(lat, lon) { 1020 } else { 630 }).max(t + if t - last < 1200 { 45 } else { 180 }).min(t + 1800);
                }
                // A radar that is only late is back soon.
                Ok(None) => keen = t + if looked { 600 } else { 3 * 3600 },
                Err(e) => {
                    log(&e);
                    keen = t + 180;
                }
            }
        }
        let next = if near { keen } else { i64::MAX };
        // Only for the eye: not while the screen is off.
        if !away && !now.wide && t + SOON >= front {
            front = t + SLOW;
            if rainy {
                match client.radar(lat, lon, WIDE, &far, &radar::FEW) {
                    Ok(f) => {
                        far = f;
                        post.send(News::Front(id, far.last().and_then(|f| radar::front(f, radar::motion(&far), lat))));
                    }
                    Err(e) => log(&e),
                }
            } else {
                far.clear();
                post.send(News::Front(id, None));
            }
        }
        if update::allowed() && t >= check {
            check = t + 86_400;
            match update::look() {
                Ok(r) => post.send(News::Update(r)),
                Err(e) => {
                    check = t + 7200;
                    log(&format!("update: {e}"));
                }
            }
        }
        let front = if away || now.wide { i64::MAX } else { front };
        let wait = (rain.min(radar).min(slow).min(front).min(next) - unix_now()).clamp(5, AWAY);
        match orders.recv_timeout(Duration::from_secs(wait as u64)) {
            Ok(mut n) => {
                // Only the latest order counts, so let someone leafing through the places settle on one.
                if n.id != now.id {
                    std::thread::sleep(Duration::from_millis(300));
                }
                while let Ok(t) = orders.try_recv() {
                    n = t;
                }
                // Asked for the same thing again: that is a wish for fresh data.
                if n.id == now.id && n.away != now.away {
                    // Someone is back: catch up on what was left to wait.
                    if !n.away {
                        rain = rain.min(read + BUSY);
                        slow = slow.min(read_slow + SLOW);
                    }
                } else if n.id == now.id && n.wide == now.wide {
                    (rain, radar) = (0, 0);
                    fails = [0; 3];
                    keen = keen.min(unix_now());
                }
                now = n;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
    }
}

/// The hour to come from the radar alone, and what it means.
fn from_radar(f: &Frame, motion: &Track, near: Option<radar::Nearest>, now: i64) -> (Vec<(i64, u8)>, State) {
    let slots = radar::estimate(f, &motion.clone().unwrap_or((0.0, 0.0).into()), now);
    let s = State { radar_only: true, ..analyse(&slots, f.t, now) };
    // Rain around, but no telling where it goes: only what falls now is known, and that rain more than an
    // hour away does not matter yet.
    let far = near.is_none_or(|n| n.km > 110.0);
    if f.calm() || motion.is_some() || far || (s.raining() && s.minutes == 0) {
        (slots, s)
    } else {
        (vec![], State { radar_only: true, ..State::of(Kind::NoData) })
    }
}
/// What a place that is not the selected one can expect within the hour.
fn glance(c: &Client, lat: f64, lon: f64) -> State {
    match c.rain(lat, lon) {
        Ok(Rain::Reading { updated, slots, .. }) => return analyse(&slots, updated, unix_now()),
        Ok(Rain::Uncovered) => {}
        Err(_) => return State::of(Kind::Offline),
    }
    if c.watched(lat, lon) == Ok(false) {
        return State::of(Kind::Uncovered);
    }
    // One picture tells when there is no rain around, which is most of the time.
    let Ok(mut l) = c.radar(lat, lon, FINE, &[], &[0]) else { return State::of(Kind::Offline) };
    if l.iter().any(|f| !f.calm()) {
        l = c.radar(lat, lon, FINE, &l, &radar::FEW).unwrap_or(l);
    }
    l.last().map_or(State::of(Kind::Offline), |f| from_radar(f, &Flow::new(&l), radar::nearest(f, None, lat), unix_now()).1)
}

/// Pictures of one scale, and how the rain moves in them.
#[derive(Default)]
struct Reel {
    frames: Vec<Frame>,
    motion: Track,
}

/// How opaque two pictures have to be, one over the other, for what is in both to look the same all along:
/// `f` of the way from the one to the other. Exact where the rain hides seven tenths of the map.
fn fade(f: f32) -> [f32; 2] {
    [(1.0 - f) / (1.0 - 0.7 * f), f]
}

/// The rain of a moment as it was painted, and from what.
struct Shot {
    layer: Layer,
    of: Option<ShotOf>,
    wet: bool,
}
#[derive(Clone)]
struct ShotOf {
    t: i64,
    zoom: u8,
    more: f32,
    from: Frame,
    to: Option<Frame>,
    device: u64,
}
impl ShotOf {
    fn is(&self, o: &ShotOf) -> bool {
        (self.t, self.zoom, self.more, self.device) == (o.t, o.zoom, o.more, o.device) && self.from.is(&o.from) && match (&self.to, &o.to) {
            (Some(a), Some(b)) => a.is(b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

struct App {
    hwnd: HWND,
    view: View,
    base: Layer,
    /// The map from back to front: the ground, the rain, what is written over it, the hour.
    stage: ContainerVisual,
    ground: Layer,
    /// The rain at two moments, one before and one after what is shown. The system moves them and lets
    /// one give way to the other, which costs us next to nothing.
    shots: [Shot; 2],
    rushes: Rushes,
    /// Holds both, to let them fade when the hour starts over.
    sky: ContainerVisual,
    turning: bool,
    front: Layer,
    label: Layer,
    line: Layer,
    /// What the ground was last painted from.
    ground_of: Option<(usize, u8, u64)>,
    glass: Glass,
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    orders: Sender<Target>,
    inbox: Receiver<News>,
    post: Post,
    /// Number of the current place, and of the latest search and list.
    id: u32,
    search: u32,
    rain: Option<Rain>,
    /// The last attempt to reach Météo-France failed.
    offline: bool,
    model: Vec<Quarter>,
    arome: Vec<Quarter>,
    nowcast: Vec<(i64, f32)>,
    /// No radar looks at this place.
    blind: bool,
    /// Snow or hail already told of, hours ahead.
    foretold: Vec<(Form, i64)>,
    tray: Option<(Logo, String)>,
    /// Dropped down from its icon, like a menu.
    perch: Option<Perch>,
    /// A press on the icon has just put it away: the click that follows must not call it back.
    shut: Option<Instant>,
    fine: Reel,
    /// The latest sharp picture and how the rain moves there, while rain is around.
    sharp: Option<(Frame, Track)>,
    /// How sure the last pictures were of the rain: the sharp ones, the others.
    odds: [Vec<Odds>; 2],
    /// The time of the latest picture that was judged.
    judged: i64,
    learn: Learn,
    wide: Reel,
    /// The nearest rain in the picture of that time. Looking for it takes a moment.
    near: Option<(i64, Option<radar::Nearest>)>,
    maps: HashMap<u8, Rc<Bitmap>>,
    /// The maps on their way, how often in a row they did not come, and when to ask again.
    coming: Vec<u8>,
    map_fails: u32,
    map_wait: Instant,
    /// What the other places expected when last asked, and what was told of the places left a moment ago.
    glances: Vec<(String, Instant, State)>,
    told: Vec<(String, Instant, Alarm, Vec<(usize, u8)>, Day)>,
    here: String,
    locating: bool,
    /// The pointer has moved to something else, which is yet to be painted.
    hovering: bool,
    /// The setting under the pointer, explained if it stays there.
    resting: Option<Key>,
    wheel: i32,
    alarm: Alarm,
    day: Day,
    warned: Vec<(usize, u8)>,
    note_until: Option<Instant>,
    /// How many times the animation still has to run.
    laps: u32,
    wait: Instant,
    /// The animation is waiting for the widget to be uncovered.
    dozing: bool,
    dragging: bool,
    /// The map to choose on is held: where the pointer was last, and whether it has moved.
    grab: Option<(f32, f32, bool)>,
    inside: bool,
    demo: bool,
    /// A silent simulation, which may run beside the real widget.
    trial: bool,
    /// No notification until then.
    muted: i64,
    /// The last departures that were looked after, there and back.
    left: [i64; 3],
    /// Nothing has come in since the memory was given back.
    rested: bool,
    /// The screen is off.
    away: bool,
    /// A newer version, and whether it is being installed.
    release: Option<Release>,
    updating: bool,
    /// Time has gone by without painting it, since nobody could see.
    behind: bool,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });
/// Work on the app, unless it is already being worked on further up the stack.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn save(&self) {
        if !self.demo {
            self.view.cfg.save();
        }
    }

    // ---- painting

    fn paint(&mut self) {
        let v = &self.view;
        let h = v.layout().h;
        if let Err(e) = self.base.paint(W, h, v.dpi, |p| v.draw_base(p)).and_then(|_| self.paint_moving()) {
            log(&format!("painting: {e}"));
            self.gfx.recover();
        }
    }
    fn paint_moving(&mut self) -> Result<()> {
        let full = self.view.full();
        self.stage.SetIsVisible(full)?;
        self.line.visual.SetIsVisible(full)?;
        if !full {
            return Ok(());
        }
        let v = &self.view;
        let is = (v.map.as_ref().map_or(0, |m| Rc::as_ptr(m) as usize), v.cfg.zoom, self.gfx.generation());
        if self.ground_of != Some(is) {
            self.ground.paint(MAP_W, MAP_H, v.dpi, |p| v.draw_ground(p))?;
            self.ground_of = Some(is);
        }
        self.front.paint(MAP_W, MAP_H, v.dpi, |p| v.draw_front(p))?;
        if std::mem::take(&mut self.turning) {
            self.dim(1.0)?;
        }
        self.advance(false)
    }
    /// Paint the rain of a moment, unless that has been done.
    fn shoot(&mut self, i: usize, t: f32, more: f32) -> Result<()> {
        let v = &self.view;
        let of = v.rain_at(t).map(|(a, b, t)| ShotOf { t, zoom: v.cfg.zoom, more, from: a.clone(), to: b.cloned(), device: self.gfx.generation() });
        let s = &mut self.shots[i];
        if matches!((&of, &s.of), (Some(a), Some(b)) if a.is(b)) {
            return Ok(());
        }
        let b = v.rain(t, more, &mut self.rushes);
        s.wet = b.is_some();
        if let Some(b) = b {
            s.layer.paint(b.w as f32, b.h as f32, 1.0, |p| p.image_linear(&b, p.area(), 1.0))?;
            s.layer.stretch()?;
            s.layer.visual.SetSize(Vector2 { X: (MAP_W + 2.0 * more) * v.dpi, Y: (MAP_H + 2.0 * more) * v.dpi })?;
        } else {
            self.rushes.rest();
        }
        s.of = of;
        Ok(())
    }
    /// Everything that depends on the moment shown. `glide`: get there by the next step rather than at once.
    /// Let the rain on the map fade out or in.
    fn dim(&self, to: f32) -> Result<()> {
        let o = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        o.InsertKeyFrame(1.0, to)?;
        o.SetDuration(windows::Foundation::TimeSpan { Duration: TURN_MS as i64 * 10_000 })?;
        self.sky.StartAnimation(h!("Opacity"), &o)
    }
    fn advance(&mut self, glide: bool) -> Result<()> {
        let v = &self.view;
        // At the very moment of a painted picture, that one is the later of the two.
        let first = ((v.t / BETWEEN).ceil() - 1.0) * BETWEEN;
        let f = (v.t - first) / BETWEEN;
        let way = v.way(first + BETWEEN / 2.0, &mut self.rushes);
        let d = v.drift(way, BETWEEN);
        let more = d.0.abs().max(d.1.abs()).ceil().min(80.0);
        // The later one becomes the earlier one of the next two.
        let at = |s: &Shot| s.of.as_ref().map(|o| o.t);
        let want = [first, first + BETWEEN].map(|t| v.rain_at(t).map(|r| r.2));
        if want[0].is_some() && at(&self.shots[1]) == want[0] {
            self.shots.swap(0, 1);
        }
        if f < 1.0 {
            self.shoot(0, first, more)?;
        }
        self.shoot(1, first + BETWEEN, more)?;
        let v = &self.view;
        for (s, t, opacity) in [(&self.shots[0], first, fade(f)[0]), (&self.shots[1], first + BETWEEN, fade(f)[1])] {
            let d = v.drift(way, v.t - t);
            let to = Vector3 { X: (d.0 - more) * v.dpi, Y: (d.1 - more) * v.dpi, Z: 0.0 };
            let l = &s.layer.visual;
            l.SetIsVisible(s.wet)?;
            l.StopAnimation(h!("Offset"))?;
            l.StopAnimation(h!("Opacity"))?;
            if !glide || !s.wet {
                l.SetOffset(to)?;
                l.SetOpacity(opacity)?;
                continue;
            }
            // Where it would have been a step ago: that is where it is, but for one just painted.
            let c = &self.gfx.compositor;
            let (e, long) = (c.CreateLinearEasingFunction()?, windows::Foundation::TimeSpan { Duration: (STEP_MS as i64 + 10) * 10_000 });
            let g = f - STEP / BETWEEN;
            let b = v.drift(way, v.t - STEP - t);
            let (m, o) = (c.CreateVector3KeyFrameAnimation()?, c.CreateScalarKeyFrameAnimation()?);
            m.InsertKeyFrame(0.0, Vector3 { X: (b.0 - more) * v.dpi, Y: (b.1 - more) * v.dpi, Z: 0.0 })?;
            m.InsertKeyFrameWithEasingFunction(1.0, to, &e)?;
            m.SetDuration(long)?;
            o.InsertKeyFrame(0.0, fade(g)[(t != first) as usize])?;
            o.InsertKeyFrameWithEasingFunction(1.0, opacity, &e)?;
            o.SetDuration(long)?;
            l.StartAnimation(h!("Offset"), &m)?;
            l.StartAnimation(h!("Opacity"), &o)?;
        }
        self.label.paint(LABEL_W, LABEL_H, v.dpi, |p| v.draw_label(p))?;
        self.line.paint(MAP_W, LINE_H, v.dpi, |p| v.draw_line(p))
    }
    /// Give the window the size its content needs, then paint.
    fn arrange(&mut self) {
        let l = self.view.layout();
        let s = self.view.dpi;
        let (w, h) = ((W * s).round(), (l.h * s).round());
        let r = (|| -> Result<()> {
            let at = |r: Rect| Vector3 { X: (r.x * s).round(), Y: (r.y * s).round(), Z: 0.0 };
            self.stage.SetOffset(at(l.map))?;
            self.line.visual.SetOffset(at(l.line))?;
            let now = self.glass.target().rect;
            if (now.w, now.h) != (w, h) {
                let mut r = RECT::default();
                unsafe { GetWindowRect(self.hwnd, &mut r)? };
                // Back to where the user put it when it fits again.
                let (x, y) = self.view.cfg.window.unwrap_or((r.left, r.top));
                let (x, y) = self.perch.map_or_else(|| keep_on_screen(x, y, w as i32, h as i32), |p| beside(p.icon, w as i32, h as i32));
                unsafe { SetWindowPos(self.hwnd, None, x, y, w as i32, h as i32, SWP_NOACTIVATE)? };
                self.glass.resize_overlay(w, h)?;
                let grow = if h > now.h && now.h > 0.0 { Motion::default().panel() } else { None };
                self.glass.move_to(Shape { rect: rect(0.0, 0.0, w, h), radius: 22.0 * s }, grow)?;
            }
            Ok(())
        })();
        if let Err(e) = r {
            log(&format!("layout: {e}"));
        }
        self.view.hover = None;
        net::keep_tiles(matches!(self.view.page, Page::Chart(_)));
        (self.view.tip, self.resting) = (None, None);
        self.paint();
    }

    // ---- what is watched

    /// Start over for the selected place.
    fn enter(&mut self) {
        self.id += 1;
        self.save();
        let v = &mut self.view;
        v.state = State::of(Kind::Loading);
        v.page = Page::Home;
        v.t = 0.0;
        (v.updated, v.weather, v.nearest, v.spell, v.note) = (None, None, None, None, None);
        (v.radar_failed, v.foreseen, v.abroad, v.votes) = (false, false, false, Votes::default());
        self.blind = false;
        v.slots.clear();
        v.warnings.clear();
        self.fine = Reel::default();
        self.wide = Reel::default();
        self.near = None;
        self.sharp = None;
        self.odds = Default::default();
        self.judged = 0;
        v.front = None;
        self.maps.clear();
        self.coming.clear();
        self.rain = None;
        // Back within the hour, the same rain is not told again.
        let key = self.key();
        let left = (std::mem::replace(&mut self.here, key), Instant::now(), std::mem::take(&mut self.alarm), std::mem::take(&mut self.warned), std::mem::take(&mut self.day));
        self.told.retain(|t| t.0 != left.0 && t.1.elapsed() < Duration::from_secs(3600));
        self.told.push(left);
        if let Some(i) = self.told.iter().position(|t| t.0 == self.here) {
            (_, _, self.alarm, self.warned, self.day) = self.told.remove(i);
        }
        self.search += 1;
        LOOKUP.store(self.search, Ordering::Relaxed);
        self.model.clear();
        self.arome.clear();
        self.nowcast.clear();
        self.foretold.clear();
        self.offline = false;
        self.view.score = if self.demo { Score::new(unix_now()) } else { Score::load(&self.key(), unix_now()) };
        self.learn = if self.demo { Learn::default() } else { Learn::load(&self.key()) };
        self.laps = 0;
        self.use_scale();
        self.fetch_map();
        self.order();
        self.animate();
        self.arrange();
    }
    /// What the score of the selected place is kept under.
    fn key(&self) -> String {
        self.view.cfg.place().key()
    }
    fn order(&self) {
        let p = self.view.cfg.place();
        if !self.demo {
            let _ = self.orders.send(Target { id: self.id, lat: p.lat, lon: p.lon, wide: self.view.cfg.zoom < 7, away: self.away });
        }
    }
    /// Show the pictures of the scale the zoom calls for.
    fn use_scale(&mut self) {
        let v = &mut self.view;
        v.scale = scale_for(v.cfg.zoom);
        if v.scale == FINE {
            // The coarse ones are only kept while they are looked at.
            self.wide = Reel::default();
        }
        let r = if v.scale == FINE { &self.fine } else { &self.wide };
        v.frames = r.frames.clone();
        v.motion = r.motion.clone();
    }
    fn fetch_map(&mut self) {
        let z = self.view.cfg.zoom;
        self.view.map = self.maps.get(&z).cloned();
        if self.view.map.is_some() || self.coming.contains(&z) {
            return;
        }
        self.coming.push(z);
        let (post, id, s) = (self.post.clone(), self.id, self.view.dpi);
        let (lat, lon) = (self.view.cfg.place().lat, self.view.cfg.place().lon);
        let (w, h) = ((MAP_W * s).ceil() as usize, (MAP_H * s).ceil() as usize);
        std::thread::spawn(move || {
            let c = Client;
            let r = c.map(lat, lon, z, w, h);
            post.send(News::Map(id, z, r.map(|b| (w as u32, h as u32, b))));
        });
    }

    /// Work out how sure new pictures are of the rain. Those of the last twenty minutes are kept: the next need them.
    fn weigh(&mut self, which: usize, frames: &[Frame], motion: &Track) {
        let Some(t) = frames.last().map(Frame::seen) else { return };
        let l = &mut self.odds[which];
        if l.iter().any(|o| o.t == t) {
            return;
        }
        l.retain(|o| (t - 1200..t).contains(&o.t));
        let new = motion.as_ref().and_then(|m| odds(frames, m, l));
        l.extend(new);
    }
    /// How sure that picture is.
    fn odds_of(&self, f: &Frame) -> Option<Odds> {
        self.odds.iter().flatten().find(|o| o.t == f.seen()).copied()
    }
    /// The picture to foretell from: the sharp one as long as it is not the older one.
    fn best(&self, now: i64) -> Option<(Frame, Track)> {
        let fine = self.fine.frames.last().filter(|_| !self.blind);
        let sharp = self.sharp.as_ref().filter(|s| fine.is_none_or(|f| s.0.t >= f.t - 600));
        let l = [sharp.cloned(), fine.map(|f| (f.clone(), self.fine.motion.clone()))];
        let mut l: Vec<_> = l.into_iter().flatten().filter(|s| now - s.0.t < 30 * 60).collect();
        // One that tells where the rain goes, if there is one.
        let i = l.iter().position(|s| s.0.calm() || s.1.is_some()).unwrap_or(0);
        (i < l.len()).then(|| l.swap_remove(i))
    }
    /// Whether the radar has something newer to say than at the last look. Where nothing better is to be had,
    /// that counts as a reading, once for each time.
    fn newer(&mut self) -> bool {
        let t = self.best(unix_now()).map_or(0, |b| b.0.t);
        let new = t > self.judged;
        self.judged = self.judged.max(t);
        new && self.view.votes.official.is_none()
    }
    /// Work out what is coming, and warn if need be. `fresh`: there is a new reading.
    fn judge(&mut self, fresh: bool) {
        let now = unix_now();
        let best = self.best(now);
        let odds = best.as_ref().and_then(|b| self.odds_of(&b.0));
        let v = &mut self.view;
        v.now = now;
        if self.note_until.is_some_and(|t| Instant::now() > t) {
            self.note_until = None;
            v.note = None;
        }
        let last = self.fine.frames.last();
        let recent = last.filter(|f| now - f.t < 30 * 60 && !self.blind);
        v.nearest = recent.and_then(|f| {
            if self.near.is_none_or(|n| n.0 != f.t) {
                self.near = Some((f.t, radar::nearest(f, self.fine.motion.as_ref().map(|m| m.mean), v.cfg.place().lat)));
            }
            self.near.and_then(|n| n.1)
        });
        v.foreseen = best.as_ref().is_some_and(|b| b.0.calm() || b.1.is_some());
        v.spell = best.as_ref().and_then(|b| Some((&b.0, b.1.as_ref()?))).and_then(|(f, m)| radar::spell(f, m, now));
        let official = match &self.rain {
            None if !self.offline => return,
            None => State::of(Kind::Offline),
            // The radar alone can tell. Until it does, say what it is waiting for.
            Some(Rain::Uncovered) => {
                v.abroad = true;
                v.slots.clear();
                State { radar_only: true, ..State::of(match last {
                    _ if self.blind && best.is_none() => Kind::Uncovered,
                    None if v.radar_failed => Kind::Offline,
                    None => Kind::Loading,
                    Some(_) if recent.is_none() => Kind::Stale,
                    Some(_) => Kind::NoData,
                }) }
            }
            Some(Rain::Reading { updated, slots, .. }) => {
                v.abroad = false;
                v.slots = slots.clone();
                analyse(slots, *updated, now)
            }
        };
        let mut state = if official.reliable() {
            merge(official, v.spell, now)
        } else if let Some((f, motion)) = &best {
            // Nothing from Météo-France: the radar takes over.
            let (slots, s) = from_radar(f, motion, v.nearest, now);
            v.slots = slots;
            if s.kind == Kind::NoData { official } else { s }
        } else {
            official
        };
        // What it will be: rain, snow, hail.
        let hour = |t: i64| v.weather.as_ref().and_then(|w| w.hours.iter().rfind(|h| h.t <= t));
        let form = |t: i64, peak: u8| engine::form(t, peak, hour(t).filter(|h| h.mm > 0.0).map(|h| h.snow), hour(t).map(|h| h.temp), &self.model);
        if let Some(s) = v.spell {
            v.spell_form = form(s.from.max(now), s.peak);
        }
        if state.raining() {
            state.form = form(state.from.max(now), v.spell.map_or(0, |s| s.peak));
        }
        // How likely the German radar finds it between two times. Old news is no news.
        let far = std::mem::take(&mut self.nowcast);
        let second = |a: i64, b: i64| far.iter().filter(|q| (a..=b).contains(&q.0)).map(|q| q.1).max_by(f32::total_cmp);
        v.votes = Votes {
            official: official.reliable().then(|| official.raining()),
            radar: v.foreseen.then(|| v.spell.is_some()),
            radar2: second(now, now + 3600).map(|c| c >= 0.5),
            arome: model_wet(&self.arome, now, now + 3600),
            model: model_wet(&self.model, now, now + 3600),
        };
        // Clouds on their way, sure or not. What is too small for its motion to show hardly ever gets here.
        let lat = v.cfg.place().lat;
        let coming = best.as_ref().and_then(|(f, m)| {
            let from = match odds {
                Some(o) if o.score < POSSIBLE => return None,
                Some(_) => HINTED,
                None => COMING,
            };
            let a = radar::approach(f, m.as_ref()?, lat, now, from)?;
            // The time that goes with the score, where there is one.
            Some(radar::Approach { at: odds.map_or(a.at, |o| o.from()), ..a })
        });
        let coming_form = coming.map(|a| form(a.at, a.peak));
        // As sure as that, but no clouds found to show.
        let unseen = odds.filter(|o| o.score >= POSSIBLE).map(|o| (o.from(), form(o.from(), 0)));
        let second_at = second(state.from.max(now) - 600, state.from.max(now) + 900);
        self.nowcast = far;
        v.state = state;
        self.update_tray();
        self.keep_score(now, official.reliable(), best.as_ref());
        if self.muted > now {
            return;
        }
        // Departures are asked for, so the night does not silence them.
        self.watch_trips(now, official.reliable(), best.as_ref());
        let v = &self.view;
        let cfg = &v.cfg;
        // Not even looked at during quiet hours, so that rain still there in the morning is told then.
        if cfg.quiet_nights && quiet(sys::local(now).wHour) {
            return;
        }
        if !cfg.snow_hail && state.form == Form::Hail {
            // Still a heavy shower, for those who do not want to hear about hail.
            state.form = Form::Rain;
        }
        // The hours to come: rain for most of them, or none for a while.
        let hours = |n: i64| v.weather.iter().flat_map(|w| &w.hours).filter(move |h| (now..now + n * 3600).contains(&h.t));
        let (ahead, clears) = (hours(6).filter(|h| h.mm >= 0.2).count() >= 4, hours(3).all(|h| h.mm < 0.2));
        if state.reliable() {
            self.day.look(state.raining(), now);
        }
        let soaked = cfg.rainy && self.day.soaked(ahead);
        // What is already told goes on to its end; what is not has to be worth telling.
        let sure = match odds {
            // It falls in the picture itself, wherever it moves.
            _ if state.radar_only && state.raining() && state.minutes == 0 => Some(1.0),
            Some(o) => Some(o.score),
            // Nothing foreseen at all. Without enough pictures there is no telling how sure rain is.
            None => (v.foreseen && v.spell.is_none()).then_some(0.0),
        };
        let firm = !state.raining() || self.alarm.busy() || engine::firm(official.raining(), sure, second_at, self.learn.bars());
        // Not sure yet, but worth knowing: what one source alone finds counts too.
        let maybe = match coming {
            Some(a) => Some((a.at, Some(a.near), coming_form.unwrap_or_default(), a.level)),
            None if state.raining() => (!firm).then_some((state.from, None, state.form, state.level)),
            None => unseen.map(|(at, f)| (at, None, f, 2)),
        };
        if let Some((at, near, f, l)) = maybe.filter(|m| cfg.alerts && cfg.approach && !(firm && state.raining()) && m.0 >= now - 600 && m.3 >= cfg.min_level && (cfg.snow_hail || m.2 != Form::Snow)) {
            let at = at.max(now);
            if self.alarm.hint(at, now) && (!soaked || self.day.news(l, f)) {
                let logo = Logo::maybe(f, l);
                sys::notify(&say::coming_title(f, at, &cfg.place().name), &say::coming_body(near.as_ref(), f, l), logo, icons::banner(&self.gfx, logo, &v.slots, now), cfg.sound);
            }
        }
        if firm && cfg.alerts && (cfg.snow_hail || !state.form.special()) {
            let logo = Logo::of(&state);
            let name = &cfg.place().name;
            let picture = |l| icons::banner(&self.gfx, l, &v.slots, now);
            let body = || say::alert_body(&state, v.weather.as_ref(), &v.votes, coming.as_ref().map(|a| &a.near));
            let mut notice = self.alarm.check(&state, fresh, cfg.lead, cfg.min_level, now);
            if soaked && match notice {
                Some(Notice::Coming) => !self.day.news(state.level, state.form),
                Some(Notice::Ending) => !clears,
                _ => false,
            } {
                notice = None;
            }
            match notice {
                Some(Notice::Ending) if cfg.ending => self.day.ended(now),
                Some(Notice::Ending) | None => {}
                Some(_) => self.day.told(state.level, state.form, now),
            }
            match notice {
                None if soaked && state.raining() && state.minutes == 0 => {
                    let peak = v.slots.iter().filter(|s| s.0 > now - 300 && s.0 < now + 3600).map(|s| s.1).max().unwrap_or(state.level);
                    if let Some(up) = self.day.change(peak, now) {
                        let s = State { level: peak, ..state };
                        let logo = Logo::of(&s);
                        sys::notify(&say::change_title(&s, up, name), &say::alert_body(&s, v.weather.as_ref(), &v.votes, None), logo, picture(logo), cfg.sound);
                    }
                }
                Some(Notice::Coming) => sys::notify(&say::alert(&state, name), &body(), logo, picture(logo), cfg.sound),
                Some(Notice::Worse) => sys::notify(&say::worse_title(&state, name), &body(), logo, picture(logo), cfg.sound),
                Some(Notice::Turned) => sys::notify(&say::turned_title(&state, name), &body(), logo, picture(logo), cfg.sound),
                Some(Notice::Ending) if cfg.ending => {
                    let until = state.until.unwrap_or(now);
                    let back = resumes(&v.slots, until);
                    // A pause of a few minutes is no pause.
                    if back.is_none_or(|b| b - until >= 600) {
                        let known = v.slots.last().map_or(until, |s| s.0);
                        sys::notify(&say::ending_title(&state, now, name), &say::ending_body(until, back, known), Logo::Calm, picture(Logo::Calm), cfg.sound);
                    }
                }
                _ => {}
            }
        }
        if cfg.snow_hail {
            self.look_ahead(now);
        }
    }
    /// Note what is foretold for half an hour from now, and compare what was with what came.
    fn keep_score(&mut self, now: i64, official: bool, best: Option<&(Frame, Track)>) {
        let v = &mut self.view;
        let still = (0.0, 0.0);
        for f in &self.fine.frames {
            v.score.observe(f.t, radar::falls(f).0);
        }
        let t = Score::ahead(now);
        let town = if official { level_at(&v.slots, t).map(|l| l >= 2) } else { None };
        let spot = best.filter(|_| v.foreseen).map(|(f, m)| radar::wet_at(f, &m.clone().unwrap_or(still.into()), t, still));
        let model = self.model.iter().find(|q| (q.t..q.t + 900).contains(&t)).map(Quarter::wet);
        if town.or(spot).is_some() {
            v.score.foretell(t, [Some(town == Some(true) || spot == Some(true)), town, spot, model]);
        }
        if v.score.settle() && !self.demo {
            self.view.score.save(&self.key());
        }
    }
    /// Tell about rain on the way to work or back, and when to leave instead.
    fn watch_trips(&mut self, now: i64, official: bool, best: Option<&(Frame, Track)>) {
        let v = &self.view;
        let l = sys::local(now);
        let midnight = now - l.wHour as i64 * 3600 - l.wMinute as i64 * 60 - l.wSecond as i64;
        let here = v.cfg.place();
        let from = radar::world(here.lat, here.lon, FINE);
        // Both ends in pixels from the place the pictures are centred on.
        let ends = [0, 1].map(|i| {
            let (x, y) = v.cfg.ends[i].as_ref().map_or(from, |p| radar::world(p.lat, p.lon, FINE));
            ((x - from.0) as f32, (y - from.1) as f32)
        });
        // Météo-France speaks of the selected town, so only of trips around it.
        let near = official && ends.iter().all(|e| e.0.hypot(e.1) < 25.0);
        let last = best.map(|b| &b.0).filter(|_| v.foreseen);
        let motion = best.and_then(|b| b.1.clone()).unwrap_or((0.0, 0.0).into());
        for (i, trip) in v.cfg.trips.iter().enumerate() {
            let mut depart = midnight + trip.at * 60;
            if depart < now {
                // Tomorrow's, which may be close to midnight.
                depart += 86_400;
            }
            if !v.cfg.weekends && matches!(sys::local(depart).wDayOfWeek, 0 | 6) {
                continue;
            }
            if !trip.on || self.left[i] == depart || !(depart - 1800..=depart).contains(&now) {
                continue;
            }
            let (a, b) = match i {
                0 => (ends[0], ends[1]),
                1 => (ends[1], ends[0]),
                // Out from work and back again.
                _ => (ends[1], ends[1]),
            };
            let wet = |t: i64, x: f32| {
                let town = if near { level_at(&v.slots, t).map(|l| l >= 2) } else { None };
                let at = (a.0 + (b.0 - a.0) * x, a.1 + (b.1 - a.1) * x);
                // Nothing is known of what is off the picture.
                let spot = last.filter(|f| t - f.t < 90 * 60 && at.0.abs().max(at.1.abs()) < radar::SIDE as f32 / 2.0).map(|f| radar::wet_at(f, &motion, t, at));
                if town == Some(true) { town } else { spot.or(town) }
            };
            if let Some(advice) = advise(wet, depart, v.cfg.trip_minutes, now) {
                self.left[i] = depart;
                // It may rain on the way and not here, hence no "calm" logo.
                let form = v.state.form;
                let logo = Logo::falling(form, v.state.level.max(2));
                sys::notify(&say::trip_title(form, i, depart), &say::trip_body(advice, depart), logo, icons::banner(&self.gfx, logo, &v.slots, now), v.cfg.sound);
            }
        }
    }
    /// Silence for an hour, or no longer.
    fn mute(&mut self, on: bool) {
        self.muted = if on { unix_now() + 3600 } else { 0 };
        log(if on { "muted for an hour" } else { "no longer muted" });
        self.tell(if on { say::muted() } else { say::unmuted() });
        self.paint();
    }
    /// Snow and hail are worth knowing about hours before.
    fn look_ahead(&mut self, now: i64) {
        let v = &self.view;
        // What is about to fall has its own alerts.
        if v.state.raining() && v.state.form.special() {
            return;
        }
        let span = now + 3600..now + 12 * 3600;
        let hail = self.model.iter().find(|q| q.hail && span.contains(&q.t)).map(|q| (Form::Hail, q.t));
        let snow = v.weather.as_ref().and_then(|w| {
            let mut l = w.hours.iter().filter(|h| h.snow && h.mm >= 0.2 && span.contains(&h.t));
            // Both models have to see it, give or take two hours.
            l.find(|h| engine::form(h.t, 0, Some(true), Some(h.temp), &[]) == Form::Snow && self.model.iter().any(|q| q.snow && (q.t - h.t).abs() <= 7200)).map(|h| (Form::Snow, h.t))
        });
        let Some((form, t)) = hail.or(snow) else { return };
        if self.foretold.iter().any(|(f, u)| *f == form && (u - t).abs() < 6 * 3600) {
            return;
        }
        self.foretold.retain(|f| f.0 != form);
        self.foretold.push((form, t));
        sys::notify(&say::ahead_title(form, &v.cfg.place().name), &say::ahead_body(t, now), Logo::falling(form, 2), None, v.cfg.sound);
    }

    // ---- the tray, for those who keep windows over their desktop

    fn update_tray(&mut self) {
        let s = &self.view.state;
        let tip = format!("{} · {}\n{}", self.view.cfg.place().name, say::title(s), say::detail(s));
        let now = (Logo::of(s), tip);
        if self.tray.as_ref() == Some(&now) {
            return;
        }
        let Some(icon) = icons::tray(&self.gfx, now.0) else { return };
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_TRAY, hIcon: icon, ..Default::default() };
        for (to, c) in d.szTip.iter_mut().take(127).zip(now.1.encode_utf16()) {
            *to = c;
        }
        unsafe {
            // Without a taskbar yet, the next change or its own message tries again.
            if (self.tray.is_some() && Shell_NotifyIconW(NIM_MODIFY, &d).as_bool()) || Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                self.tray = Some(now);
            }
            let _ = DestroyIcon(icon);
        }
    }
    fn warn(&mut self) {
        let v = &self.view;
        if self.muted > unix_now() || !v.cfg.warnings || (v.cfg.quiet_nights && quiet(sys::local(unix_now()).wHour)) {
            return;
        }
        let new: Vec<_> = v.warnings.iter().filter(|w| w.1 >= 3 && !self.warned.contains(w)).copied().collect();
        if !new.is_empty() {
            sys::notify(&say::warning(&new), &format!("{} · Météo-France", v.cfg.place().name), Logo::Warning(new[0].1), None, v.cfg.sound);
        }
        self.warned = v.warnings.clone();
    }

    fn receive(&mut self) {
        self.rested = false;
        while let Ok(n) = self.inbox.try_recv() {
            match n {
                News::Rain(id, r) if id == self.id => match r {
                    Ok(r) => {
                        let fresh = match (&self.rain, &r) {
                            (Some(Rain::Reading { updated: a, .. }), Rain::Reading { updated: b, .. }) => a != b,
                            _ => true,
                        };
                        let mut covered = false;
                        if let Rain::Reading { name, updated, .. } = &r {
                            covered = true;
                            self.view.updated = Some(*updated);
                            let i = self.view.cfg.active;
                            let p = &mut self.view.cfg.places[i];
                            if p.located && !name.is_empty() && p.name != *name {
                                p.name = name.clone();
                                self.save();
                            }
                        }
                        self.rain = Some(r);
                        self.offline = false;
                        // Elsewhere the radar decides, when it comes in.
                        self.judge(fresh && covered);
                    }
                    Err(e) => {
                        log(&format!("rain: {e}"));
                        self.offline = true;
                        self.judge(false);
                    }
                },
                News::Radar(id, scale, r) if id == self.id => match r {
                    Ok((frames, motion)) => {
                        let reel = if scale == FINE { &mut self.fine } else { &mut self.wide };
                        let new = frames.last().map(|f| f.t) != reel.frames.last().map(|f| f.t);
                        *reel = Reel { frames, motion };
                        if scale == FINE {
                            let (f, m) = (self.fine.frames.clone(), self.fine.motion.clone());
                            self.weigh(1, &f, &m);
                        }
                        self.view.radar_failed = false;
                        self.use_scale();
                        if scale == FINE {
                            let fresh = self.newer();
                            self.judge(fresh);
                        }
                        if new && scale == self.view.scale {
                            self.laps = self.laps.max(2);
                        }
                        self.animate();
                    }
                    Err(e) => {
                        log(&e);
                        self.view.radar_failed = true;
                    }
                },
                News::Sharp(id, frames, motion) if id == self.id => if let Some(f) = frames.last() {
                    self.weigh(0, &frames, &motion);
                    let next = self.odds_of(f).map(|o| (o.from(), o.score));
                    if self.learn.look(f.t, radar::falls(f).1, next) && !self.demo {
                        self.learn.save(&self.key());
                    }
                    self.sharp = Some((f.clone(), motion));
                    let fresh = self.newer();
                    self.judge(fresh);
                },
                News::Blind(id) if id == self.id => {
                    self.blind = true;
                    self.judge(false);
                }
                News::Nowcast(id, n) if id == self.id => {
                    self.nowcast = n;
                    self.judge(false);
                }
                News::Front(id, f) if id == self.id => self.view.front = f,
                News::Weather(id, w) if id == self.id => {
                    let i = self.view.cfg.active;
                    let p = &mut self.view.cfg.places[i];
                    // Météo-France's rain may know better, where there is any.
                    if p.located && p.name == say::my_position() && !w.town.is_empty() {
                        p.name = w.town.clone();
                        self.save();
                    }
                    self.view.weather = Some(w);
                    self.judge(false);
                }
                News::Model(id, m) if id == self.id => {
                    [self.model, self.arome] = m;
                    self.judge(false);
                }
                News::Warnings(id, w) if id == self.id => {
                    let moved = w.is_empty() != self.view.warnings.is_empty();
                    self.view.warnings = w;
                    self.warn();
                    if moved {
                        self.arrange();
                    }
                }
                News::Map(id, z, r) if id == self.id => {
                    self.coming.retain(|c| *c != z);
                    match r {
                        Ok((w, h, b)) => {
                            let b = Bitmap::new(w, h, b);
                            self.maps.insert(z, b.clone());
                            self.map_fails = 0;
                            if z == self.view.cfg.zoom {
                                self.view.map = Some(b);
                            }
                        }
                        // The clock asks for it again.
                        Err(e) => {
                            log(&format!("map: {e}"));
                            self.map_wait = Instant::now() + Duration::from_secs(later(&mut self.map_fails, &e, 1800) as u64 - 5);
                        }
                    }
                }
                News::Update(r) => self.offer(r),
                News::Installed(Ok(())) => {
                    log("updated");
                    if !relaunch(&[]) {
                        // Something keeps the new one from starting, an antivirus perhaps.
                        update::undo();
                        self.updating = false;
                        self.tell(say::update_failed());
                    }
                }
                News::Installed(Err(e)) => {
                    log(&format!("update: {e}"));
                    self.updating = false;
                    self.tell(say::update_failed());
                }
                News::Found(n, r) if n == self.search => {
                    if let Page::Places(s) = &mut self.view.page {
                        (s.found, s.message) = match r {
                            Ok(l) => {
                                let m: Option<fn() -> &'static str> = if l.is_empty() { Some(say::nothing_found) } else { None };
                                (l, m)
                            }
                            Err(e) => {
                                log(&e);
                                (vec![], Some(say::search_failed as fn() -> &'static str))
                            }
                        };
                    }
                }
                News::Chart(n, (lat, lon, zoom), r) if n == CHARTED.load(Ordering::Relaxed) => {
                    if let Page::Chart(s) = &mut self.view.page {
                        s.failed = r.is_err();
                        match r {
                            Ok((w, h, b)) => s.map = Some((Bitmap::new(w, h, b), lat, lon, zoom)),
                            Err(e) => log(&format!("map: {e}")),
                        }
                    }
                }
                News::Chosen(n, p) if n == self.search => {
                    if let Page::Chart(s) = &self.view.page {
                        let end = s.end;
                        self.take(p, end);
                    }
                }
                News::Outlook(n, i, state) if n == self.search => {
                    if let Some(p) = self.view.cfg.places.get(i) {
                        let k = p.key();
                        self.glances.retain(|g| g.0 != k && g.1.elapsed() < GLANCE);
                        self.glances.push((k, Instant::now(), state));
                    }
                    if let Page::Places(s) = &mut self.view.page {
                        if let Some(x) = s.states.get_mut(i) {
                            *x = Some(state);
                        }
                    }
                }
                News::Position(Ok((lat, lon))) => {
                    self.locating = false;
                    if self.view.cfg.select(Place { name: say::my_position().into(), hint: "GPS".into(), lat, lon, located: true }) {
                        self.enter();
                    } else {
                        self.tell(say::places_full());
                    }
                }
                News::Position(Err(e)) => {
                    self.locating = false;
                    self.tell(e);
                }
                News::Over => {
                    log(&format!("simulation over, score {:?}", self.view.score.tally));
                    if self.trial {
                        unsafe { PostQuitMessage(0) }
                    } else {
                        relaunch(&[]);
                    }
                }
                _ => {}
            }
        }
        self.paint();
    }
    /// Show the button for a new version, or take it away.
    fn offer(&mut self, r: Option<Release>) {
        self.view.update = r.as_ref().map(|r| r.version.clone());
        self.release = r;
        self.arrange();
    }
    /// The button was clicked: fetch it, and start again as the new version.
    fn upgrade(&mut self) {
        let Some(r) = self.release.clone().filter(|_| !self.updating) else { return };
        self.updating = true;
        self.tell(say::updating());
        let post = self.post.clone();
        std::thread::spawn(move || post.send(News::Installed(update::install(&r))));
        self.paint();
    }
    /// Say something in the detail line for a while.
    fn tell(&mut self, s: &'static str) {
        self.view.note = Some(s);
        self.note_until = Some(Instant::now() + Duration::from_secs(20));
    }

    // ---- animation

    /// Run the animation if there is a reason to, stop it otherwise.
    fn animate(&mut self) {
        let v = &mut self.view;
        v.playing = self.laps > 0 && v.full() && v.lively();
        self.dozing = false;
        unsafe {
            if v.playing {
                SetTimer(Some(self.hwnd), SHOW, STEP_MS, None);
            } else {
                self.laps = 0;
                let _ = KillTimer(Some(self.hwnd), SHOW);
                self.gfx.trim();
            }
        }
    }
    /// A few points: another window may cover only some of the widget.
    fn uncovered(&self) -> bool {
        if self.away {
            return false;
        }
        unsafe {
            let mut r = RECT::default();
            let _ = GetWindowRect(self.hwnd, &mut r);
            [(1, 1), (1, 3), (3, 1), (3, 3)].iter().any(|(i, j)| WindowFromPoint(POINT { x: r.left + (r.right - r.left) * i / 4, y: r.top + (r.bottom - r.top) * j / 4 }) == self.hwnd)
        }
    }
    fn step(&mut self) {
        let shown = !self.away && (self.demo || self.uncovered());
        if shown == self.dozing {
            self.dozing = !shown;
            unsafe { SetTimer(Some(self.hwnd), SHOW, if shown { STEP_MS } else { 1500 }, None) };
        }
        if !shown || Instant::now() < self.wait {
            return;
        }
        let v = &mut self.view;
        let (a, b) = v.span();
        let before = v.t;
        let mut glide = false;
        if before >= b {
            // Back to the start of the hour, but not with a jump.
            if !std::mem::replace(&mut self.turning, true) {
                self.wait = Instant::now() + Duration::from_millis(TURN_MS);
                let _ = self.dim(0.0);
                return;
            }
            self.laps -= 1;
            if self.laps == 0 {
                v.t = 0.0;
                self.animate();
                return self.paint();
            }
            v.t = a;
        } else {
            // In step with the painted pictures.
            v.t = (((before + 1.0) / STEP).floor() * STEP + STEP).min(b);
            glide = v.t - before > STEP - 1.0;
            // Rest for a moment on the present and at the end.
            if before < 0.0 && v.t >= 0.0 {
                v.t = 0.0;
                self.wait = Instant::now() + Duration::from_millis(1200);
            } else if v.t >= b {
                self.wait = Instant::now() + Duration::from_millis(2000);
            }
        }
        let shown = self.advance(glide).and_then(|_| if std::mem::take(&mut self.turning) { self.dim(1.0) } else { Ok(()) });
        if let Err(e) = shown {
            log(&format!("painting: {e}"));
            self.gfx.recover();
        }
    }

    // ---- what the user does

    fn zoom(&mut self, d: i32) {
        if let Page::Chart(s) = &mut self.view.page {
            let z = (s.zoom as i32 + d).clamp(view::CHART_ZOOM.0 as i32, view::CHART_ZOOM.1 as i32) as u8;
            if z != s.zoom {
                s.zoom = z;
                self.chart(200);
            }
            return;
        }
        let z = (self.view.cfg.zoom as i32 + d).clamp(5, 10) as u8;
        if z == self.view.cfg.zoom || !self.view.full() {
            return;
        }
        let before = self.view.scale;
        self.view.cfg.zoom = z;
        self.save();
        self.use_scale();
        if before != self.view.scale {
            self.order();
        }
        self.fetch_map();
        self.animate();
        self.paint();
    }
    /// Painted a moment later, once for all that happens until then: a shaken mouse would ask for more
    /// than the screen can take.
    fn point_at(&mut self, z: Option<Zone>) {
        if z != self.view.hover {
            self.view.hover = z;
            self.paint_soon();
        }
    }
    fn paint_soon(&mut self) {
        if !std::mem::replace(&mut self.hovering, true) {
            unsafe { SetTimer(Some(self.hwnd), HOVER, 25, None) };
        }
    }
    /// Explain a setting once the pointer stays on it. From one to the next there is no wait.
    fn rest_on(&mut self, k: Option<Key>) {
        if k == self.resting {
            return;
        }
        self.resting = k;
        if self.view.tip.is_some() {
            self.view.tip = k;
            self.paint_soon();
        } else if k.is_some() {
            unsafe { SetTimer(Some(self.hwnd), TIP, 450, None) };
        }
    }
    fn rested(&mut self) {
        unsafe { drop(KillTimer(Some(self.hwnd), TIP)) };
        if self.view.tip != self.resting {
            self.view.tip = self.resting;
            self.paint_soon();
        }
    }
    fn hovered(&mut self) {
        self.hovering = false;
        unsafe { drop(KillTimer(Some(self.hwnd), HOVER)) };
        self.paint();
        if !self.view.playing {
            self.gfx.trim();
        }
    }
    /// A notch of the wheel is 120. Touchpads send less at a time.
    fn wheel(&mut self, d: i32) {
        if d.signum() != self.wheel.signum() {
            self.wheel = 0;
        }
        self.wheel += d;
        let n = self.wheel / 120;
        self.wheel -= n * 120;
        if n != 0 {
            self.zoom(n);
        }
    }
    fn scrub(&mut self, x: f32) {
        self.view.t = self.view.time_at(x);
        self.laps = 0;
        self.animate();
        self.paint();
    }
    /// Look for a place to watch, or for one end of the trips.
    fn open_places(&mut self, end: Option<usize>) {
        self.search += 1;
        let c = &self.view.cfg;
        let known = |p: &Place| self.glances.iter().find(|g| g.0 == p.key() && g.1.elapsed() < GLANCE).map(|g| g.2);
        let states: Vec<_> = c.places.iter().enumerate().map(|(i, p)| if i == c.active { Some(self.view.state) } else { known(p) }).collect();
        // The others are only asked about when someone looks, and as long as they do.
        let (n, post) = (self.search, self.post.clone());
        LOOKUP.store(n, Ordering::Relaxed);
        let others: Vec<_> = c.places.iter().enumerate().filter(|(i, _)| states[*i].is_none()).map(|(i, p)| (i, p.lat, p.lon)).collect();
        self.view.page = Page::Places(Search { states, end, ..Default::default() });
        if !others.is_empty() && !self.demo {
            std::thread::spawn(move || {
                let c = Client;
                for (i, lat, lon) in others {
                    if LOOKUP.load(Ordering::Relaxed) != n {
                        return;
                    }
                    post.send(News::Outlook(n, i, glance(&c, lat, lon)));
                }
            });
        }
        self.animate();
        self.arrange();
    }
    /// Choose on a map, around the first result or else the selected place.
    fn open_chart(&mut self) {
        let (from, end, typed) = match &self.view.page {
            Page::Places(s) => (s.found.first(), s.end, !s.text.is_empty()),
            _ => (None, None, false),
        };
        let known = end.and_then(|e| self.view.cfg.ends[e.min(1)].as_ref());
        let p = from.or(known).unwrap_or(self.view.cfg.place());
        let (lat, lon) = (p.lat, p.lon);
        self.search += 1;
        LOOKUP.store(self.search, Ordering::Relaxed);
        self.view.page = Page::Chart(Chart { lat, lon, zoom: if typed { 13 } else { 12 }, map: None, end, naming: false, failed: false });
        self.arrange();
        self.chart(0);
    }
    /// Fetch the map to choose on, once it has stayed the same for a moment.
    fn chart(&mut self, wait: u64) {
        let Page::Chart(s) = &self.view.page else { return };
        let (lat, lon, zoom, dpi, post) = (s.lat, s.lon, s.zoom, self.view.dpi, self.post.clone());
        let n = CHARTED.fetch_add(1, Ordering::Relaxed) + 1;
        let (w, h) = ((view::CHART.w * dpi).ceil() as usize, (view::CHART.h * dpi).ceil() as usize);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            if CHARTED.load(Ordering::Relaxed) == n {
                let r = Client.fetch_map(lat, lon, zoom, w, h);
                post.send(News::Chart(n, (lat, lon, zoom), r.map(|b| (w as u32, h as u32, b))));
            }
        });
        self.paint();
    }
    /// The map to choose on follows the pointer.
    fn pull(&mut self, x: f32, y: f32) {
        let Some((ox, oy, moved)) = self.grab else { return };
        // A shaky click is still a click.
        if !moved && (x - ox).hypot(y - oy) < 4.0 {
            return;
        }
        self.grab = Some((x, y, true));
        let dpi = self.view.dpi;
        if let Page::Chart(s) = &mut self.view.page {
            s.shift(ox - x, oy - y, dpi);
        }
        self.paint_soon();
    }
    /// Let go of it. A click without a move brings that spot to the middle.
    fn let_go(&mut self) {
        let Some((x, y, moved)) = self.grab.take() else { return };
        let dpi = self.view.dpi;
        if let Page::Chart(s) = &mut self.view.page {
            if !moved {
                let (cx, cy) = view::CHART.center_point();
                s.shift(x - cx, y - cy, dpi);
            }
        }
        self.chart(150);
    }
    /// Ask what the spot in the middle is called, then take it.
    fn choose(&mut self) {
        let Page::Chart(s) = &mut self.view.page else { return };
        if std::mem::replace(&mut s.naming, true) {
            return;
        }
        let (lat, lon) = (s.lat, s.lon);
        self.search += 1;
        let (n, post) = (self.search, self.post.clone());
        std::thread::spawn(move || post.send(News::Chosen(n, Client.name_at(lat, lon))));
        self.paint();
    }
    /// Watch this place, or make it one end of the trips.
    fn take(&mut self, p: Place, end: Option<usize>) {
        if let Some(e) = end {
            self.view.cfg.ends[e.min(1)] = Some(p);
            self.left = [0; 3];
            self.save();
            self.turn_to(Page::Trips);
        } else if self.view.cfg.select(p) {
            self.enter();
        } else {
            if !matches!(self.view.page, Page::Places(_)) {
                self.open_places(None);
            }
            if let Page::Places(s) = &mut self.view.page {
                (s.found, s.message) = (vec![], Some(say::places_full as fn() -> &'static str));
            }
            self.paint();
        }
    }
    /// The colours of the theme, after it or that of Windows has changed.
    fn dress(&mut self) {
        self.view.pal = palette(self.view.cfg.theme);
        let r = glass_style(&self.gfx, self.view.dpi).and_then(|s| self.glass.style(&s, &self.view.pal));
        if let Err(e) = r {
            log(&format!("style: {e}"));
        }
        self.paint();
    }
    fn go_home(&mut self) {
        self.search += 1;
        LOOKUP.store(self.search, Ordering::Relaxed);
        self.view.page = Page::Home;
        self.arrange();
    }
    fn look_up(&mut self) {
        let Page::Places(s) = &self.view.page else { return };
        self.search += 1;
        let (n, t, post) = (self.search, s.text.trim().to_string(), self.post.clone());
        if t.chars().count() >= 2 {
            LOOKUP.store(n, Ordering::Relaxed);
            std::thread::spawn(move || {
                let l = match Client.places(&t) {
                    Ok(l) if !net::settled(&t, &l) => l,
                    r => return post.send(News::Found(n, r)),
                };
                if !l.is_empty() {
                    post.send(News::Found(n, Ok(l.clone())));
                }
                // Not at every pause in the typing.
                std::thread::sleep(Duration::from_millis(900));
                if LOOKUP.load(Ordering::Relaxed) == n {
                    post.send(News::Found(n, Ok(Client.further(&t, l))));
                }
            });
        }
    }
    fn typed(&mut self, c: char) {
        let Page::Places(s) = &mut self.view.page else {
            if c == '\r' && matches!(self.view.page, Page::Chart(_)) {
                self.choose();
            }
            if c == '\u{1b}' && !matches!(self.view.page, Page::Home) {
                self.go_home();
            }
            return;
        };
        match c {
            '\u{1b}' => return self.go_home(),
            '\r' if !s.text.is_empty() => return self.click(Zone::Pick(0), 0.0, 0.0),
            '\u{8}' => drop(s.text.pop()),
            c if !c.is_control() && s.text.chars().count() < 120 => s.text.push(c),
            _ => return,
        }
        s.found.clear();
        s.message = None;
        self.search += 1;
        LOOKUP.store(self.search, Ordering::Relaxed);
        unsafe { SetTimer(Some(self.hwnd), TYPING, 300, None) };
        self.view.hover = None;
        self.paint();
    }
    fn refresh(&mut self) {
        self.view.t = 0.0;
        self.laps = 2;
        self.order();
        self.animate();
        self.paint();
    }
    fn locate(&mut self) {
        if std::mem::replace(&mut self.locating, true) {
            return;
        }
        self.tell(say::locating());
        let post = self.post.clone();
        std::thread::spawn(move || post.send(News::Position(sys::locate())));
        self.paint();
    }
    fn turn_to(&mut self, p: Page) {
        self.search += 1;
        self.view.page = p;
        self.arrange();
    }
    fn set(&mut self, k: Key, i: usize) {
        match k {
            Key::Trips => return self.turn_to(Page::Trips),
            Key::Score => return self.turn_to(Page::Score),
            Key::Home | Key::Work => return self.open_places(Some((k == Key::Work) as usize)),
            _ => {}
        }
        let c = &mut self.view.cfg;
        match k {
            Key::Alerts => c.alerts = !c.alerts,
            Key::Approach => c.approach = !c.approach,
            Key::Level => c.min_level = i as u8 + 2,
            Key::Lead => c.lead = LEADS[i],
            Key::Night => c.quiet_nights = !c.quiet_nights,
            Key::Warnings => c.warnings = !c.warnings,
            Key::SnowHail => c.snow_hail = !c.snow_hail,
            Key::Sound => c.sound = !c.sound,
            Key::Ending => c.ending = !c.ending,
            Key::Rainy => c.rainy = !c.rainy,
            // Takes effect once the widget is put away, or it would vanish under the click.
            Key::Desktop => c.desktop = !c.desktop,
            Key::Theme => {
                c.theme = i.min(2) as u8;
                self.dress();
            }
            Key::Length => c.trip_minutes = LENGTHS[i],
            Key::Days => c.weekends = i == 1,
            Key::Go | Key::Back | Key::Lunch => {
                let n = view::trip_of(k);
                let t = &mut c.trips[n];
                match i {
                    1 => t.on = !t.on,
                    // Setting the time is asking for it.
                    _ => (t.on, t.at) = (true, (t.at + [-15, 0, 15][i]).rem_euclid(1440)),
                }
                self.left[n] = 0;
            }
            Key::Trips | Key::Score | Key::Home | Key::Work => {}
            Key::Startup => {
                sys::toggle_startup();
                self.view.startup = sys::starts_with_windows();
            }
            Key::Updates => {
                c.updates = !c.updates;
                update::allow(c.updates);
                if c.updates {
                    let post = self.post.clone();
                    std::thread::spawn(move || match update::look() {
                        Ok(r) => post.send(News::Update(r)),
                        Err(e) => log(&format!("update: {e}")),
                    });
                } else {
                    self.offer(None);
                }
            }
            Key::Language => {
                c.english = i == 1;
                say::set_english(c.english);
                sys::register();
                self.tray = None;
                self.update_tray();
            }
            Key::Test => {
                let now = unix_now();
                let slots = [(now, 1), (now + 900, 2), (now + 1200, 3), (now + 1800, 4), (now + 2400, 2), (now + 2700, 1), (now + 3600, 1)];
                sys::notify(&say::test_title(&c.place().name), say::test_body(), Logo::Rain(3), icons::banner(&self.gfx, Logo::Rain(3), &slots, now), c.sound);
            }
        }
        self.save();
        self.paint();
    }
    fn click(&mut self, z: Zone, x: f32, y: f32) {
        match z {
            Zone::Places if matches!(self.view.page, Page::Places(_)) => self.go_home(),
            Zone::Places => self.open_places(None),
            Zone::Settings if matches!(self.view.page, Page::Settings) => self.go_home(),
            Zone::Settings => {
                self.view.startup = sys::starts_with_windows();
                self.view.page = Page::Settings;
                self.animate();
                self.arrange();
            }
            Zone::Close if matches!(self.view.page, Page::Trips | Page::Score) => self.turn_to(Page::Settings),
            Zone::Close => self.go_home(),
            Zone::Compact => {
                self.view.cfg.compact = !self.view.cfg.compact;
                self.view.page = Page::Home;
                self.save();
                self.animate();
                self.arrange();
            }
            Zone::Locate => self.locate(),
            Zone::Refresh => self.refresh(),
            Zone::Plus => self.zoom(1),
            Zone::Minus => self.zoom(-1),
            Zone::Play => {
                self.laps = if self.view.playing { 0 } else { 10 };
                self.animate();
                self.paint();
            }
            Zone::Line => self.scrub(x),
            Zone::Tab(days) => {
                self.view.days = days;
                self.paint();
            }
            Zone::Update => self.upgrade(),
            Zone::Credits => sys::open(self.view.credit_at(x, y)),
            Zone::Pick(i) => {
                let end = if let Page::Places(s) = &self.view.page { s.end } else { None };
                if let Some(p) = self.view.listed().get(i).cloned() {
                    self.take(p, end);
                }
            }
            Zone::Forget(i) => {
                if self.view.cfg.forget(i) {
                    self.enter();
                }
                self.save();
                self.open_places(None);
            }
            Zone::Set(k, i) => self.set(k, i),
            Zone::OnMap => self.open_chart(),
            Zone::Choose => self.choose(),
            Zone::Chart => self.grab = Some((x, y, false)),
            // Moves the window, for which the app must not be borrowed.
            Zone::Map | Zone::Raise => {}
        }
    }
    /// The screen went off, or came back.
    fn screen(&mut self, on: bool) {
        if self.away != on {
            return;
        }
        self.away = !on;
        self.order();
        self.catch_up();
    }
    /// Seen again after a while: show the time it is now.
    fn catch_up(&mut self) {
        if self.behind && self.uncovered() {
            self.tick();
        }
    }
    /// As each minute begins: the countdown moves on.
    fn tick(&mut self) {
        unsafe { SetTimer(Some(self.hwnd), CLOCK, sys::to_next_minute(), None) };
        self.judge(false);
        self.warn();
        if self.view.map.is_none() && !self.demo && !self.away && Instant::now() >= self.map_wait {
            self.fetch_map();
        }
        self.behind = !self.uncovered();
        if !self.behind {
            self.paint();
        }
        if !self.view.playing && !std::mem::replace(&mut self.rested, true) {
            self.gfx.trim();
            sys::rest();
        }
    }
}

/// Where the widget hangs while it is open as a menu.
#[derive(Clone, Copy)]
struct Perch {
    /// The icon clicked, on the screen.
    icon: POINT,
    /// Where the widget was on the desktop.
    home: (i32, i32),
    /// The window in front once it was open, to notice when someone turns to another.
    front: HWND,
    looks: u32,
}
/// Beside a point at the edge of the screen, as a menu would be.
fn beside(p: POINT, w: i32, h: i32) -> (i32, i32) {
    const GAP: i32 = 8;
    unsafe {
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut i);
        hang(p, (w, h), i.rcWork, GAP)
    }
}
fn hang(p: POINT, (w, h): (i32, i32), r: RECT, gap: i32) -> (i32, i32) {
    let y = if p.y > (r.top + r.bottom) / 2 { p.y - h } else { p.y };
    ((p.x - w / 2).min(r.right - w - gap).max(r.left + gap), y.min(r.bottom - h - gap).max(r.top + gap.min((r.bottom - r.top - h).max(0))))
}
/// Keep the window out of sight while it moves, or it would flash where it was, or as it was.
fn veil(h: HWND, on: bool) {
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &BOOL(on as i32) as *const _ as _, 4);
    }
}
/// Open the widget over everything, by the icon just clicked, until someone clicks elsewhere.
fn drop_down(h: HWND) {
    let mut r = RECT::default();
    let mut icon = POINT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
        let _ = GetCursorPos(&mut icon);
        // Forget the clicks so far.
        pressed();
    }
    RAISED.store(true, Ordering::Relaxed);
    veil(h, true);
    let (w, t) = (r.right - r.left, r.bottom - r.top);
    let (x, y) = beside(icon, w, t);
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
    }
    // Drawn while nobody sees it; the first look shows it.
    with(|a| {
        a.perch = Some(Perch { icon, home: (r.left, r.top), front: HWND::default(), looks: 0 });
        let _ = a.glass.root.SetOpacity(0.0);
        // What it shows is of now, unless it was covered or hidden.
        if std::mem::replace(&mut a.behind, false) {
            a.paint();
        }
    });
    unsafe { SetTimer(Some(h), PERCH, 10, None) };
}
/// Whether a mouse button is down, or was since the last time asked.
unsafe fn pressed() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().fold(false, |a, k| GetAsyncKeyState(k.0 as i32) != 0 || a)
}
/// Open as a menu: put it away as soon as someone clicks elsewhere, turns to another window or gives up.
fn watch_perch(h: HWND) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let ours = |w: HWND| {
            let mut id = 0;
            GetWindowThreadProcessId(w, Some(&mut id));
            id == GetCurrentProcessId()
        };
        let (down, front) = (pressed(), GetForegroundWindow());
        let escape = GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0;
        let away = with(|a| {
            let home = matches!(a.view.page, Page::Home);
            let q = a.perch.as_mut()?;
            q.looks += 1;
            if q.looks == 1 {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let from = ((q.icon.x.clamp(r.left, r.right) - r.left) as f32, (q.icon.y.clamp(r.top, r.bottom) - r.top) as f32);
                veil(h, false);
                let _ = a.glass.pop_in(from, Motion::default().popover());
                SetTimer(Some(h), PERCH, 40, None);
            }
            // The bar may still be settling down after the click.
            if q.looks < 8 {
                q.front = front;
                return None;
            }
            let near = (p.x - q.icon.x).abs().max((p.y - q.icon.y).abs()) < 40;
            if down && !ours(WindowFromPoint(p)) {
                return Some(near);
            }
            let turned = front != q.front && !front.is_invalid() && !ours(front);
            (turned || escape && home).then_some(false)
        }).flatten();
        if let Some(near) = away {
            with(|a| a.shut = near.then(Instant::now));
            raise(h, false);
        }
    }
}

/// Keep a window whole on one screen.
fn keep_on_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let m = MonitorFromRect(&RECT { left: x, top: y, right: x + w, bottom: y + h }, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let r = i.rcWork;
        (x.min(r.right - w).max(r.left), y.min(r.bottom - h).max(r.top))
    }
}

fn menu(h: HWND) {
    let (compact, muted) = with(|a| (a.view.cfg.compact, a.muted > unix_now())).unwrap_or_default();
    let items: [(usize, &str); 12] = [(8, say::show()), (1, say::refresh()), (2, say::places()), (3, say::use_position()), (0, ""), (9, say::mute()), (4, say::compact()), (5, say::settings()), (6, say::test()), (10, say::simulate()), (0, ""), (7, say::quit())];
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (i, t) in items {
            let f = if i == 0 { MF_SEPARATOR } else if (i == 4 && compact) || (i == 9 && muted) { MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, f, i, &HSTRING::from(t));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(h);
        // Runs a loop of its own, so the app must not be borrowed here.
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None).0;
        let _ = DestroyMenu(m);
        let _ = with(|a| match c {
            1 => a.refresh(),
            2 => a.open_places(None),
            9 => a.mute(!muted),
            10 => drop(relaunch(&["--simulate"])),
            3 => a.locate(),
            4 => a.click(Zone::Compact, 0.0, 0.0),
            5 => {
                a.view.page = Page::Home;
                a.click(Zone::Settings, 0.0, 0.0)
            }
            6 => a.set(Key::Test, 0),
            _ => {}
        });
        match c {
            2 => drop(SetFocus(Some(h))),
            7 => {
                remove_tray(h);
                PostQuitMessage(0)
            }
            8 => raise(h, !RAISED.load(Ordering::Relaxed)),
            _ => {}
        }
    }
}

fn remove_tray(h: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() });
    }
}
/// Bring the widget above everything, or put it back on the desktop.
fn raise(h: HWND, up: bool) {
    RAISED.store(up, Ordering::Relaxed);
    unsafe {
        let _ = KillTimer(Some(h), PERCH);
        // Back from the icon to its place on the desktop.
        let perch = with(|a| a.perch.take()).flatten();
        if let Some(p) = perch {
            veil(h, true);
            // Put away before it was even shown.
            if p.looks == 0 {
                with(|a| a.glass.root.SetOpacity(1.0));
            }
            if with(|a| !matches!(a.view.page, Page::Home)) == Some(true) {
                with(App::go_home);
            }
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let (x, y) = with(|a| a.view.cfg.window).flatten().unwrap_or(p.home);
            let (x, y) = keep_on_screen(x, y, r.right - r.left, r.bottom - r.top);
            let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
        }
        let seen = if up || with(|a| a.view.cfg.desktop || a.demo) != Some(false) { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        let _ = SetWindowPos(h, Some(if up { HWND_TOPMOST } else { HWND_BOTTOM }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | seen);
        if perch.is_some() {
            veil(h, false);
        }
    }
    with(|a| {
        a.view.raised = up;
        a.paint()
    });
}

/// Leave, and start again with these options.
fn relaunch(with: &[&str]) -> bool {
    match std::env::current_exe().and_then(|e| std::process::Command::new(e).args(with).arg("--wait").spawn()) {
        Ok(_) => {
            unsafe { PostQuitMessage(0) };
            true
        }
        // Better this one than none.
        Err(e) => {
            log(&format!("could not start again: {e}"));
            false
        }
    }
}
/// Start again in a new process, for when Explorer took the window down with it.
fn restart() {
    if let Err(e) = std::env::current_exe().and_then(|e| {
        std::process::Command::new(e).args(std::env::args().skip(1).filter(|a| a != "--wait" && !a.starts_with(sys::LINK))).arg("--wait").spawn()
    }) {
        log(&format!("could not start again: {e}"));
    }
    unsafe { PostQuitMessage(0) }
}

fn pointer_down(h: HWND, x: f32, y: f32) {
    let z = with(|a| a.view.zone(x / a.view.dpi, y / a.view.dpi)).flatten();
    unsafe {
        match z {
            None | Some(Zone::Map) => {
                // Let Windows drag the window; this runs a loop of its own too.
                let _ = ReleaseCapture();
                SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
            }
            // Open as a menu, the pin keeps it there.
            Some(Zone::Raise) if with(|a| a.perch.is_some() && !a.view.raised) == Some(true) => {
                let _ = KillTimer(Some(h), PERCH);
                with(|a| {
                    a.view.raised = true;
                    a.paint()
                });
            }
            Some(Zone::Raise) => raise(h, !RAISED.load(Ordering::Relaxed)),
            Some(z) => {
                if matches!(z, Zone::Line | Zone::Chart) {
                    SetCapture(h);
                }
                let keys = with(|a| {
                    a.dragging = z == Zone::Line;
                    a.click(z, x / a.view.dpi, y / a.view.dpi);
                    !matches!(a.view.page, Page::Home)
                });
                if keys == Some(true) {
                    let _ = SetForegroundWindow(h);
                    let _ = SetFocus(Some(h));
                }
            }
        }
    }
}

fn pointer_moved(h: HWND, x: f32, y: f32) {
    with(|a| {
        // Whatever Windows has said, someone is there.
        a.screen(true);
        let s = a.view.dpi;
        if a.dragging {
            return a.scrub(x / s);
        }
        if a.grab.is_some() {
            return a.pull(x / s, y / s);
        }
        if !a.inside {
            a.inside = true;
            unsafe {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            }
        }
        let z = a.view.zone(x / s, y / s);
        a.point_at(z);
        let k = a.view.setting_at(x / s, y / s);
        a.rest_on(k);
    });
}

unsafe extern "system" fn came_forward(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with(App::catch_up);
}

extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let xy = || ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32);
    let frame = || unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        r
    };
    unsafe {
        match m {
            WM_NEWS => drop(with(App::receive)),
            WM_TIMER => match w.0 {
                SHOW => drop(with(App::step)),
                TYPING => {
                    let _ = KillTimer(Some(h), TYPING);
                    with(App::look_up);
                }
                HOVER => drop(with(App::hovered)),
                TIP => drop(with(App::rested)),
                PERCH => watch_perch(h),
                _ => drop(with(App::tick)),
            },
            // Always under every other window, unless called up.
            WM_WINDOWPOSCHANGING => (*(l.0 as *mut WINDOWPOS)).hwndInsertAfter = if RAISED.load(Ordering::Relaxed) { HWND_TOPMOST } else { HWND_BOTTOM },
            WM_TRAY => match l.0 as u32 {
                WM_LBUTTONUP => {
                    let shut = with(|a| a.shut.take()).flatten().is_some_and(|t| t.elapsed() < Duration::from_millis(700));
                    if RAISED.load(Ordering::Relaxed) {
                        raise(h, false)
                    } else if !shut {
                        drop_down(h)
                    }
                }
                WM_RBUTTONUP => menu(h),
                _ => {}
            },
            WM_LINK => {
                if w.0 == 2 {
                    with(|a| a.mute(true));
                } else {
                    with(App::go_home);
                    raise(h, true);
                }
            }
            // Colours or transparency changed.
            WM_SETTINGCHANGE => drop(with(|a| {
                a.dress();
            })),
            m if m == TASKBAR.load(Ordering::Relaxed) && m != 0 => drop(with(|a| {
                a.tray = None;
                a.update_tray();
            })),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => pointer_down(h, xy().0, xy().1),
            WM_LBUTTONUP => {
                with(|a| {
                    a.dragging = false;
                    a.let_go();
                });
                let _ = ReleaseCapture();
            }
            WM_CAPTURECHANGED => drop(with(|a| (a.dragging, a.grab) = (false, None))),
            WM_MOUSEMOVE => pointer_moved(h, xy().0, xy().1),
            WM_MOUSELEAVE => drop(with(|a| {
                a.inside = false;
                a.point_at(None);
                a.rest_on(None);
            })),
            WM_SETCURSOR => {
                let hand = with(|a| !matches!(a.view.hover, None | Some(Zone::Map))).unwrap_or(false);
                SetCursor(LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).ok());
                return LRESULT(1);
            }
            WM_MOUSEWHEEL => drop(with(|a| a.wheel((w.0 >> 16) as i16 as i32))),
            WM_RBUTTONUP => menu(h),
            WM_CHAR => drop(with(|a| a.typed(char::from_u32(w.0 as u32).unwrap_or('\0')))),
            WM_EXITSIZEMOVE => {
                let r = frame();
                with(|a| {
                    // Moved while open as a menu: it still goes home afterwards.
                    if a.perch.is_some() && !a.view.raised {
                        return;
                    }
                    a.perch = None;
                    a.view.cfg.window = Some((r.left, r.top));
                    a.save();
                });
            }
            WM_DISPLAYCHANGE => {
                let r = frame();
                let (x, y) = keep_on_screen(r.left, r.top, r.right - r.left, r.bottom - r.top);
                let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                with(|a| {
                    a.gfx.recover();
                    a.paint();
                });
            }
            WM_DPICHANGED => {
                if with(|a| fitting(h, &mut a.view) != a.view.dpi) == Some(true) {
                    restart();
                }
            }
            // Awake again: what we know is hours old.
            WM_POWERBROADCAST if w.0 == PBT_APMRESUMEAUTOMATIC as usize => drop(with(|a| a.order())),
            WM_POWERBROADCAST if w.0 == PBT_POWERSETTINGCHANGE as usize => {
                let s = &*(l.0 as *const POWERBROADCAST_SETTING);
                if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                    // 0 is off, 1 on, 2 dimmed.
                    let on = s.Data[0] != 0;
                    with(|a| a.screen(on));
                }
            }
            WM_TIMECHANGE => {
                sys::trust_clock();
                with(|a| a.order());
            }
            WM_CLOSE => {
                remove_tray(h);
                PostQuitMessage(0);
            }
            WM_DESTROY => restart(),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

fn glass_style(gfx: &Rc<Gfx>, dpi: f32) -> Result<GlassStyle> {
    GlassStyle::new(gfx, if sys::transparency() { Backdrop::Live } else { Backdrop::Solid }, dpi, 0.6)
}
/// The scale of the screen, or less where the whole widget would not fit.
fn fitting(h: HWND, v: &mut View) -> f32 {
    unsafe {
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i);
        let room = (i.rcWork.bottom - i.rcWork.top - 8) as f32;
        (GetDpiForWindow(h) as f32 / 96.0).min(room / v.tallest()).max(0.75)
    }
}

fn new_view(cfg: Settings, dpi: f32) -> View {
    say::set_english(cfg.english);
    let pal = palette(cfg.theme);
    View {
        scale: scale_for(cfg.zoom), cfg, state: State::of(Kind::Loading), note: None, updated: None, slots: vec![], spell: None, spell_form: Form::Rain, votes: Votes::default(), abroad: false, foreseen: false, weather: None, warnings: vec![], update: None,
        frames: vec![], motion: None, nearest: None, front: None, radar_failed: false, map: None, dpi, now: unix_now(), t: 0.0, playing: false, page: Page::Home, days: false,
        startup: false, score: Score::default(), hover: None, tip: None, raised: false, pal,
    }
}

/// A made up shower with everything that follows from it.
fn staged(v: &mut View, minutes: f32) -> Reel {
    let frames = radar::sample(v.now, minutes);
    let motion = Flow::new(&frames);
    let last = frames[6].clone();
    v.slots = radar::estimate(&last, &motion.clone().unwrap_or((0.0, 0.0).into()), v.now);
    v.spell = motion.as_ref().and_then(|m| radar::spell(&last, m, v.now));
    v.foreseen = true;
    v.state = analyse(&v.slots, v.now, v.now);
    v.nearest = radar::nearest(&last, motion.as_ref().map(|m| m.mean), v.cfg.place().lat);
    v.updated = Some(v.now);
    v.votes = Votes { official: Some(true), radar: Some(true), model: Some(false), ..Default::default() };
    Reel { frames, motion }
}

/// `--render file.png scene [minutes] [lat lon name] [en]`: draw into a file, without touching the screen.
/// Scenes: rain, live, places, search (with find=words), settings, compact.
fn render(args: &[String]) -> Res<()> {
    let text = |e: Error| e.to_string();
    let gfx = Gfx::new().map_err(text)?;
    let mut cfg = Settings::from_json(&serde_json::Value::Null);
    cfg.english = args.iter().any(|a| a == "en");
    if let [_, _, _, _, lat, lon, name, ..] = args {
        cfg.places = vec![Place { name: name.clone(), hint: String::new(), lat: lat.parse().map_err(|_| "lat")?, lon: lon.parse().map_err(|_| "lon")?, located: false }];
    }
    cfg.theme = if args.iter().any(|a| a == "light") { 1 } else { 2 };
    if let Some(z) = args.iter().find_map(|a| a.strip_prefix("zoom=")?.parse().ok()) {
        cfg.zoom = z;
    }
    let scene = args[2].as_str();
    if scene == "logos" {
        // One tile for each kind of weather, and the wide picture of an alert.
        let l = icons::ALL;
        let px = gfx.offscreen(l.len() as u32 * 100, 96, 1.0, |p| l.iter().enumerate().for_each(|(i, l)| icons::draw(p, rect(i as f32 * 100.0, 0.0, 96.0, 96.0), *l))).map_err(text)?;
        return icons::write_png(args[1].as_ref(), l.len() as u32 * 100, 96, px);
    }
    if let Some(l) = scene.strip_prefix("sound-") {
        let l = icons::ALL.into_iter().find(|i| i.name() == l).and_then(sound::wav).ok_or("no such sound")?;
        return std::fs::write(&args[1], l).map_err(|e| e.to_string());
    }
    if scene == "icon" {
        let px = gfx.offscreen(256, 256, 1.0, |p| icons::draw(p, p.area(), Logo::App)).map_err(text)?;
        return icons::write_png(args[1].as_ref(), 256, 256, px);
    }
    cfg.compact = scene == "compact";
    let mut v = new_view(cfg, 1.25);
    let (lat, lon) = (v.cfg.place().lat, v.cfg.place().lon);
    let c = Client;
    let (w, h) = ((MAP_W * v.dpi).ceil() as usize, (MAP_H * v.dpi).ceil() as usize);
    v.map = Some(Bitmap::new(w as u32, h as u32, c.map(lat, lon, v.cfg.zoom, w, h)?));
    let (weather, dept) = c.weather(lat, lon, v.now)?;
    v.weather = Some(weather);
    let reel;
    if scene == "live" {
        v.warnings = if dept.is_empty() { vec![] } else { c.warnings(&dept)? };
        let f = c.radar(lat, lon, v.scale, &[], &radar::HOUR)?;
        let m = Flow::new(&f);
        let last = f.last().ok_or("no picture")?.clone();
        reel = Reel { frames: f, motion: m.clone() };
        let far = c.radar(lat, lon, WIDE, &[], &radar::FEW)?;
        v.front = far.last().and_then(|f| radar::front(f, radar::motion(&far), lat));
        if v.scale == FINE {
            v.nearest = radar::nearest(&last, m.as_ref().map(|m| m.mean), lat);
            v.foreseen = last.calm() || m.is_some();
            v.spell = m.as_ref().and_then(|m| radar::spell(&last, m, v.now));
        }
        v.state = match c.rain(lat, lon)? {
            Rain::Reading { updated, slots, .. } => {
                v.updated = Some(updated);
                v.slots = slots;
                merge(analyse(&v.slots, updated, v.now), v.spell, v.now)
            }
            Rain::Uncovered => {
                v.abroad = true;
                let (slots, s) = from_radar(&last, &m, radar::nearest(&last, None, lat), v.now);
                v.slots = slots;
                s
            }
        };
    } else {
        reel = staged(&mut v, 20.0);
        v.warnings = vec![(1, 2)];
    }
    (v.frames, v.motion) = (reel.frames, reel.motion);
    match scene {
        "places" => {
            for (name, hint, lat) in [("Tour Eiffel", "Paris", 48.8584), ("Brest", "29200", 48.39), ("Lyon", "69001", 45.76)] {
                v.cfg.places.push(Place { name: name.into(), hint: hint.into(), lat, lon: 2.29, located: false });
            }
            let dry = State::of(Kind::Dry);
            v.page = Page::Places(Search { states: vec![Some(v.state), Some(State { minutes: 0, level: 2, ..v.state }), Some(dry), None], ..Default::default() });
            v.hover = Some(Zone::Forget(2));
        }
        "search" => {
            let q = args.iter().find_map(|a| a.strip_prefix("find=")).unwrap_or("tour eiffel");
            v.page = Page::Places(Search { text: q.into(), found: c.places(q)?, ..Default::default() });
            v.hover = Some(Zone::Pick(0));
        }
        "chart" => {
            let (w, h) = ((view::CHART.w * v.dpi).ceil() as usize, (view::CHART.h * v.dpi).ceil() as usize);
            let b = Bitmap::new(w as u32, h as u32, c.fetch_map(lat, lon, 13, w, h)?);
            v.page = Page::Chart(Chart { lat, lon, zoom: 13, map: Some((b, lat, lon, 13)), end: None, naming: false, failed: false });
        }
        "settings" => {
            v.page = Page::Settings;
            // The line of this number, explained.
            v.tip = args.iter().find_map(|a| a.strip_prefix("tip=")?.parse::<usize>().ok()).and_then(|i| view::KEYS.get(i).copied());
        }
        "trips" => {
            v.page = Page::Trips;
            v.cfg.ends = [("Gare de Lyon", 48.8443), ("Tour Eiffel", 48.8584)].map(|(n, lat)| Some(Place { name: n.into(), hint: "Paris".into(), lat, lon: 2.33, located: false }));
            v.cfg.trips[0].on = true;
            v.cfg.trips[2].on = true;
        }
        "score" => {
            v.page = Page::Score;
            let t = |seen, hit, said, wrong| score::Tally { seen, hit, said, wrong };
            v.score.since = v.now - 40 * 86_400;
            v.score.tally = [t(61, 56, 63, 8), t(61, 49, 52, 6), t(58, 51, 60, 9), t(5, 3, 4, 2)];
        }
        "update" => v.update = Some("0.1.2".into()),
        "days" => v.days = true,
        "snow" => {
            v.state.form = Form::Snow;
            v.spell_form = Form::Snow;
            v.votes.model = Some(true);
        }
        _ => {}
    }
    v.playing = v.lively();
    v.t = args.get(3).and_then(|t| t.parse::<f32>().ok()).unwrap_or(0.0) * 60.0;
    if args.iter().any(|a| a == "film") {
        // The map at twelve moments, from an hour ago to an hour from now.
        let (mw, mh) = ((MAP_W * v.dpi) as u32, (MAP_H * v.dpi) as u32);
        let v = std::cell::RefCell::new(v);
        let dpi = v.borrow().dpi;
        let px = gfx.offscreen(4 * mw, 3 * mh, dpi, |p| {
            for i in 0..12 {
                let mut v = v.borrow_mut();
                v.t = [-3000., -2700., -2400., -1200., -900., -600., -300., 0., 600., 1200., 2400., 3600.][i];
                p.inner(rect((i % 4) as f32 * MAP_W, (i / 4) as f32 * MAP_H, MAP_W, MAP_H), |p| {
                    p.clip(p.area());
                    v.draw_map(p)
                });
            }
        }).map_err(text)?;
        return icons::write_png(args[1].as_ref(), 4 * mw, 3 * mh, px);
    }
    let l = v.layout();
    let (pw, ph) = ((W * v.dpi) as u32, (l.h * v.dpi) as u32);
    let px = gfx.offscreen(pw, ph, v.dpi, |p| {
        p.fill(p.area(), 22.0, smooth_shapes::color::rgb(if v.pal.dark { 0x10151a } else { 0xf1f4f7 }));
        v.draw_base(p);
        if v.full() {
            p.inner(l.line, |p| v.draw_line(p));
            p.inner(l.map, |p| {
                p.clip(p.area());
                v.draw_map(p)
            });
        }
    }).map_err(text)?;
    icons::write_png(args[1].as_ref(), pw, ph, px)
}

/// Only one widget at a time. With `patient`, wait for the one before to be gone.
fn alone(patient: bool) -> Result<bool> {
    unsafe {
        for i in 0..if patient { 40 } else { 1 } {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(500));
            }
            if i == 10 {
                end_parent();
            }
            let m = CreateMutexW(None, true, w!("RainAlertWidget"))?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Ok(true); // Held until the process ends.
            }
            let _ = CloseHandle(m);
        }
        if patient {
            log("the former widget does not end");
        } else if let Ok(h) = FindWindowW(CLASS, None) {
            // Started twice: whoever did that wants to see it.
            let _ = PostMessageW(Some(h), WM_LINK, WPARAM(1), LPARAM(0));
        }
        Ok(false)
    }
}

/// The widget that started this one to take its place, and got stuck on its way out.
/// Only if it is a program of this very folder.
unsafe fn end_parent() {
    let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
    let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let (me, mut parent) = (GetCurrentProcessId(), 0);
    let mut more = Process32FirstW(all, &mut p).is_ok();
    while more && parent == 0 {
        if p.th32ProcessID == me {
            parent = p.th32ParentProcessID;
        }
        more = Process32NextW(all, &mut p).is_ok();
    }
    let _ = CloseHandle(all);
    let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, parent) else { return };
    let (mut path, mut n) = ([0u16; 1024], 1024);
    let named = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n).is_ok();
    let path = std::path::PathBuf::from(String::from_utf16_lossy(&path[..n as usize]));
    let low = |p: &std::path::Path| p.with_extension("").to_string_lossy().to_lowercase();
    if named && std::env::current_exe().is_ok_and(|e| low(&e) == low(&path)) {
        log("the former widget was stuck");
        let _ = TerminateProcess(h, 0);
    }
    let _ = CloseHandle(h);
}

fn run(args: &[String]) -> Result<()> {
    let has = |s: &str| args.iter().any(|a| a == s);
    // From a button of a notification: pass it on to the widget. Any web page could send such a
    // link too, so nothing else is ever read from it.
    if let Some(l) = args.iter().find_map(|a| a.strip_prefix(sys::LINK)) {
        let what = match l.trim_matches('/') { "show" => 1, "mute" => 2, _ => return Ok(()) };
        if let Ok(h) = unsafe { FindWindowW(CLASS, None) } {
            return unsafe { PostMessageW(Some(h), WM_LINK, WPARAM(what), LPARAM(0)) };
        }
        if what == 2 {
            return Ok(());
        }
    }
    let trial = has("--simulate") && has("silent");
    if !trial && !alone(has("--wait"))? {
        return Ok(());
    }
    let scene = has("--simulate").then(|| args.iter().find_map(|a| sim::Scene::named(a)).unwrap_or(sim::Scene::Rain));
    let demo = has("--demo") || scene.is_some();
    let mut cfg = if has("--demo") { Settings::from_json(&serde_json::Value::Null) } else { Settings::load() };
    if demo && (has("fr") || has("en")) {
        cfg.english = has("en");
    }
    say::set_english(cfg.english);
    let start = unix_now();
    if scene.is_some() {
        sys::simulate(trial);
        // A departure just as the rain comes, to see that advice too.
        let l = sys::local(start + (sim::HIT + 2) * 60);
        cfg.trips.iter_mut().for_each(|t| t.on = false);
        // Lunch in one of them.
        cfg.trips[if scene == Some(sim::Scene::Break) { 2 } else { 0 }] = sys::Trip { on: true, at: l.wHour as i64 * 60 + l.wMinute as i64 };
        cfg.weekends = true;
        cfg.quiet_nights = false;
        cfg.compact = false;
    }
    update::allow(cfg.updates && !demo);
    if !has("--demo") && !trial {
        sys::register();
    }
    unsafe {
        // Dark menus, like everything else.
        if let Ok(u) = LoadLibraryW(w!("uxtheme.dll")) {
            if let Some(f) = GetProcAddress(u, PCSTR(135 as _)) {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, extern "system" fn(i32) -> i32>(f)(2);
            }
        }
        let hi = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: CLASS, ..Default::default() });
        // Owned by the desktop, the window stays when everything is minimised. Explorer may take a while to come up.
        let mut desktop = FindWindowW(w!("Progman"), None);
        for _ in 0..60 {
            if desktop.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
            desktop = FindWindowW(w!("Progman"), None);
        }
        let (x, y) = cfg.window.unwrap_or((GetSystemMetrics(SM_CXSCREEN) - 740, 24));
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, &HSTRING::from(say::app()), WS_POPUP, x, y, 10, 10, desktop.ok(), None, Some(hi.into()), None)?;
        TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let mut view = new_view(cfg, 1.0);
        view.dpi = fitting(h, &mut view);
        let dpi = view.dpi;
        let on = BOOL(1);
        for a in [DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_EXCLUDED_FROM_PEEK] {
            let _ = DwmSetWindowAttribute(h, a, &on as *const _ as _, 4);
        }

        let gfx = Gfx::new()?;
        icons::prepare(&gfx);
        let c = gfx.compositor.clone();
        let target = c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, false)?;
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let glass = Glass::new(&gfx, (10.0, 10.0))?;
        glass.style(&glass_style(&gfx, dpi)?, &view.pal)?;
        root.Children()?.InsertAtTop(&glass.root)?;
        let (base, ground, front, label, line) = (gfx.layer()?, gfx.layer()?, gfx.layer()?, gfx.layer()?, gfx.layer()?);
        let (stage, sky) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let shots = [Shot { layer: gfx.layer()?, of: None, wet: false }, Shot { layer: gfx.layer()?, of: None, wet: false }];
        for s in &shots {
            sky.Children()?.InsertAtTop(&s.layer.visual)?;
        }
        let l = glass.content.Children()?;
        l.InsertAtTop(&base.visual)?;
        l.InsertAtTop(&stage)?;
        l.InsertAtTop(&line.visual)?;
        let l = stage.Children()?;
        l.InsertAtTop(&ground.visual)?;
        l.InsertAtTop(&sky)?;
        l.InsertAtTop(&front.visual)?;
        l.InsertAtTop(&label.visual)?;
        label.visual.SetOffset(Vector3 { X: (LABEL_X * dpi).round(), Y: (LABEL_X * dpi).round(), Z: 0.0 })?;
        stage.SetSize(Vector2 { X: MAP_W * dpi, Y: MAP_H * dpi })?;
        let g = c.CreateRoundedRectangleGeometry()?;
        g.SetSize(Vector2 { X: MAP_W * dpi, Y: MAP_H * dpi })?;
        g.SetCornerRadius(Vector2 { X: 14.0 * dpi, Y: 14.0 * dpi })?;
        stage.SetClip(&c.CreateGeometricClipWithGeometry(&g)?)?;

        let (tx, inbox) = channel();
        let post = Post(tx, h.0 as isize);
        let (orders, desk) = channel();
        let p = post.clone();
        std::thread::spawn(move || watch(desk, p));
        let mut app = App {
            odds: Default::default(), hwnd: h, view, base, stage, ground, shots, rushes: Rushes::default(), sky, turning: false, front, label, line, ground_of: None, glass, gfx, _target: target, orders, inbox, post, id: 0, search: 0, rain: None, offline: false, model: vec![], arome: vec![], nowcast: vec![], blind: false, foretold: vec![], tray: None, perch: None, shut: None, fine: Reel::default(), sharp: None, judged: 0, learn: Learn::default(), wide: Reel::default(), near: None,
            maps: HashMap::new(), coming: vec![], map_fails: 0, map_wait: Instant::now(), glances: vec![], told: vec![], here: String::new(), locating: false, hovering: false, resting: None, wheel: 0, alarm: Alarm::default(), day: Day::default(), grab: None, warned: vec![], note_until: None, laps: 0, wait: Instant::now(), dozing: false, dragging: false, inside: false, demo, trial, muted: 0, left: [0; 3], rested: false, away: false, release: None, updating: false, behind: false,
        };
        app.enter();
        if let Some(s) = scene {
            app.tell(say::simulated());
            let (post, id, pace) = (app.post.clone(), app.id, Duration::from_millis(if trial { 250 } else { 1500 }));
            std::thread::spawn(move || sim::play(post, id, s, start, pace));
        } else if demo {
            app.fine = staged(&mut app.view, 20.0);
            app.rain = Some(Rain::Reading { name: String::new(), updated: app.view.now, slots: app.view.slots.clone() });
            app.use_scale();
            app.judge(true);
            app.laps = 1000;
            app.animate();
            app.arrange();
        }
        let r = app.glass.target().rect;
        app.glass.pop_in((r.cx(), r.cy()), Motion::default().popover())?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        SetTimer(Some(h), CLOCK, sys::to_next_minute(), None);
        // Told when the screen goes off, and when another window comes forward: ours may be in sight again.
        let _ = RegisterPowerSettingNotification(HANDLE(h.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(came_forward), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if with(|a| a.view.cfg.desktop || a.demo) != Some(false) {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        log("started");
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        log("stopped");
        // The process ends here; Windows cleans up faster than we would. Not the polite way: freeing
        // Direct2D while the libraries are being taken down hangs or crashes.
        let _ = TerminateProcess(GetCurrentProcess(), 0);
        std::process::exit(0)
    }
}

fn main() {
    std::panic::set_hook(Box::new(|p| log(&format!("panic: {p}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    unsafe {
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        // The compositor lives as long as this queue.
        let queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA });
        if args.first().is_some_and(|a| a == "--render") && args.len() >= 3 {
            if let Err(e) = render(&args) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        if let Err(e) = queue.and_then(|_queue| run(&args)) {
            log(&format!("stopped: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hangs_from_its_icon() {
        // A bar at the bottom: above it, centred on the icon, never past the edges.
        let r = RECT { left: 0, top: 0, right: 1536, bottom: 900 };
        assert_eq!(hang(POINT { x: 1000, y: 940 }, (340, 688), r, 8), (830, 204));
        assert_eq!(hang(POINT { x: 1530, y: 940 }, (340, 688), r, 8).0, 1188);
        assert_eq!(hang(POINT { x: 3, y: 940 }, (340, 688), r, 8).0, 8);
        // At the top, below it; and a widget as tall as the screen still shows its top.
        let r = RECT { left: 0, top: 40, right: 1536, bottom: 960 };
        assert_eq!(hang(POINT { x: 1000, y: 20 }, (340, 688), r, 8), (830, 48));
        assert_eq!(hang(POINT { x: 1000, y: 20 }, (340, 920), r, 8).1, 40);
    }
    /// The radar alone, for real: `cargo test beyond_france -- --ignored --nocapture`.
    #[test]
    fn rain_does_not_flicker() {
        for i in 0..=10 {
            let [a, b] = fade(i as f32 / 10.0).map(|o| o * 0.7);
            assert!((a + b - a * b - 0.7).abs() < 0.001);
        }
    }
    #[test]
    #[ignore]
    fn beyond_france() {
        std::thread::scope(|s| {
            for (name, lat, lon) in [("Madrid", 40.4168, -3.7038), ("Dublin", 53.3498, -6.2603), ("Zurich", 47.3769, 8.5417), ("Brussels", 50.8503, 4.3517), ("London", 51.5074, -0.1278), ("Rome", 41.9028, 12.4964)] {
                s.spawn(move || {
                    let r = glance(&Client, lat, lon);
                    println!("{name}: {} / {}", say::title(&r), say::detail(&r));
                    assert!(r.radar_only && matches!(r.kind, Kind::Dry | Kind::Rain | Kind::NoData), "{name} {r:?}");
                });
            }
        });
        assert_eq!(glance(&Client, 50.45, 30.52).kind, Kind::Uncovered);
    }
    #[test]
    fn radar_alone() {
        let frames = radar::sample(6000, 20.0);
        let motion = Flow::new(&frames);
        let near = radar::nearest(&frames[6], None, 48.0);
        let (slots, s) = from_radar(&frames[6], &motion, near, 6000);
        assert!(s.radar_only && s.raining() && !slots.is_empty(), "{s:?}");
        // No telling where it goes, and nothing falls yet.
        let (slots, s) = from_radar(&frames[6], &None, near, 6000);
        assert!(slots.is_empty() && s.radar_only && s.kind == Kind::NoData, "{s:?}");
        let far = Some(radar::Nearest { km: 150.0, ..near.unwrap() });
        assert_eq!(from_radar(&frames[6], &None, far, 6000).1.kind, Kind::Dry);
        assert_eq!(from_radar(&Frame::dry(6000), &None, None, 6000).1.kind, Kind::Dry);
        assert_eq!(from_radar(&Frame::dry(0), &None, None, 6000).1.kind, Kind::Stale);
    }
    #[test]
    fn every_source_is_named() {
        let mut v = new_view(Settings::from_json(&serde_json::Value::Null), 1.0);
        let all = |v: &View| (16..W as i32 - 16).flat_map(|x| [32.0, 16.0].map(|up| v.credit_at(x as f32, v.layout().h - up))).collect::<Vec<_>>();
        let l = all(&v);
        assert!(["meteofrance.com", "rainviewer.com", "eumetnet.eu", "open-meteo.com", "geoservices.ign.fr"].iter().all(|n| l.iter().any(|u| u.contains(n))), "{l:?}");
        v.cfg.places[0] = Place { name: "Rome".into(), hint: "Italie".into(), lat: 41.9, lon: 12.5, located: false };
        let l = all(&v);
        assert!(["protezionecivile.it", "bkg.bund.de", "govdata.de", "geodatenzentrum.de"].iter().all(|n| l.iter().any(|u| u.contains(n))), "{l:?}");
    }
}
