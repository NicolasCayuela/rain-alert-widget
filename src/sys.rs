//! What touches Windows: clock, settings, notifications, startup, position.
use crate::engine::Place;
use crate::i18n;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Time::*;

const ID: PCWSTR = w!("AlertePluie.Widget");
const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("AlertePluie");
pub const MAX_PLACES: usize = 8;

/// How far the simulation has moved the clock.
static WARP: AtomicI64 = AtomicI64::new(0);
pub fn warp(seconds: i64) {
    WARP.fetch_add(seconds, Ordering::Relaxed);
}
/// What notifications do: show, show as a simulation, or only go to the log.
static MODE: AtomicU8 = AtomicU8::new(0);
pub fn simulate(silent: bool) {
    MODE.store(1 + silent as u8, Ordering::Relaxed);
}

/// How far the clock of this PC is behind, once a server has told. Rain is announced by the minute.
static BEHIND: AtomicI64 = AtomicI64::new(0);
pub fn told_time(t: i64) {
    let d = t - real_now();
    let d = if d.abs() < 120 { 0 } else { d };
    if (BEHIND.swap(d, Ordering::Relaxed) - d).abs() > 60 {
        log(&format!("the clock of this PC is {} s behind", d));
    }
}
/// The clock has been set: believe it until told otherwise.
pub fn trust_clock() {
    BEHIND.store(0, Ordering::Relaxed);
}

pub fn unix_now() -> i64 {
    real_now() + BEHIND.load(Ordering::Relaxed) + WARP.load(Ordering::Relaxed)
}
fn real_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
/// Milliseconds until just after the minute turns.
pub fn to_next_minute() -> u32 {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    60_100 - (ms % 60_000) as u32
}
pub fn local(t: i64) -> SYSTEMTIME {
    unsafe {
        let n = ((t.max(0) + 11_644_473_600) * 10_000_000) as u64;
        let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        let _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: n as u32, dwHighDateTime: (n >> 32) as u32 }, &mut u);
        let _ = SystemTimeToTzSpecificLocalTime(None, &u, &mut l);
        l
    }
}
/// Days since 1970 and back, for the calendar everyone uses.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, doy) = (y.div_euclid(400), (153 * ((m + 9) % 12) + 2) / 5 + d - 1);
    let yoe = y.rem_euclid(400);
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}
/// "2026-12-26T20:35Z"
pub fn iso(t: i64) -> String {
    let z = t.div_euclid(86_400) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let s = t.rem_euclid(86_400);
    format!("{:04}-{m:02}-{d:02}T{:02}:{:02}Z", yoe + era * 400 + (m <= 2) as i64, s / 3600, s / 60 % 60)
}
/// The other way, for times given in UTC.
pub fn from_iso(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    s.ends_with("+00:00").then_some(())?;
    Some(days(n(0..4)?, n(5..7)?, n(8..10)?) * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60)
}
pub fn from_utc(d: &SYSTEMTIME) -> i64 {
    days(d.wYear as i64, d.wMonth as i64, d.wDay as i64) * 86_400 + d.wHour as i64 * 3600 + d.wMinute as i64 * 60 + d.wSecond as i64
}
/// "13:20", in the time zone of the computer.
pub fn clock(t: i64) -> String {
    let l = local(t);
    format!("{:02}:{:02}", l.wHour, l.wMinute)
}

pub fn folder() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())).unwrap_or_default()
}
pub fn log(s: &str) {
    use std::io::Write;
    let p = folder().join("widget.log");
    if p.metadata().is_ok_and(|m| m.len() > 200_000) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let l = local(real_now());
        // In one go, or lines from two threads get mixed.
        let _ = f.write_all(format!("{}-{:02}-{:02} {:02}:{:02}:{:02} {s}\n", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond).as_bytes());
    }
}

/// A file of ours: `None` when there is none, or nothing of use in it, in which case it is put aside.
/// An error when it cannot be read right now; it must not be written over then.
pub fn read_json(name: &str) -> std::result::Result<Option<Value>, String> {
    let p = folder().join(name);
    let mut tries = 0;
    let b = loop {
        match std::fs::read(&p) {
            Ok(b) => break b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            // Something else may hold it for a moment: a backup, an antivirus.
            Err(e) if tries == 10 => return Err(format!("{name}: {e}")),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    };
    let v = parse(&b);
    if v.is_none() {
        log(&format!("{name} is damaged, kept as {name}.bad"));
        let _ = std::fs::rename(&p, folder().join(format!("{name}.bad")));
    }
    Ok(v)
}
/// Really on the disk when this returns.
pub fn write_safely(p: &std::path::Path, b: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(p)?;
    f.write_all(b)?;
    f.sync_all()
}
/// Editors add a mark in front, and a power cut zeros at the end.
fn parse(b: &[u8]) -> Option<Value> {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    let b = &b[..b.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1)];
    serde_json::from_slice(b).ok().filter(Value::is_object)
}
/// The settings could not be read, so what is on the disk is better than what we have.
static HANDS_OFF: AtomicBool = AtomicBool::new(false);

