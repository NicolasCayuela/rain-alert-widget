//! The logos, drawn by hand: one per kind of weather, for the notifications and the tray.
use crate::engine::{level_at, Form, State};
use crate::i18n as say;
use crate::sys::{clock, folder, log};
use smooth_compose::{Align, Gfx, Painter, TextStyle};
use smooth_shapes::color::{rgb, Color};
use smooth_shapes::{rect, Rect};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Logo {
    App,
    /// Nothing to report.
    Calm,
    Rain(u8),
    Sleet,
    Snow,
    Hail,
    Warning(u8),
    /// The same, with a question mark: not sure yet.
    Maybe(Form, u8),
}
pub const ALL: [Logo; 17] = [Logo::App, Logo::Calm, Logo::Rain(2), Logo::Rain(3), Logo::Rain(4), Logo::Sleet, Logo::Snow, Logo::Hail, Logo::Warning(2), Logo::Warning(3), Logo::Warning(4),
    Logo::Maybe(Form::Rain, 2), Logo::Maybe(Form::Rain, 3), Logo::Maybe(Form::Rain, 4), Logo::Maybe(Form::Sleet, 2), Logo::Maybe(Form::Snow, 2), Logo::Maybe(Form::Hail, 2)];

impl Logo {
    pub fn of(s: &State) -> Logo {
        if s.raining() { Logo::falling(s.form, s.level) } else { Logo::Calm }
    }
    pub fn falling(f: Form, level: u8) -> Logo {
        match f {
            Form::Rain => Logo::Rain(level.clamp(2, 4)),
            Form::Sleet => Logo::Sleet,
            Form::Snow => Logo::Snow,
            Form::Hail => Logo::Hail,
        }
    }
    pub fn maybe(f: Form, level: u8) -> Logo {
        Logo::Maybe(f, if f == Form::Rain { level.clamp(2, 4) } else { 2 })
    }
    pub fn name(self) -> String {
        if let Logo::Maybe(f, l) = self {
            return format!("maybe-{}", Logo::falling(f, l).name());
        }
        format!("{self:?}").to_lowercase().replace('(', "-").replace(')', "")
    }
    pub fn file(self) -> PathBuf {
        folder().join("icons").join(self.name() + ".png")
    }
    /// Top and bottom of the tile.
    fn colors(self) -> (Color, Color) {
        let (a, b) = match self {
            Logo::Maybe(f, l) => return Logo::falling(f, l).colors(),
            Logo::App => (0x5ecbff, 0x1a7fe0),
            // Rain is always blue: the deeper, the stronger.
            Logo::Rain(..=2) => (0x8adcff, 0x3aa3ee),
            Logo::Calm => (0x5b6b7c, 0x37434f),
            Logo::Rain(3) => (0x4db4ff, 0x1668d6),
            Logo::Rain(_) => (0x2f7bf0, 0x0f2f94),
            Logo::Sleet => (0x86c5ea, 0x4a6fc0),
            Logo::Snow => (0xaee0ff, 0x5a9be6),
            Logo::Hail => (0xb196ff, 0x5a3bd0),
            Logo::Warning(..=2) => (0xffdf4d, 0xe3a90c),
            Logo::Warning(3) => (0xffa04a, 0xe0600f),
            Logo::Warning(_) => (0xff5a5a, 0xb0122e),
        };
        (rgb(a), rgb(b))
    }
}

