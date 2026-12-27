//! The noise of an alert: rain on a roof, made by calculation, denser and louder as it gets stronger.
use crate::icons::Logo;
use windows::core::{s, w, PCWSTR};

const RATE: usize = 22_050;
const SECONDS: f32 = 2.6;

/// How a kind of weather sounds.
struct Noise {
    /// The steady part, and how dull it is: 0 sharp, near 1 muffled.
    hiss: f32,
    dull: f32,
    /// Drops a second, how loud, and the pitches they take.
    drops: f32,
    hit: f32,
    pitch: (f32, f32),
    /// The loudest it gets.
    peak: f32,
}

fn noise(l: Logo) -> Option<Noise> {
    let n = |hiss, dull, drops, hit, pitch, peak| Some(Noise { hiss, dull, drops, hit, pitch, peak });
    match l {
        Logo::Maybe(f, k) => noise(Logo::falling(f, k)),
        Logo::Rain(..=2) | Logo::Sleet => n(0.045, 0.55, 14.0, 0.40, (900.0, 2200.0), 0.35),
        Logo::Rain(3) => n(0.11, 0.50, 45.0, 0.40, (700.0, 2400.0), 0.5),
        Logo::Rain(_) => n(0.24, 0.45, 130.0, 0.40, (450.0, 2600.0), 0.8),
        Logo::Hail => n(0.07, 0.40, 38.0, 0.70, (2600.0, 5200.0), 0.6),
        Logo::Snow => n(0.10, 0.85, 0.0, 0.0, (0.0, 0.0), 0.25),
        Logo::App | Logo::Calm | Logo::Warning(_) => None,
    }
}

fn samples(n: &Noise) -> Vec<f32> {
    let len = (RATE as f32 * SECONDS) as usize;
    let mut seed = 0x2545_f491u32;
    let mut dice = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    // The hiss: noise with its top cut twice, less its lowest part, so that small speakers do not rumble.
    let (mut a, mut b, mut low) = (0.0, 0.0, 0.0);
    let mut v: Vec<f32> = (0..len).map(|_| {
        a += (dice() * 2.0 - 1.0 - a) * (1.0 - n.dull);
        b += (a - b) * (1.0 - n.dull);
        low += (b - low) * 0.08;
        b - low
    }).collect();
    let mean = (v.iter().map(|x| x * x).sum::<f32>() / len as f32).sqrt().max(1e-6);
    v.iter_mut().for_each(|x| *x *= n.hiss / mean);
    // Each drop is a short ring that rises a little as its bubble closes.
    for _ in 0..(n.drops * SECONDS) as usize {
        let (at, size) = ((dice() * len as f32) as usize, dice());
        let f = n.pitch.0 + (n.pitch.1 - n.pitch.0) * (1.0 - size);
        let (loud, last) = (n.hit * (0.25 + 0.75 * size * size), 0.004 + 0.012 * size);
        for (i, o) in v[at..].iter_mut().take((last * 6.0 * RATE as f32) as usize).enumerate() {
            let t = i as f32 / RATE as f32;
            *o += loud * (1.0 - (-t / 0.0006).exp()) * (-t / last).exp() * (std::f32::consts::TAU * f * t * (1.0 + 6.0 * t)).sin();
        }
    }
    let most = v.iter().fold(0.0f32, |m, x| m.max(x.abs())).max(1e-6);
    for (i, x) in v.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        *x *= n.peak / most * (t / 0.25).min(1.0) * ((SECONDS - t) / 0.9).clamp(0.0, 1.0);
    }
    v
}

/// The whole sound as a WAV file, or `None` where the usual sound of Windows will do.
pub fn wav(l: Logo) -> Option<Vec<u8>> {
    let v = samples(&noise(l)?);
    let size = v.len() as u32 * 2;
    let mut o = Vec::with_capacity(44 + size as usize);
    o.extend(b"RIFF");
    o.extend((36 + size).to_le_bytes());
    o.extend(b"WAVEfmt ");
    o.extend(16u32.to_le_bytes());
    for x in [1u16, 1] {
        o.extend(x.to_le_bytes());
    }
    o.extend((RATE as u32).to_le_bytes());
    o.extend((RATE as u32 * 2).to_le_bytes());
    for x in [2u16, 16] {
        o.extend(x.to_le_bytes());
    }
    o.extend(b"data");
    o.extend(size.to_le_bytes());
    o.extend(v.iter().flat_map(|x| ((x * 32_767.0) as i16).to_le_bytes()));
    Some(o)
}

/// Whether Windows holds notifications back: a game or a talk on the whole screen, or "do not disturb".
fn hushed() -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP};
    type Query = unsafe extern "system" fn(*const u64, *const u8, *const u8, *mut u32, *mut u32, *mut u32) -> i32;
    unsafe {
        if SHQueryUserNotificationState().is_ok_and(|s| s != QUNS_ACCEPTS_NOTIFICATIONS && s != QUNS_APP) {
            return true;
        }
        // Windows has no documented way to ask for "do not disturb". Should this one go, the sound just plays.
        let Some(f) = GetModuleHandleW(w!("ntdll.dll")).ok().and_then(|m| GetProcAddress(m, s!("NtQueryWnfStateData"))) else { return false };
        let f: Query = std::mem::transmute(f);
        let (name, mut stamp, mut mode, mut size) = (0x0d83_063e_a3bf_1c75u64, 0u32, 0u32, 4u32);
        f(&name, std::ptr::null(), std::ptr::null(), &mut stamp, &mut mode, &mut size) >= 0 && size == 4 && mode != 0
    }
}

/// Plays it to the end, so never call it from the interface.
pub fn play(wav: &[u8]) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC, SND_SYSTEM};
    if !hushed() {
        unsafe {
            let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT | SND_SYSTEM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Form;
    #[test]
    fn stronger_rain_is_louder_and_unsure_rain_sounds_the_same() {
        let power = |l| {
            let v = samples(&noise(l).unwrap());
            assert!(v.iter().all(|x| x.is_finite() && x.abs() <= 0.95) && v[0] == 0.0 && v[v.len() - 1].abs() < 0.01);
            (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
        };
        let [a, b, c] = [2, 3, 4].map(|k| power(Logo::Rain(k)));
        assert!(a > 0.005 && b > 1.4 * a && c > 1.4 * b, "{a} {b} {c}");
        assert_eq!(wav(Logo::Maybe(Form::Rain, 4)), wav(Logo::Rain(4)));
        assert!(wav(Logo::Hail) != wav(Logo::Rain(4)) && wav(Logo::Calm).is_none() && wav(Logo::Warning(3)).is_none());
        let w = wav(Logo::Rain(2)).unwrap();
        assert_eq!((&w[..4], u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize), (&b"RIFF"[..], w.len() - 44));
        assert!((w.len() - 44).abs_diff((RATE as f32 * SECONDS) as usize * 2) <= 2);
    }
}