/// A daily departure, in minutes since midnight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trip {
    pub on: bool,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Never empty; `active` is always one of them.
    pub places: Vec<Place>,
    pub active: usize,
    pub window: Option<(i32, i32)>,
    pub zoom: u8,
    pub alerts: bool,
    /// 2 light, 3 moderate, 4 heavy.
    pub min_level: u8,
    /// Tell of clouds that may bring rain, before that is certain.
    pub approach: bool,
    pub lead: i64,
    pub quiet_nights: bool,
    pub warnings: bool,
    pub snow_hail: bool,
    /// Tell when the rain is about to stop.
    pub ending: bool,
    /// On a rainy day, only tell what changes.
    pub rainy: bool,
    /// Lie on the desktop; if not, only come out when the icon by the clock is clicked.
    pub desktop: bool,
    /// 0 as Windows, 1 light, 2 dark.
    pub theme: u8,
    /// Home and work. Without them a trip stays at the selected place.
    pub ends: [Option<Place>; 2],
    /// To work, home again, and out for lunch.
    pub trips: [Trip; 3],
    pub trip_minutes: i64,
    pub weekends: bool,
    /// Look for new versions once a day.
    pub updates: bool,
    pub sound: bool,
    pub compact: bool,
    pub english: bool,
}

fn read_place(v: &Value) -> Option<Place> {
    let p = Place { name: v["name"].as_str()?.into(), hint: v["hint"].as_str().unwrap_or("").into(), lat: v["lat"].as_f64()?, lon: v["lon"].as_f64()?, located: v["located"].as_bool().unwrap_or(false) };
    (p.lat.abs() <= 85.0 && p.lon.abs() <= 180.0).then_some(p)
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let yes = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
        let mut places: Vec<Place> = v["places"].as_array().into_iter().flatten().filter_map(read_place).take(MAX_PLACES).collect();
        if places.is_empty() {
            places.push(Place { name: "Paris".into(), hint: "75000".into(), lat: 48.8534, lon: 2.3488, located: false });
        }
        // By what it is, for one before it may have been dropped.
        let active = v["places"].get(v["active"].as_u64().unwrap_or(0) as usize).and_then(read_place).and_then(|p| places.iter().position(|q| *q == p));
        Settings {
            active: active.unwrap_or(0),
            places,
            window: (|| Some((v["x"].as_i64()? as i32, v["y"].as_i64()? as i32)))(),
            zoom: v["zoom"].as_u64().map_or(9, |z| z.clamp(5, 10) as u8),
            alerts: yes("alerts", true),
            approach: yes("approach", true),
            min_level: v["min_level"].as_u64().map_or(2, |f| f.clamp(2, 4) as u8),
            lead: v["lead"].as_i64().map_or(15, |r| r.clamp(5, 30)),
            quiet_nights: yes("quiet_nights", false),
            warnings: yes("warnings", true),
            snow_hail: yes("snow_hail", true),
            ending: yes("ending", true),
            rainy: yes("rainy", true),
            desktop: yes("desktop", true),
            theme: v["theme"].as_u64().map_or(0, |t| t.min(2) as u8),
            ends: ["home", "work"].map(|k| read_place(&v[k])),
            trips: [0, 1, 2].map(|i| {
                let t = &v["trips"][i];
                Trip { on: t["on"].as_bool().unwrap_or(false), at: t["at"].as_i64().filter(|a| (0..1440).contains(a)).unwrap_or([480, 1080, 720][i]) }
            }),
            trip_minutes: v["trip_minutes"].as_i64().map_or(20, |m| m.clamp(5, 30)),
            weekends: yes("weekends", false),
            updates: yes("updates", true),
            sound: yes("sound", true),
            compact: yes("compact", false),
            english: yes("english", true),
        }
    }
    fn to_json(&self) -> Value {
        let place = |p: &Place| json!({"name": p.name, "hint": p.hint, "lat": p.lat, "lon": p.lon, "located": p.located});
        let places: Vec<Value> = self.places.iter().map(place).collect();
        let trips = self.trips.map(|t| json!({"on": t.on, "at": t.at}));
        let mut v = json!({
            "places": places, "active": self.active, "zoom": self.zoom, "alerts": self.alerts, "approach": self.approach, "min_level": self.min_level, "lead": self.lead,
            "quiet_nights": self.quiet_nights, "warnings": self.warnings, "snow_hail": self.snow_hail, "sound": self.sound, "ending": self.ending, "rainy": self.rainy, "desktop": self.desktop, "theme": self.theme,
            "home": self.ends[0].as_ref().map(place), "work": self.ends[1].as_ref().map(place), "trips": trips, "trip_minutes": self.trip_minutes, "weekends": self.weekends, "updates": self.updates, "compact": self.compact, "english": self.english,
        });
        if let Some((x, y)) = self.window {
            v["x"] = x.into();
            v["y"] = y.into();
        }
        v
    }
    pub fn load() -> Settings {
        let (p, bak) = (folder().join("settings.json"), folder().join("settings.bak"));
        let v = match read_json("settings.json") {
            Ok(Some(v)) => {
                let l = v["places"].as_array().map_or(0, Vec::len);
                if v["places"].as_array().into_iter().flatten().filter_map(read_place).count() < l || (l == 0 && !v["places"].is_null()) {
                    log("settings.json holds places that make no sense, kept as settings.json.bad");
                    let _ = std::fs::copy(&p, folder().join("settings.json.bad"));
                } else {
                    // What to go back to, should this one get damaged.
                    let _ = std::fs::copy(&p, &bak);
                }
                Some(v)
            }
            Ok(None) => std::fs::read(&bak).ok().and_then(|b| parse(&b)),
            Err(e) => {
                log(&format!("{e}: nothing will be saved this time"));
                HANDS_OFF.store(true, Ordering::Relaxed);
                std::fs::read(&bak).ok().and_then(|b| parse(&b))
            }
        };
        // The first version kept its window position elsewhere.
        let first = || read_json("reglages.json").ok()?.map(|o| json!({"x": o["x"], "y": o["y"], "zoom": o["zoom"]}));
        Settings::from_json(&v.or_else(first).unwrap_or_default())
    }
    pub fn save(&self) {
        if HANDS_OFF.load(Ordering::Relaxed) {
            return;
        }
        // Written aside first: a power cut must not leave half a file.
        let (p, tmp) = (folder().join("settings.json"), folder().join("settings.tmp"));
        let r = serde_json::to_vec_pretty(&self.to_json()).map_err(|e| e.to_string()).and_then(|b| write_safely(&tmp, &b).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| e.to_string()));
        if let Err(e) = r {
            log(&format!("settings not saved: {e}"));
        }
    }
    pub fn place(&self) -> &Place {
        &self.places[self.active]
    }
    /// Select a place, adding it if it is new. False when there is no room left for it.
    pub fn select(&mut self, p: Place) -> bool {
        if let Some(i) = self.places.iter().position(|q| q.same(&p) || (q.located && p.located)) {
            if p.located {
                self.places[i] = p;
            }
            self.active = i;
            return true;
        }
        if self.places.len() >= MAX_PLACES {
            return false;
        }
        self.places.push(p);
        self.active = self.places.len() - 1;
        true
    }
    /// Forget a place. True when it was the selected one. The last one stays.
    pub fn forget(&mut self, i: usize) -> bool {
        if self.places.len() < 2 || i >= self.places.len() {
            return false;
        }
        self.places.remove(i);
        let was = i == self.active;
        if i < self.active || self.active == self.places.len() {
            self.active -= 1;
        }
        was
    }
}