/// A drop, `s` from its middle to its tip.
fn drop(p: &Painter, x: f32, y: f32, s: f32, c: Color) {
    let mut v = vec![(x, y - s)];
    v.extend((0..=24).map(|i| {
        let a = (-28.0 + 236.0 * i as f32 / 24.0f32).to_radians();
        (x + 0.62 * s * a.cos(), y + (0.32 + 0.62 * a.sin()) * s)
    }));
    p.polygon(&v, c);
}
fn segment(p: &Painter, a: (f32, f32), b: (f32, f32), w: f32, c: Color) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy).max(0.01);
    let (nx, ny) = (-dy / l * w / 2.0, dx / l * w / 2.0);
    p.polygon(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)], c);
    p.circle(a.0, a.1, w / 2.0, c);
    p.circle(b.0, b.1, w / 2.0, c);
}
fn flake(p: &Painter, x: f32, y: f32, s: f32, c: Color) {
    for i in 0..6 {
        let at = |r: f32, turn: f32| {
            let a = (i as f32 * 60.0 - 90.0 + turn).to_radians();
            (x + r * s * a.cos(), y + r * s * a.sin())
        };
        segment(p, (x, y), at(1.0, 0.0), s * 0.17, c);
        segment(p, at(0.55, 0.0), at(0.88, 24.0), s * 0.14, c);
        segment(p, at(0.55, 0.0), at(0.88, -24.0), s * 0.14, c);
    }
}

pub fn draw(p: &Painter, r: Rect, logo: Logo) {
    let u = r.w;
    let (a, b) = logo.colors();
    if let Logo::Maybe(f, l) = logo {
        draw(p, r, Logo::falling(f, l));
        let (x, y, s) = (r.x + 0.75 * u, r.y + 0.75 * u, 0.21 * u);
        p.circle(x, y, s + 0.035 * u, b);
        p.circle(x, y, s, Color::WHITE);
        let t = TextStyle { size: 0.34 * u, weight: 800, align: Align::Center, color: b.mix(Color::BLACK, 0.35), wrap: false };
        return p.text("?", rect(x - s, y - s, 2.0 * s, 2.0 * s), t);
    }
    p.fill_gradient(r, u * 0.24, &[(0.0, a), (1.0, b)], false);
    let at = |x: f32, y: f32| (r.x + x * u, r.y + y * u);
    let one = |x: f32, y: f32, s: f32, c: Color| drop(p, at(x, y).0, at(x, y).1, s * u, c);
    let (w, soft) = (Color::WHITE, Color::WHITE.alpha(0.82));
    match logo {
        Logo::Calm => one(0.5, 0.52, 0.30, w.alpha(0.55)),
        Logo::App | Logo::Rain(..=2) => one(0.5, 0.52, 0.32, w),
        Logo::Rain(3) => {
            one(0.35, 0.42, 0.24, w);
            one(0.65, 0.62, 0.24, soft);
        }
        Logo::Rain(_) => {
            one(0.5, 0.34, 0.21, w);
            one(0.28, 0.62, 0.21, soft);
            one(0.72, 0.62, 0.21, soft);
        }
        Logo::Snow => flake(p, at(0.5, 0.5).0, at(0.5, 0.5).1, 0.32 * u, w),
        Logo::Sleet => {
            one(0.32, 0.42, 0.22, w);
            flake(p, at(0.65, 0.62).0, at(0.65, 0.62).1, 0.21 * u, w);
        }
        Logo::Hail => {
            for (x, y, s) in [(0.34, 0.34, 0.13), (0.66, 0.40, 0.10), (0.42, 0.68, 0.11), (0.70, 0.70, 0.13)] {
                p.circle(at(x, y).0, at(x, y).1, s * u, w);
                p.circle(at(x, y).0 + 0.02 * u, at(x, y).1 + 0.025 * u, s * u * 0.72, b.mix(w, 0.72));
            }
        }
        Logo::Maybe(..) => {}
        Logo::Warning(_) => {
            let tip = [at(0.5, 0.2), at(0.82, 0.77), at(0.18, 0.77)];
            p.polygon(&tip, w);
            for i in 0..3 {
                segment(p, tip[i], tip[(i + 1) % 3], 0.07 * u, w);
            }
            segment(p, at(0.5, 0.41), at(0.5, 0.57), 0.075 * u, b);
            p.circle(at(0.5, 0.69).0, at(0.5, 0.69).1, 0.045 * u, b);
        }
    }
}

