//! How good the forecasts turn out to be, half an hour ahead, against what the radar then shows
//! over the place. Everything is counted in steps of ten minutes, the pace of the radar.
use crate::sys::{folder, log};
use serde_json::{json, Value};

pub const STEP: i64 = 600;
/// What the widget says, then Météo-France, the radar and the model on their own.
pub const SOURCES: usize = 4;
/// Fewer rainy steps than this say nothing yet: an hour of rain.
pub const ENOUGH: u32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    /// Steps with rain, and those that were foretold.
    pub seen: u32,
    pub hit: u32,
    /// Steps told to be rainy, and those that stayed dry.
    pub said: u32,
    pub wrong: u32,
}
impl Tally {
    /// Share of the rain that was foretold, in percent.
    pub fn caught(&self) -> Option<u32> {
        (self.seen >= ENOUGH).then(|| self.hit * 100 / self.seen)
    }
    /// Share of the warnings that were for nothing.
    pub fn false_alarms(&self) -> Option<u32> {
        (self.said >= ENOUGH).then(|| self.wrong * 100 / self.said)
    }
}

type Said = [Option<bool>; SOURCES];

#[derive(Clone, Debug, Default)]
pub struct Score {
    /// When counting began.
    pub since: i64,
    pub tally: [Tally; SOURCES],
    said: Vec<(i64, Said)>,
    saw: Vec<(i64, bool)>,
    /// Everything up to there has been counted.
    done: i64,
}

impl Score {
    pub fn new(since: i64) -> Score {
        Score { since, ..Default::default() }
    }
    /// The step a forecast made at `now` is about.
    pub fn ahead(now: i64) -> i64 {
        (now + 1800).div_euclid(STEP) * STEP
    }
    pub fn foretell(&mut self, t: i64, what: Said) {
        if self.said.last().is_none_or(|l| l.0 < t) {
            self.said.push((t, what));
        }
    }
    pub fn observe(&mut self, t: i64, wet: bool) {
        if self.saw.last().is_none_or(|l| l.0 < t) {
            self.saw.push((t, wet));
        }
    }
    /// Count what can be. Ten minutes early or late is still right. True when something changed.
    pub fn settle(&mut self) -> bool {
        let before = self.tally;
        let Some(last) = self.saw.last().map(|l| l.0) else { return false };
        for (t, what) in &self.said {
            // The picture after is needed too.
            if *t <= self.done || t + STEP > last {
                continue;
            }
            self.done = *t;
            let around = [t - STEP, *t, t + STEP];
            let saw = around.map(|a| self.saw.iter().find(|s| s.0 == a).map(|s| s.1));
            let [Some(a), Some(wet), Some(b)] = saw else { continue };
            for i in 0..SOURCES {
                // A forecast is missing when the computer slept, or nobody answered.
                let said = around.map(|a| self.said.iter().find(|s| s.0 == a).and_then(|s| s.1[i]));
                let (Some(now), false) = (what[i], said.contains(&None)) else { continue };
                let c = &mut self.tally[i];
                if wet {
                    c.seen += 1;
                    c.hit += said.contains(&Some(true)) as u32;
                }
                if now {
                    c.said += 1;
                    c.wrong += !(a || wet || b) as u32;
                }
            }
        }
        self.said.retain(|s| s.0 >= last - 2 * STEP);
        self.saw.retain(|s| s.0 >= last - 6 * STEP);
        self.tally != before
    }

    fn read(all: &Value, key: &str) -> Option<Score> {
        let v = &all[key];
        let mut s = Score { since: v["since"].as_i64()?, ..Default::default() };
        for (c, v) in s.tally.iter_mut().zip(v["tally"].as_array()?) {
            let n = |i: usize| v[i].as_u64().unwrap_or(0) as u32;
            *c = Tally { seen: n(0), hit: n(1).min(n(0)), said: n(2), wrong: n(3).min(n(2)) };
        }
        Some(s)
    }
    fn file() -> Result<Value, String> {
        Ok(crate::sys::read_json("score.json")?.unwrap_or_else(|| json!({})))
    }
    pub fn load(key: &str, now: i64) -> Score {
        Score::read(&Score::file().unwrap_or_default(), key).unwrap_or(Score::new(now))
    }
    pub fn save(&self, key: &str) {
        let mut all = match Score::file() {
            Ok(v) => v,
            Err(e) => return log(&e),
        };
        all[key] = json!({"since": self.since, "tally": self.tally.map(|c| [c.seen, c.hit, c.said, c.wrong])});
        let (p, tmp) = (folder().join("score.json"), folder().join("score.tmp"));
        if let Err(e) = std::fs::write(&tmp, all.to_string()).and_then(|_| std::fs::rename(&tmp, &p)) {
            log(&format!("score not saved: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Forecasts of one source and pictures, one letter for each step.
    fn play(said: &str, saw: &str) -> Tally {
        let mut s = Score::default();
        for (i, (a, b)) in said.chars().zip(saw.chars()).enumerate() {
            let t = (i as i64 + 1) * STEP;
            let a = match a { 'r' => Some(true), '.' => Some(false), _ => None };
            s.foretell(t, [a, None, None, None]);
            if b != '?' {
                s.observe(t, b == 'r');
            }
            s.settle();
        }
        assert_eq!(s.tally[1], Tally::default());
        s.tally[0]
    }
    #[test]
    fn counting() {
        let t = |seen, hit, said, wrong| Tally { seen, hit, said, wrong };
        assert_eq!(play("........", "........"), t(0, 0, 0, 0));
        assert_eq!(play("..rrr...", "..rrr..."), t(3, 3, 3, 0));
        // Ten minutes late is still right.
        assert_eq!(play("...rrr..", "..rrr..."), t(3, 3, 3, 0));
        assert_eq!(play("........", "..rrr..."), t(3, 0, 0, 0));
        assert_eq!(play("..rrr...", "........"), t(0, 0, 3, 3));
        // Nothing is made up where something is missing.
        assert_eq!(play("..rrr...", "..r?r..."), t(0, 0, 0, 0));
        assert_eq!(play("..r-r...", "..rrr..."), t(0, 0, 0, 0));
    }
    #[test]
    fn shares() {
        assert_eq!(Tally { seen: 5, hit: 5, said: 5, wrong: 0 }.caught(), None);
        let c = Tally { seen: 10, hit: 9, said: 12, wrong: 3 };
        assert_eq!((c.caught(), c.false_alarms()), (Some(90), Some(25)));
        assert_eq!(Score::ahead(1_000_000_000 * STEP + 601), 1_000_000_003 * STEP + STEP);
    }
    #[test]
    fn storage() {
        let v = json!({"a": {"since": 7, "tally": [[3, 9, 2, 1], "x"]}});
        let s = Score::read(&v, "a").unwrap();
        assert_eq!((s.since, s.tally[0], s.tally[1]), (7, Tally { seen: 3, hit: 3, said: 2, wrong: 1 }, Tally::default()));
        assert!(Score::read(&v, "b").is_none() && Score::read(&json!([]), "a").is_none());
    }
}