fn set_text(key: PCWSTR, name: PCWSTR, val: &str) -> Result<()> {
    let v: Vec<u16> = val.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr() as _), v.len() as u32 * 2).ok() }
}
/// The buttons of a notification are links, which work wherever it is shown from.
pub const LINK: &str = "rain-widget:";
/// Windows only shows notifications of programs it knows by name.
pub fn register() {
    let _ = set_text(w!("Software\\Classes\\rain-widget"), PCWSTR::null(), "URL:Rain widget");
    let _ = set_text(w!("Software\\Classes\\rain-widget"), w!("URL Protocol"), "");
    let _ = set_text(w!("Software\\Classes\\rain-widget\\shell\\open\\command"), PCWSTR::null(), &format!("\"{}\" \"%1\"", std::env::current_exe().unwrap_or_default().display()));
    let _ = set_text(w!("Software\\Classes\\AppUserModelId\\AlertePluie.Widget"), w!("DisplayName"), i18n::app());
    let _ = set_text(w!("Software\\Classes\\AppUserModelId\\AlertePluie.Widget"), w!("IconUri"), &crate::icons::Logo::App.file().to_string_lossy());
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(ID);
    }
}
pub fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}
pub fn toggle_startup() {
    let r = if starts_with_windows() {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME).ok() }
    } else {
        set_text(RUN, RUN_NAME, &format!("\"{}\"", std::env::current_exe().unwrap_or_default().display()))
    };
    if let Err(e) = r {
        log(&format!("startup: {e}"));
    }
}
fn number(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(root, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).ok().ok()? };
    Some(v)
}
/// Whether programs are to be light, as set in Windows.
pub fn light() -> bool {
    number(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) != Some(0)
}
/// Whether glass can be see-through: Windows 11, with its transparency effects on.
pub fn transparency() -> bool {
    let on = number(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("EnableTransparency")) != Some(0);
    let mut v = windows::Win32::System::SystemInformation::OSVERSIONINFOW { dwOSVersionInfoSize: 276, ..Default::default() };
    // The usual call lies to programs; this one does not.
    let real = unsafe {
        let f = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("ntdll.dll")).ok().and_then(|m| windows::Win32::System::LibraryLoader::GetProcAddress(m, s!("RtlGetVersion")));
        f.map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, extern "system" fn(*mut windows::Win32::System::SystemInformation::OSVERSIONINFOW) -> i32>(f)(&mut v))
    };
    on && real == Some(0) && v.dwBuildNumber >= 22_000
}
/// Give back the memory a round of downloads and painting leaves behind, until the next one.
pub fn rest() {
    unsafe {
        if let Ok(h) = windows::Win32::System::Memory::GetProcessHeap() {
            windows::Win32::System::Memory::HeapCompact(h, Default::default());
        }
        let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(windows::Win32::System::Threading::GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}
pub fn open(url: &str) {
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
/// `logo` goes next to the text, `banner` above it.
pub fn notify(title: &str, body: &str, logo: crate::icons::Logo, banner: Option<PathBuf>, sound: bool) {
    let mode = MODE.load(Ordering::Relaxed);
    let title = &if mode > 0 { format!("[{}] {title}", i18n::simulation()) } else { title.to_string() };
    if mode == 2 {
        return log(&format!("{} {logo:?}: {title} | {}", clock(unix_now()), body.replace('\n', " / ")));
    }
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::*;
    let picture = |f: PathBuf, place: &str| if f.exists() { format!("<image placement=\"{place}\" src=\"{}\"/>", escape(&f.to_string_lossy())) } else { String::new() };
    let pictures = picture(logo.file(), "appLogoOverride") + &banner.map_or(String::new(), |b| picture(b, "hero"));
    let button = |text: &str, what: &str| format!("<action content=\"{}\" activationType=\"protocol\" arguments=\"{LINK}{what}\"/>", escape(text));
    // The noise of the rain is played here: Windows only takes its own sounds from a program like this one.
    let rain = if sound { crate::sound::wav(logo) } else { None };
    let audio = if sound && rain.is_none() { "" } else { "<audio silent=\"true\"/>" };
    let xml = HSTRING::from(format!("<toast activationType=\"protocol\" launch=\"{LINK}show\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>{pictures}</binding></visual><actions>{}{}</actions>{audio}</toast>", escape(title), escape(body), button(i18n::see_radar(), "show"), button(i18n::mute(), "mute")));
    let show = move || -> Result<()> {
        let x = XmlDocument::new()?;
        x.LoadXml(&xml)?;
        ToastNotificationManager::CreateToastNotifierWithId(&unsafe { ID.to_hstring() })?.Show(&ToastNotification::CreateToastNotification(&x)?)
    };
    let what = format!("{title} | {body}");
    // On a thread, since Windows turns notifications down for a moment now and then, such as right
    // after the program has registered. An alert is worth more than one try.
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
        for wait in [2, 5, 15, 0] {
            match show() {
                Ok(()) => {
                    log(&format!("notified: {what}"));
                    if let Some(r) = rain {
                        crate::sound::play(&r);
                    }
                    return;
                }
                Err(e) => log(&format!("notification refused: {e}")),
            }
            std::thread::sleep(std::time::Duration::from_secs(wait));
        }
    });
}

/// Where Windows thinks we are. Blocks, so never call it from the interface.
pub fn locate() -> std::result::Result<(f64, f64), &'static str> {
    use windows::Devices::Geolocation::*;
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let failed = |e: Error| {
        log(&format!("position: {e}"));
        i18n::location_failed()
    };
    if Geolocator::RequestAccessAsync().and_then(|a| a.join()).map_err(failed)? != GeolocationAccessStatus::Allowed {
        // Asked for by a click, so take them to the switch.
        open("ms-settings:privacy-location");
        return Err(i18n::location_off());
    }
    let p = Geolocator::new().and_then(|g| g.GetGeopositionAsync()?.join()).and_then(|p| p.Coordinate()?.Point()?.Position()).map_err(failed)?;
    Ok((p.Latitude, p.Longitude))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn place(name: &str, lat: f64, located: bool) -> Place {
        Place { name: name.into(), hint: String::new(), lat, lon: 1.0, located }
    }
    #[test]
    fn settings_survive_anything() {
        for s in ["null", "[]", "{\"places\":[{}],\"active\":9,\"zoom\":99,\"lead\":-4}", "{\"places\":[{\"name\":\"X\",\"lat\":999,\"lon\":0}]}"] {
            let s = Settings::from_json(&serde_json::from_str(s).unwrap());
            assert_eq!(s.place().name, "Paris");
            assert!((5..=10).contains(&s.zoom) && (5..=30).contains(&s.lead));
        }
        let mut s = Settings::from_json(&Value::Null);
        s.select(place("A", 40.0, false));
        s.window = Some((-5, 7));
        assert!(s.english);
        s.english = false;
        s.ends[1] = Some(place("W", 42.0, false));
        s.trips[0] = Trip { on: true, at: 495 };
        s.trips[2] = Trip { on: true, at: 735 };
        s.weekends = true;
        assert_eq!(Settings::from_json(&s.to_json()), s);
    }
    #[test]
    fn choosing_places() {
        let mut s = Settings::from_json(&Value::Null);
        s.select(place("A", 40.0, false));
        s.select(place("B", 41.0, false));
        assert_eq!((s.places.len(), s.place().name.as_str()), (3, "B"));
        s.select(place("A again", 40.001, false));
        assert_eq!((s.places.len(), s.place().name.as_str()), (3, "A"));
        assert!(!s.forget(0));
        assert_eq!(s.place().name, "A");
        assert!(s.forget(0));
        assert_eq!(s.place().name, "B");
        assert!(!s.forget(0) && s.places.len() == 1);
        // There is only one "my position".
        s.select(place("P", 45.0, true));
        s.select(place("Q", 46.0, true));
        assert_eq!((s.places.len(), s.place().name.as_str()), (2, "Q"));
        // Full: nothing is thrown out to make room, and those already there can still be selected.
        let took = (0..20).filter(|i| s.select(place("n", 10.0 + *i as f64, false))).count();
        assert!(took == 6 && s.places.len() == MAX_PLACES && s.place().lat == 15.0 && s.places[0].name == "B");
        assert!(s.select(place("B", 41.0, false)) && s.active == 0 && s.select(place("R", 47.0, true)));
    }
    #[test]
    fn damaged_settings() {
        assert_eq!(parse(b"\xef\xbb\xbf{\"a\": 1}\0\0"), Some(json!({"a": 1})));
        assert!([&b""[..], b"\0\0", b"[]", b"{\"a\": NaN}", b"{\"a\": 1"].iter().all(|b| parse(b).is_none()));
        // The selected place stays the same one when another makes no sense.
        let p = |n: &str, lat: f64| json!({"name": n, "lat": lat, "lon": 5.0});
        let s = Settings::from_json(&json!({"places": [p("bad", 95.0), p("Rome", 41.9), p("Dublin", 53.3)], "active": 1}));
        assert_eq!((s.places.len(), s.place().name.as_str()), (2, "Rome"));
        assert_eq!(Settings::from_json(&json!({"places": {"a": 1}, "active": 7})).place().name, "Paris");
    }
    #[test]
    fn clock_and_escape() {
        assert_eq!(clock(1_798_284_000).len(), 5);
        assert_eq!(clock(-5).len(), 5);
        assert_eq!(escape("a<b>&c"), "a&lt;b&gt;&amp;c");
    }
}
