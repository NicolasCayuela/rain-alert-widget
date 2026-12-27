//! What the forecast means, and when to warn about it.
const STALE: i64 = 30 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    /// Postcode, or whatever tells two places of the same name apart.
    pub hint: String,
    pub lat: f64,
    pub lon: f64,
    /// Found by Windows; the real name comes from the forecast.
    pub located: bool,
}
impl Place {
    pub fn same(&self, o: &Place) -> bool {
        (self.lat - o.lat).abs() < 0.002 && (self.lon - o.lon).abs() < 0.002
    }
    /// What is known of it is kept under this.
    pub fn key(&self) -> String {
        format!("{:.3},{:.3}", self.lat, self.lon)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Loading,
    Offline,
    /// The service has not published anything for a while.
    Stale,
    NoData,
    /// Neither the forecast nor the radar covers this place.
    Uncovered,
    Dry,
    Rain,
}

/// What falls from the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
/// From the least to the most worth telling.
pub enum Form {
    #[default]
    Rain,
    /// Snow according to one source, rain according to another.
    Sleet,
    Snow,
    Hail,
}
impl Form {
    pub fn special(self) -> bool {
        self != Form::Rain
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub kind: Kind,
    /// Minutes until the rain; 0 while it rains.
    pub minutes: i64,
    /// 2 light, 3 moderate, 4 heavy.
    pub level: u8,
    pub form: Form,
    pub from: i64,
    /// Rain: when it stops, if within the hour. Dry: how far the forecast goes.
    pub until: Option<i64>,
    /// Worked out from the radar alone, without Météo-France.
    pub radar_only: bool,
}
impl State {
    pub fn of(kind: Kind) -> State {
        State { kind, minutes: 0, level: 0, form: Form::Rain, from: 0, until: None, radar_only: false }
    }
    pub fn reliable(&self) -> bool {
        matches!(self.kind, Kind::Dry | Kind::Rain)
    }
    pub fn raining(&self) -> bool {
        self.kind == Kind::Rain
    }
}

/// End of slot `i`; the last one is as long as the one before.
fn end(slots: &[(i64, u8)], i: usize) -> i64 {
    let t = slots[i].0;
    slots.get(i + 1).map_or(t + if i > 0 { t - slots[i - 1].0 } else { 300 }, |s| s.0)
}
/// The level announced for an instant.
pub fn level_at(slots: &[(i64, u8)], t: i64) -> Option<u8> {
    // The first slot starts a few minutes from now: until then it is the best guess.
    if let Some(f) = slots.first().filter(|f| t < f.0 && f.0 - t < 900) {
        return Some(f.1);
    }
    (0..slots.len()).find(|&i| slots[i].0 <= t && t < end(slots, i)).map(|i| slots[i].1)
}

pub fn analyse(slots: &[(i64, u8)], updated: i64, now: i64) -> State {
    let r: Vec<(i64, i64, u8)> = (0..slots.len()).map(|i| (slots[i].0, end(slots, i), slots[i].1)).filter(|s| s.1 > now).collect();
    if r.is_empty() || now - updated > STALE {
        return State::of(Kind::Stale);
    }
    if r.iter().all(|s| s.2 == 0) {
        return State::of(Kind::NoData);
    }
    let Some(i) = r.iter().position(|s| s.2 >= 2) else {
        return State { until: Some(r[r.len() - 1].1), ..State::of(Kind::Dry) };
    };
    let j = (i..r.len()).find(|&k| r[k].2 < 2).unwrap_or(r.len());
    State {
        minutes: (r[i].0 - now + 59).div_euclid(60).max(0),
        level: r[i..j].iter().map(|s| s.2).max().unwrap_or(2),
        from: r[i].0,
        until: r.get(j).map(|s| s.0),
        ..State::of(Kind::Rain)
    }
}

/// Rain over an exact spot, as the radar has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spell {
    pub from: i64,
    /// `None` when it lasts beyond what can be foreseen.
    pub until: Option<i64>,
    pub level: u8,
    /// The strongest echo, in dBZ.
    pub peak: u8,
    /// How likely, from 0.5 to 1.
    pub chance: f32,
}

/// A quarter of an hour in the second forecast model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quarter {
    pub t: i64,
    pub mm: f32,
    pub snow: bool,
    pub hail: bool,
}
impl Quarter {
    pub fn wet(&self) -> bool {
        self.mm >= 0.1 || self.snow || self.hail
    }
}
/// Whether the model sees anything fall between two moments.
pub fn model_wet(q: &[Quarter], from: i64, to: i64) -> Option<bool> {
    let mut l = q.iter().filter(|q| q.t < to && q.t + 900 > from).peekable();
    l.peek()?;
    Some(l.any(Quarter::wet))
}

