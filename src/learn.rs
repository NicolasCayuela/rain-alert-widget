//! What the alerts got right and wrong here, learnt from the radar itself: every forecast of rain made while
//! it is dry is checked against the pictures that follow, whether or not it was worth a notification.
//! It never leaves the computer.
use crate::odds::{POSSIBLE, SURE};
use crate::sys::{folder, log};
use serde_json::{json, Value};

/// By how sure the rain was found, see `odds`: from these on.
const FROM: [f32; BINS] = [POSSIBLE, 0.85, 0.91, 0.95, SURE];
const BINS: usize = 5;
/// Measured on 853 days of France and Germany that the score was not made from, worth as much as this many
/// forecasts made here.
const KNOWN: f32 = 40.0;
const BEFORE: [f32; BINS] = [0.53, 0.81, 0.92, 0.96, 0.993];
/// The past fades: beyond that many forecasts in a bin, older ones count for less.
const MOST: f32 = 60.0;
/// A forecast is right when rain comes at most this much earlier or later.
const SLACK: i64 = 600;
/// Rain foreseen later than this is not learnt from.
const FAR: i64 = 1800;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Told {
    from: i64,
    bin: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Learn {
    /// Right ones, then all of them.
    bins: [[f32; 2]; BINS],
    open: Option<Told>,
    /// Up to where the pictures have been looked at.
    seen: i64,
}

fn bin(score: f32) -> Option<usize> {
    FROM.iter().rposition(|f| score >= *f)
}

impl Learn {
    /// The picture of `t`: `wet` says whether rain is there within a kilometre, `next` the rain foreseen
    /// after it, when and how sure. True when something was learnt.
    pub fn look(&mut self, t: i64, wet: bool, next: Option<(i64, f32)>) -> bool {
        if t <= self.seen {
            return false;
        }
        // After a gap nobody knows what fell in between.
        if t - self.seen > 2 * SLACK {
            self.open = None;
        }
        self.seen = t;
        let mut learnt = false;
        if let Some(o) = self.open {
            let right = wet && t >= o.from - SLACK;
            if right || wet || t > o.from + SLACK {
                // Rain far too early was not the one foreseen: that says nothing.
                if right || !wet {
                    let b = &mut self.bins[o.bin];
                    if b[1] >= MOST {
                        *b = b.map(|n| n * (1.0 - 1.0 / MOST));
                    }
                    b[0] += right as u8 as f32;
                    b[1] += 1.0;
                    learnt = true;
                }
                self.open = None;
            }
        }
        // One at a time: a shower that comes closer is one shower.
        if let (None, false, Some((from, score))) = (self.open, wet, next) {
            if from > t && from - t <= FAR {
                self.open = bin(score).map(|bin| Told { from, bin });
            }
        }
        learnt
    }
    /// How often a forecast this sure, or more, comes true here.
    fn right(&self, from: usize) -> f32 {
        let sum = |f: &dyn Fn(usize) -> f32| (from..BINS).map(f).sum::<f32>();
        sum(&|b| self.bins[b][0] + BEFORE[b] * KNOWN) / sum(&|b| self.bins[b][1] + KNOWN)
    }
    /// From how sure on the radar is believed on its own, and from how sure on with another to agree.
    pub fn bars(&self) -> (f32, f32) {
        // Never so high that a bad day silences the next one.
        (if self.right(BINS - 1) >= 0.98 { SURE } else { 0.985 }, if self.right(2) >= 0.94 { FROM[2] } else { FROM[3] })
    }
    /// How many forecasts it rests on.
    #[cfg(test)]
    pub fn count(&self) -> u32 {
        self.bins.iter().map(|b| b[1]).sum::<f32>().round() as u32
    }

    fn read(v: &Value) -> Learn {
        let mut l = Learn::default();
        // It was once kept by something else, and as a plain list.
        for (b, v) in l.bins.iter_mut().zip(v["odds"].as_array().into_iter().flatten()) {
            let n = |i: usize| v[i].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0).clamp(0.0, MOST as f64) as f32;
            *b = [n(0).min(n(1)), n(1)];
        }
        l
    }
    fn file() -> Result<Value, String> {
        Ok(crate::sys::read_json("learnt.json")?.unwrap_or_else(|| json!({})))
    }
    pub fn load(key: &str) -> Learn {
        Learn::read(&Learn::file().unwrap_or_default()[key])
    }
    pub fn save(&self, key: &str) {
        let mut all = match Learn::file() {
            Ok(v) => v,
            Err(e) => return log(&e),
        };
        all[key] = json!({ "odds": self.bins });
        let (p, tmp) = (folder().join("learnt.json"), folder().join("learnt.tmp"));
        if let Err(e) = std::fs::write(&tmp, all.to_string()).and_then(|_| std::fs::rename(&tmp, &p)) {
            log(&format!("learnt.json: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `n` forecasts of that likelihood, right or not.
    fn live(l: &mut Learn, n: usize, chance: f32, right: bool) {
        for _ in 0..n {
            let t = l.seen + 6000;
            l.look(t, false, Some((t + 900, chance)));
            for k in 1..=6 {
                l.look(t + k * 300, right && k == 3, None);
            }
        }
    }
    #[test]
    fn bars_move() {
        let mut l = Learn::default();
        assert_eq!((l.bars(), l.count()), ((SURE, 0.91), 0));
        // False ones raise the bar, right ones bring it down again, and never below what was measured.
        live(&mut l, 3, 0.98, false);
        assert_eq!((l.bars().0, l.count()), (0.985, 3));
        live(&mut l, 150, 0.98, true);
        assert_eq!(l.bars(), (SURE, 0.91));
        // Nothing holds: more is asked for, but never the impossible.
        for c in FROM {
            live(&mut l, 60, c, false);
        }
        assert_eq!(l.bars(), (0.985, 0.95));
        assert!(l.bins.iter().all(|b| b[1] <= MOST + 1.0), "{l:?}");
    }
    #[test]
    fn what_counts() {
        let mut l = Learn::default();
        let t = 1_800_000_000;
        // The same shower, foreseen again and again, counts once.
        for k in 0..4 {
            assert!(!l.look(t + k * 300, false, Some((t + 1500, 0.9))));
        }
        assert!(l.look(t + 1200, true, None) && l.count() == 1);
        // Already raining, too far, too doubtful, seen before, or a gap: nothing.
        let mut l = Learn::default();
        l.look(t, true, Some((t + 600, 0.9)));
        l.look(t + 300, false, Some((t + 3600, 0.9)));
        l.look(t + 600, false, Some((t + 1200, 0.4)));
        assert_eq!((l.open, l.look(t + 600, false, None)), (None, false));
        l.look(t + 900, false, Some((t + 1500, 0.9)));
        assert!(l.open.is_some() && !l.look(t + 9000, false, None) && l.open.is_none() && l.count() == 0);
        let l = Learn::read(&json!({"odds": [[3, 2], [1.5, 4], "x", [1e99, -1]]}));
        assert_eq!((l.bins[0], l.bins[1], l.bins[3]), ([2.0, 2.0], [1.5, 4.0], [0.0, 0.0]));
        assert_eq!(Learn::read(&json!([[3, 2], [1.5, 4]])).count(), 0);
    }
}