/// From premultiplied BGRA to what files and icons want.
fn straight(px: &mut [u8], swap: bool) {
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            p[..3].iter_mut().for_each(|c| *c = (*c as u32 * 255 / a).min(255) as u8);
        }
        if swap {
            p.swap(0, 2);
        }
    }
}
pub fn write_png(path: &std::path::Path, w: u32, h: u32, mut px: Vec<u8>) -> Result<(), String> {
    straight(&mut px, true);
    let mut e = png::Encoder::new(std::fs::File::create(path).map_err(|e| e.to_string())?, w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header().and_then(|mut w| w.write_image_data(&px)).map_err(|e| e.to_string())
}

/// Notifications want their pictures as files. Made once, next to the program.
pub fn prepare(gfx: &Gfx) {
    let dir = folder().join("icons");
    let _ = std::fs::create_dir_all(&dir);
    // Pictures of alerts long gone.
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if f.file_name().to_string_lossy().starts_with("alert-") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    for l in ALL.into_iter().filter(|l| !l.file().exists()) {
        let r = gfx.offscreen(192, 192, 1.0, |p| draw(p, p.area(), l)).map_err(|e| e.to_string()).and_then(|px| write_png(&l.file(), 192, 192, px));
        if let Err(e) = r {
            log(&format!("icon: {e}"));
        }
    }
}

/// The wide picture of an alert: the hour to come at a glance, in a deeper blue as it gets stronger.
pub fn banner(gfx: &Gfx, logo: Logo, slots: &[(i64, u8)], now: i64) -> Option<PathBuf> {
    let (w, h, k) = (364.0, 116.0, 2.0);
    let (_, deep) = logo.colors();
    let bar = |n: u8| match n { 4.. => rgb(0x2f74f5), 3 => rgb(0x45a6ff), _ => rgb(0x8adcff) };
    let px = gfx.offscreen((w * k) as u32, (h * k) as u32, k, |p| {
        p.fill_gradient(p.area(), 0.0, &[(0.0, rgb(0x10161d)), (1.0, rgb(0x10161d).mix(deep, 0.55))], true);
        draw(p, rect(16.0, 22.0, 72.0, 72.0), logo);
        let (x0, base, step) = (110.0, 76.0, (w - 110.0 - 16.0) / 12.0);
        for i in 0..12 {
            let n = level_at(slots, now + i * 300 + 150).unwrap_or(0);
            let (h, c) = if n < 2 { (4.0, Color::WHITE.alpha(0.18)) } else { ([18.0, 34.0, 52.0][n.min(4) as usize - 2], bar(n)) };
            p.fill(rect(x0 + step * i as f32 + 1.5, base - h, step - 3.0, h), 3.0, c);
        }
        let s = TextStyle { size: 11.0, weight: 500, align: Align::Left, color: Color::WHITE.alpha(0.75), wrap: false };
        p.text(say::now(), rect(x0 + 1.5, 82.0, 80.0, 16.0), s);
        p.text(&clock(now + 1800), rect(x0 + step * 6.0 - 40.0, 82.0, 80.0, 16.0), TextStyle { align: Align::Center, ..s });
        p.text(&clock(now + 3600), rect(w - 96.0, 82.0, 80.0, 16.0), TextStyle { align: Align::Right, ..s });
    }).ok()?;
    // A name of its own: Windows remembers pictures by name.
    let f = folder().join("icons").join(format!("alert-{now}.png"));
    write_png(&f, (w * k) as u32, (h * k) as u32, px).map(|_| f).map_err(|e| log(&format!("banner: {e}"))).ok()
}

/// The same logo as an icon for the tray. The caller destroys it.
pub fn tray(gfx: &Gfx, logo: Logo) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    let n = 32;
    let mut px = gfx.offscreen(n, n, 1.0, |p| draw(p, p.area(), logo)).ok()?;
    straight(&mut px, false);
    unsafe {
        let color = CreateBitmap(n as i32, n as i32, 1, 32, Some(px.as_ptr() as _));
        let mask = CreateBitmap(n as i32, n as i32, 1, 1, Some([0u8; 128].as_ptr() as _));
        let i = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() }).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        i
    }
}