/// Echoes this strong are hardly ever rain alone.
pub const HAIL_DBZ: u8 = 55;

/// What will fall at `t`. `official_snow` is what Météo-France's hourly forecast says, if it says anything.
pub fn form(t: i64, peak: u8, official_snow: Option<bool>, temp: Option<f32>, model: &[Quarter]) -> Form {
    let near: Vec<&Quarter> = model.iter().filter(|q| (q.t - 900..q.t + 1800).contains(&t)).collect();
    if peak >= HAIL_DBZ || near.iter().any(|q| q.hail) {
        return Form::Hail;
    }
    // Too warm for snow, whatever a model may say.
    if temp.is_some_and(|t| t > 5.0) {
        return Form::Rain;
    }
    let wet: Vec<_> = near.iter().filter(|q| q.wet()).collect();
    let model_snow = (!wet.is_empty()).then(|| wet.iter().any(|q| q.snow));
    match (official_snow, model_snow) {
        (Some(true), Some(true) | None) | (None, Some(true)) => Form::Snow,
        (Some(true), Some(false)) | (Some(false), Some(true)) => Form::Sleet,
        _ => Form::Rain,
    }
}

/// Who expects something to fall within the hour, and who does not. `None`: no say in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Votes {
    pub official: Option<bool>,
    pub radar: Option<bool>,
    /// The radar of the German weather service, near its borders.
    pub radar2: Option<bool>,
    pub arome: Option<bool>,
    pub model: Option<bool>,
}
impl Votes {
    pub fn all(&self) -> [Option<bool>; 5] {
        [self.official, self.radar, self.radar2, self.arome, self.model]
    }
    /// How many expect it, out of how many that answered.
    pub fn count(&self) -> (usize, usize) {
        let l = self.all();
        (l.iter().filter(|v| **v == Some(true)).count(), l.iter().flatten().count())
    }
}

/// Météo-France answers for the nearest town centre. When it sees nothing but the radar shows rain
/// about to cross the exact spot, the radar wins.
pub fn merge(official: State, spot: Option<Spell>, now: i64) -> State {
    match spot {
        Some(s) if official.kind == Kind::Dry && s.from - now <= (30 + MARGIN) * 60 => {
            State { minutes: (s.from - now + 59).div_euclid(60).max(0), level: s.level, from: s.from, until: s.until, radar_only: true, ..State::of(Kind::Rain) }
        }
        _ => official,
    }
}

/// Whether an alert can be trusted. `odds`: how sure the pictures are of the rain, `other`: how likely the
/// German radar finds it, where they can tell. The pictures are believed when they are nearly certain and
/// nobody contradicts them, or a little less with Météo-France or the other radar to agree. Without any radar
/// Météo-France is taken at its word. `bars`: how sure the pictures have to be on their own, and with another.
pub fn firm(official: bool, odds: Option<f32>, other: Option<f32>, bars: (f32, f32)) -> bool {
    match (odds, other) {
        (None, None) => official,
        // No telling how sure: both of the others have to see it.
        (None, Some(c)) => official && c >= 0.5,
        (Some(s), c) => s >= bars.0 && c.is_none_or(|c| c >= 0.3) || s >= bars.1 && (official || c.is_some_and(|c| c >= 0.5)),
    }
}

/// When rain comes back after `end`, as far as the forecast goes.
pub fn resumes(slots: &[(i64, u8)], end: i64) -> Option<i64> {
    slots.iter().find(|s| s.0 >= end && s.1 >= 2).map(|s| s.0)
}

/// Why a notification is due.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notice {
    Coming,
    /// Heavier than what was told.
    Worse,
    /// Snow or hail where something milder was told.
    Turned,
    Ending,
}

/// One warning when rain shows up, one reminder when it is close, one if it gets worse, one before it
/// ends; armed again after two dry readings.
#[derive(Default)]
pub struct Alarm {
    told: bool,
    reminded: bool,
    ended: bool,
    /// When its end was last told.
    over: Option<i64>,
    /// It has been seen falling.
    falling: bool,
    /// When the last notice went out.
    last: i64,
    /// The worst that was told.
    level: u8,
    form: Form,
    dry: u8,
    /// When it was last asked.
    seen: i64,
    /// When rain that may come was last said to be here.
    hint: Option<i64>,
}

impl Alarm {
    /// Something has been told that is not over yet.
    pub fn busy(&self) -> bool {
        self.told
    }
    /// Whether to tell that clouds are coming that may bring rain at `at`. Once, until that has passed.
    pub fn hint(&mut self, at: i64, now: i64) -> bool {
        if self.told || self.hint.is_some_and(|t| now < t + 1800 && t < now + 7200) {
            return false;
        }
        self.hint = Some(at);
        self.last = now;
        true
    }
    /// `fresh`: this is a new reading, not just the clock moving on.
    pub fn check(&mut self, s: &State, fresh: bool, lead: i64, min_level: u8, now: i64) -> Option<Notice> {
        if s.reliable() {
            // After a night's sleep or a long failure this is other rain. Or the clock has been set back.
            if self.seen != 0 && !(-60..=3000).contains(&(now - self.seen)) {
                *self = Alarm::default();
            }
            self.seen = now;
        }
        // Snow and hail are always worth it. Rain lighter than asked for is neither a reason to warn nor dry weather.
        if !s.reliable() || (s.raining() && s.level < min_level && !s.form.special() && !self.told) {
            return None;
        }
        if !s.raining() {
            self.dry = self.dry.saturating_add(fresh as u8);
            if self.dry >= 2 {
                *self = Alarm { dry: 2, seen: now, hint: self.hint, last: self.last, ..Default::default() };
            }
            return None;
        }
        self.dry = 0;
        if s.minutes == 0 {
            self.falling = true;
        } else if self.falling && s.minutes >= 10 {
            // That one is over and this is another: tell when it gets close.
            *self = Alarm { told: self.told, level: 4, form: s.form, last: self.last, over: self.over, seen: now, hint: self.hint, ..Default::default() };
        }
        let close = s.minutes <= lead + MARGIN;
        let first = !self.told || (close && !self.reminded && s.minutes > 0);
        let turned = s.form > self.form;
        // From light to heavy. The step in between is within the error of a forecast.
        let worse = s.level >= 4 && self.level <= 2 && self.form != Form::Hail;
        if first || turned || worse {
            // A reminder right after another notice says nothing new.
            let hinted = self.hint.is_some() && !close;
            let stale = (self.told && !turned && !worse || !self.told && hinted) && now - self.last < 8 * 60;
            self.told = true;
            self.reminded |= close;
            self.level = self.level.max(s.level);
            self.form = self.form.max(s.form);
            if stale {
                return None;
            }
            self.last = now;
            return Some(if first { Notice::Coming } else if turned { Notice::Turned } else { Notice::Worse });
        }
        let left = s.until.map(|u| u - now);
        if s.minutes == 0 && !self.ended && left.is_some_and(|l| (60..=600).contains(&l)) {
            self.ended = true;
            // At the edge of a forecast the end comes and goes.
            if self.over.is_some_and(|t| now - t < 1500) {
                return None;
            }
            self.over = Some(now);
            return Some(Notice::Ending);
        }
        // It goes on after all: its end will be worth telling again.
        if left.is_none_or(|l| l > 1500) {
            self.ended = false;
        }
        None
    }
}

/// What has been told of a rainy day. Once it rains again and again, or without end, only what changes is news:
/// it gets heavier, it eases off, it is over.
#[derive(Default)]
pub struct Day {
    /// How many rains were told, and when the last of them was counted.
    rains: u8,
    counted: i64,
    /// The strength someone knows of, and the worst form.
    known: u8,
    form: Form,
    /// Since when it rains or is about to, and since when it does neither.
    wet: Option<i64>,
    dry: Option<i64>,
    /// A change that has yet to last: whether to heavier, and since when.
    shift: Option<(bool, i64)>,
    last: i64,
    seen: i64,
}
impl Day {
    /// Two dry hours end it.
    const OVER: i64 = 7200;
    /// How it looks at each reading.
    pub fn look(&mut self, raining: bool, now: i64) {
        if self.seen != 0 && !(-60..=Self::OVER).contains(&(now - self.seen)) {
            *self = Day::default();
        }
        self.seen = now;
        if raining {
            self.wet.get_or_insert(now);
            self.dry = None;
        } else {
            let d = *self.dry.get_or_insert(now);
            self.shift = None;
            if now - d >= Self::OVER {
                *self = Day { dry: Some(d), seen: now, ..Day::default() };
            }
        }
    }
    /// Whether this is a rainy day by now. `ahead`: the forecast has rain for most of the hours to come.
    pub fn soaked(&self, ahead: bool) -> bool {
        self.rains >= 2 || (self.rains == 1 && (ahead || self.wet.is_some_and(|w| self.seen - w >= Self::OVER)))
    }
    /// Whether rain this strong is news. Only asked on a rainy day.
    pub fn news(&self, level: u8, form: Form) -> bool {
        level > self.known || form > self.form
    }
    /// Rain was told. A reminder of the same is not another rain.
    pub fn told(&mut self, level: u8, form: Form, now: i64) {
        if self.rains == 0 || now - self.counted >= 3000 {
            self.rains = self.rains.saturating_add(1);
            self.counted = now;
        }
        (self.known, self.form, self.last, self.shift) = (level, self.form.max(form), now, None);
    }
    /// Its end was told: whatever falls next is news again.
    pub fn ended(&mut self, now: i64) {
        (self.known, self.form, self.last, self.shift) = (0, Form::default(), now, None);
    }
    /// The strongest rain of the hour to come, 2 to 4. True when it got heavier, false when it eases off,
    /// and only once that lasts.
    pub fn change(&mut self, level: u8, now: i64) -> Option<bool> {
        if level < 2 || level == self.known || self.known == 0 {
            self.shift = None;
            return None;
        }
        let up = level > self.known;
        let since = self.shift.filter(|s| s.0 == up).map_or(now, |s| s.1);
        self.shift = Some((up, since));
        let (held, quiet) = if up && level >= 4 { (0, 600) } else { (600, 1800) };
        if now - since < held || now - self.last < quiet {
            return None;
        }
        (self.known, self.last, self.shift) = (level, now, None);
        Some(up)
    }
}

/// Rain comes a few minutes before or after its time: warn this many minutes ahead of what was asked for.
pub const MARGIN: i64 = 5;

/// What to do about rain on the way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Advice {
    /// Leave this many minutes later, or earlier when negative, to stay dry.
    Shift(i64),
    /// No dry moment close enough.
    Wet,
}
/// `wet(t, x)`: whether it rains at `t`, a share `x` of the way along. `None` when nobody knows.
/// Returns `None` when there is nothing to say.
pub fn advise(wet: impl Fn(i64, f32) -> Option<bool>, depart: i64, minutes: i64, now: i64) -> Option<Advice> {
    let along = |from: i64| (0..=minutes).map(move |m| (from + m * 60, m as f32 / minutes.max(1) as f32));
    if !along(depart).any(|(t, x)| wet(t, x) == Some(true)) {
        return None;
    }
    // The smallest change first.
    let shift = [-5, 5, -10, 10, -15, 15, 20, 25, 30].into_iter().find(|s| {
        let from = depart + s * 60;
        // Dry, and still so if the rain is a few minutes early or late.
        from >= now + 120 && along(from).all(|(t, x)| [-MARGIN, 0, MARGIN].iter().all(|m| match wet((t + m * 60).max(now), x) {
            Some(w) => !w,
            // Beyond what is known, the margin is not worth giving up a dry moment.
            None => *m != 0,
        }))
    });
    Some(shift.map_or(Advice::Wet, Advice::Shift))
}

/// Whether the clock is within the quiet hours, 22:00 to 7:00.
pub fn quiet(hour: u16) -> bool {
    !(7..22).contains(&hour)
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: [i64; 9] = [0, 300, 600, 900, 1200, 1500, 1800, 2400, 3000];
    fn slots(n: [u8; 9]) -> Vec<(i64, u8)> {
        T.into_iter().zip(n).collect()
    }
    #[test]
    fn clouds_then_rain() {
        let (mut a, dry) = (Alarm::default(), State::of(Kind::Dry));
        let rain = |m: i64| State { minutes: m, level: 3, ..State::of(Kind::Rain) };
        // Told once, and dry readings in between do not start it over.
        assert!(a.hint(2400, 0) && !a.hint(2500, 60));
        (0..5).for_each(|i| assert_eq!(a.check(&dry, true, 15, 2, 100 + i), None));
        assert!(!a.hint(2400, 300));
        // It gets certain right after: nothing new yet, then the reminder.
        assert_eq!(a.check(&rain(33), true, 15, 2, 400), None);
        assert!(!a.hint(2400, 500) && a.busy());
        assert_eq!(a.check(&rain(15), true, 15, 2, 1500), Some(Notice::Coming));
        // Certain long after, or close already: told.
        let mut a = Alarm::default();
        assert!(a.hint(2400, 0) && a.check(&rain(28), true, 15, 2, 700) == Some(Notice::Coming));
        let mut a = Alarm::default();
        assert!(a.hint(900, 0) && a.check(&rain(12), true, 15, 2, 120) == Some(Notice::Coming));
        // It never came. The next ones are told again.
        let mut a = Alarm::default();
        assert!(a.hint(1800, 0) && !a.hint(3500, 3000) && a.hint(5000, 3700));
    }
    #[test]
    fn firm_alerts() {
        let firm = |o, s, r| super::firm(o, s, r, (0.975, 0.91));
        // Météo-France with a radar, alone, or without any.
        assert!(firm(true, Some(0.92), None) && !firm(true, Some(0.8), None) && firm(true, None, None) && firm(true, None, Some(0.6)) && !firm(true, None, Some(0.2)));
        // The radars without it.
        assert!(!firm(false, Some(0.95), None) && firm(false, Some(0.98), None) && firm(false, Some(0.92), Some(0.5)) && !firm(false, Some(0.98), Some(0.1)) && !firm(false, None, None));
    }
    #[test]
    fn states() {
        let s = analyse(&slots([1; 9]), 0, 10);
        assert_eq!((s.kind, s.until), (Kind::Dry, Some(3600)));
        let s = analyse(&slots([1, 1, 1, 2, 3, 1, 1, 1, 1]), 0, 10);
        assert_eq!((s.kind, s.minutes, s.level, s.from, s.until), (Kind::Rain, 15, 3, 900, Some(1500)));
        let s = analyse(&slots([4; 9]), 0, 10);
        assert_eq!((s.minutes, s.level, s.until), (0, 4, None));
        // A finished shower no longer counts, the next one does.
        let s = analyse(&slots([3, 1, 1, 1, 1, 1, 2, 1, 1]), 0, 301);
        assert_eq!((s.minutes, s.level), (25, 2));
        assert_eq!(analyse(&slots([1; 9]), 0, 1801).kind, Kind::Stale);
        assert_eq!(analyse(&slots([1; 9]), 3000, 3600).kind, Kind::Stale);
        assert_eq!(analyse(&slots([0; 9]), 0, 10).kind, Kind::NoData);
        assert_eq!(analyse(&[], 0, 10).kind, Kind::Stale);
        assert_eq!(analyse(&[(0, 2)], 0, 10).minutes, 0);
    }
    #[test]
    fn radar_fills_in() {
        let dry = analyse(&slots([1; 9]), 0, 0);
        let spell = |from| Some(Spell { from, until: Some(from + 600), level: 3, peak: 30, chance: 1.0 });
        let s = merge(dry, spell(900), 0);
        assert_eq!((s.kind, s.minutes, s.until, s.radar_only), (Kind::Rain, 15, Some(1500), true));
        assert_eq!(merge(dry, spell(2400), 0), dry);
        assert_eq!(merge(dry, None, 0), dry);
        let rain = analyse(&slots([2; 9]), 0, 0);
        assert_eq!(merge(rain, spell(900), 0), rain);
        assert_eq!(merge(State::of(Kind::Offline), spell(900), 0).kind, Kind::Offline);
    }
    #[test]
    fn what_falls() {
        let q = |t, snow, hail| Quarter { t, mm: 0.5, snow, hail };
        let snow = [q(0, true, false), q(900, true, false)];
        let rain = [q(0, false, false), q(900, false, false)];
        assert_eq!(form(300, 30, Some(true), Some(0.0), &snow), Form::Snow);
        assert_eq!(form(300, 30, Some(true), Some(0.0), &rain), Form::Sleet);
        assert_eq!(form(300, 30, Some(false), Some(1.0), &snow), Form::Sleet);
        assert_eq!(form(300, 30, Some(false), Some(1.0), &rain), Form::Rain);
        assert_eq!(form(300, 30, Some(true), None, &[]), Form::Snow);
        assert_eq!(form(300, 30, Some(true), Some(9.0), &snow), Form::Rain);
        assert_eq!(form(300, 56, None, Some(20.0), &[]), Form::Hail);
        assert_eq!(form(300, 30, None, Some(20.0), &[q(900, false, true)]), Form::Hail);
        assert_eq!(form(300, 30, None, Some(20.0), &[q(9000, false, true)]), Form::Rain);
        assert_eq!(form(300, 0, None, None, &[]), Form::Rain);
    }
    #[test]
    fn sources() {
        let q = [Quarter { t: 0, mm: 0.0, snow: false, hail: false }, Quarter { t: 900, mm: 0.3, snow: false, hail: false }];
        assert_eq!([model_wet(&q, 0, 900), model_wet(&q, 100, 1000), model_wet(&q, 5000, 9000), model_wet(&[], 0, 9)], [Some(false), Some(true), None, None]);
        assert_eq!(Votes { official: Some(true), radar: None, model: Some(false), ..Default::default() }.count(), (1, 2));
        assert_eq!(Votes::default().count(), (0, 0));
    }
    #[test]
    fn levels() {
        let s = slots([1, 2, 3, 4, 1, 1, 1, 1, 2]);
        assert_eq!([-100, -1000, 0, 299, 300, 3599, 3600].map(|t| level_at(&s, t)), [Some(1), None, Some(1), Some(1), Some(2), Some(2), None]);
        assert_eq!(level_at(&[], 0), None);
    }
    fn rain(m: i64, level: u8) -> State {
        if m < 0 { State::of(Kind::Dry) } else { State { minutes: m, level, ..State::of(Kind::Rain) } }
    }
    #[test]
    fn warnings() {
        let seq = [-1, 50, 45, 30, 15, 10, 0, 0, -1, 5, -1, -1, 40, 12, 5];
        let mut a = Alarm::default();
        let v: Vec<usize> = seq.iter().enumerate().filter(|(i, m)| a.check(&rain(**m, 2), true, 15, 2, *i as i64 * 600).is_some()).map(|(i, _)| i).collect();
        assert_eq!(v, [1, 4, 12, 13]);
        // The clock alone does not arm it again, nor does losing the forecast.
        for (s, fresh) in [(rain(-1, 0), false), (rain(-1, 0), false), (rain(3, 2), false), (State::of(Kind::Offline), true), (State::of(Kind::Stale), true), (rain(3, 2), true)] {
            assert_eq!(a.check(&s, fresh, 15, 2, 8400), None);
        }
    }
    #[test]
    fn minimum_level_and_lead() {
        let mut a = Alarm::default();
        let mut now = 0;
        let mut go = |m, l| {
            now += 600;
            a.check(&rain(m, l), true, 5, 3, now)
        };
        assert_eq!([go(20, 2), go(20, 3), go(11, 3), go(10, 3)], [None, Some(Notice::Coming), None, Some(Notice::Coming)]);
        let snow = State { form: Form::Snow, ..rain(20, 2) };
        assert_eq!(Alarm::default().check(&snow, true, 15, 4, 0), Some(Notice::Coming));
    }
    #[test]
    fn a_rainy_day_is_told_by_its_changes() {
        let f = Form::Rain;
        // The first two rains are told like any other, and a reminder does not count twice.
        let mut d = Day::default();
        d.look(true, 1000);
        d.told(2, f, 1000);
        d.told(2, f, 2000);
        assert!(!d.soaked(false) && d.soaked(true));
        d.look(false, 4000);
        d.look(true, 6000);
        d.told(2, f, 6000);
        assert!(d.soaked(false) && !d.news(2, f) && d.news(3, f) && d.news(2, Form::Hail));
        // Heavy rain is told at once, less of it only when that lasts.
        assert_eq!([d.change(4, 6700), d.change(4, 6800)], [Some(true), None]);
        assert_eq!([d.change(2, 8000), d.change(4, 8300), d.change(2, 8600), d.change(2, 9200)], [None, None, None, Some(false)]);
        // Up and down within half an hour is no news.
        assert_eq!([d.change(3, 9300), d.change(3, 10_000), d.change(3, 11_100)], [None, None, Some(true)]);
        // Over: the next one is news, and two dry hours make it another day.
        d.ended(12_000);
        assert!(d.soaked(false) && d.news(2, f) && d.change(3, 14_000).is_none());
        d.look(false, 12_000);
        d.look(false, 16_000);
        assert!(d.soaked(true));
        d.look(false, 19_200);
        assert!(!d.soaked(true));
        // Rain without end is a rainy day too. After a night's sleep it is another one.
        let mut d = Day::default();
        d.look(true, 1000);
        d.told(3, f, 1000);
        d.look(true, 5000);
        assert!(!d.soaked(false));
        d.look(true, 8200);
        assert!(d.soaked(false));
        d.look(true, 40_000);
        assert!(!d.soaked(true));
    }
    #[test]
    fn it_gets_worse_once() {
        let mut a = Alarm::default();
        let hail = |m| State { form: Form::Hail, ..rain(m, 4) };
        let mut go = |s: State| a.check(&s, true, 15, 2, 0);
        assert_eq!(go(rain(10, 2)), Some(Notice::Coming));
        assert_eq!(go(rain(5, 2)), None);
        assert_eq!(go(rain(5, 4)), Some(Notice::Worse));
        assert_eq!([go(rain(0, 2)), go(rain(0, 4))], [None, None]);
        assert_eq!(go(hail(0)), Some(Notice::Turned));
        assert_eq!([go(rain(0, 4)), go(hail(0))], [None, None]);
        // Hail first, then heavier, then close: once is enough.
        let mut a = Alarm::default();
        let mut go = |s: State, now| a.check(&s, true, 15, 2, now);
        assert_eq!(go(rain(40, 3), 0), Some(Notice::Coming));
        assert_eq!(go(State { level: 3, ..hail(22) }, 1380), Some(Notice::Turned));
        assert_eq!([go(hail(22), 1390), go(hail(14), 1560), go(hail(9), 1860)], [None, None, None]);
    }
    #[test]
    fn the_next_shower_counts() {
        // The second one shows up before the first has gone: there is never a dry reading.
        let mut a = Alarm::default();
        let mut go = |m, now| a.check(&rain(m, 2), true, 15, 2, now);
        assert_eq!([go(12, 0), go(0, 720), go(0, 1500)], [Some(Notice::Coming), None, None]);
        assert_eq!([go(45, 2400), go(30, 3300), go(14, 4260), go(5, 4800), go(0, 5100)], [None, None, Some(Notice::Coming), None, None]);
    }
    #[test]
    fn asleep_all_night() {
        // Told, then ten hours of sleep: what comes now is other rain. So is what follows a long failure.
        let mut a = Alarm::default();
        assert_eq!([a.check(&rain(14, 2), true, 15, 2, 1000), a.check(&rain(13, 2), true, 15, 2, 1060)], [Some(Notice::Coming), None]);
        assert_eq!([a.check(&rain(30, 2), true, 15, 2, 37_000), a.check(&rain(18, 2), true, 15, 2, 37_720)], [Some(Notice::Coming), Some(Notice::Coming)]);
        assert_eq!(a.check(&State::of(Kind::Offline), true, 15, 2, 42_000), None);
        assert_eq!(a.check(&rain(5, 2), true, 15, 2, 45_000), Some(Notice::Coming));
        // The clock is set back by two hours.
        assert_eq!(a.check(&rain(5, 2), true, 15, 2, 37_800), Some(Notice::Coming));
    }
    #[test]
    fn it_ends_once() {
        let mut a = Alarm::default();
        let mut now = 0;
        let mut go = |m, until: Option<i64>| {
            now += 400;
            a.check(&State { until: until.map(|u| now + u), ..rain(m, 2) }, true, 15, 2, now)
        };
        assert_eq!(go(5, Some(500)), Some(Notice::Coming));
        assert_eq!(go(1, Some(500)), None);
        assert_eq!([go(0, None), go(0, Some(1200))], [None, None]);
        assert_eq!([go(0, Some(600)), go(0, Some(300))], [Some(Notice::Ending), None]);
        // It goes on after all, and is not told at every change of mind.
        assert_eq!([go(0, Some(2400)), go(0, Some(500)), go(0, Some(2400)), go(0, Some(500))], [None, None, None, Some(Notice::Ending)]);
        assert_eq!([resumes(&slots([2, 1, 1, 1, 3, 1, 1, 1, 1]), 300), resumes(&slots([2, 1, 1, 1, 1, 1, 1, 1, 1]), 300)], [Some(1200), None]);
    }
    #[test]
    fn when_to_leave() {
        // Rain between two moments; nothing is known beyond an hour.
        let sky = |a: i64, b: i64| move |t: i64, _: f32| (t < 3600).then_some((a..b).contains(&t));
        let at = 1800;
        assert_eq!(advise(sky(5000, 6000), at, 10, 0), None);
        // With five minutes to spare on either side.
        assert_eq!(advise(sky(2000, 3600), at, 10, 0), Some(Advice::Shift(-15)));
        assert_eq!(advise(sky(1000, 1900), at, 10, 0), Some(Advice::Shift(10)));
        assert_eq!(advise(sky(0, 3600), at, 10, 0), Some(Advice::Wet));
        // Too late to leave earlier.
        assert_eq!(advise(sky(1800, 3600), at, 10, 1700), Some(Advice::Wet));
        // Rain at the far end only, over by the time we get there.
        assert_eq!(advise(|t, x| Some(x > 0.9 && t < 2000), at, 10, 0), None);
    }
    #[test]
    fn quiet_hours() {
        assert_eq!([21, 22, 0, 6, 7, 12].map(quiet), [false, true, true, true, false, false]);
    }
}
