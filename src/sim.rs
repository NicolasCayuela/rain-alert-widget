//! Made up weather, sped up, sent through the same path as the real one: pictures, forecast, alerts.
use crate::engine::Quarter;
use crate::net::{Hour, Rain, Sky, Weather};
use crate::radar::{self, Frame, DRIFT};
use crate::sys::{unix_now, warp};
use crate::{News, Post};
use std::time::Duration;

/// Seconds of weather in a step.
const STEP: i64 = 150;
/// Minutes before the first shower.
pub const HIT: i64 = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scene {
    /// Light at first, then heavy.
    Rain,
    Hail,
    Snow,
    /// Two showers and a dry spell in between.
    Break,
}
impl Scene {
    pub fn named(s: &str) -> Option<Scene> {
        Some(match s { "rain" => Scene::Rain, "hail" => Scene::Hail, "snow" => Scene::Snow, "break" => Scene::Break, _ => return None })
    }
    /// When the rain comes and how strong it is, as it looks at `now`.
    fn bands(self, hit: i64, now: i64) -> Vec<(i64, i32)> {
        match self {
            Scene::Rain => vec![(hit, if now < hit - 5 * 60 { -26 } else { 0 })],
            Scene::Hail => vec![(hit, if now < hit - 20 * 60 { -14 } else { 14 })],
            Scene::Snow => vec![(hit, -12)],
            Scene::Break => vec![(hit, -12), (hit + 75 * 60, -12)],
        }
    }
    fn minutes(self) -> i64 {
        if self == Scene::Break { 175 } else { 105 }
    }
}

/// Runs on a thread of its own until the shower is over.
pub fn play(post: Post, id: u32, scene: Scene, start: i64, pace: Duration) {
    let hit = start + HIT * 60;
    let cold = scene == Scene::Snow;
    let mut frames: Vec<Frame> = vec![];
    for step in 0..=scene.minutes() * 60 / STEP {
        let begun = std::time::Instant::now();
        let now = unix_now();
        if step % 6 == 0 {
            let first = now - now.rem_euclid(900);
            post.send(News::Model(id, [(0..12).map(|i| first + i * 900).map(|t| Quarter { t, mm: if (hit - 900..hit + 2400).contains(&t) { 0.6 } else { 0.0 }, snow: cold && (hit - 900..hit + 2400).contains(&t), hail: false }).collect(), vec![]]));
            let temp = if cold { -1.0 } else { 9.0 };
            let hours = (0..12).map(|i| now - now.rem_euclid(3600) + i * 3600).map(|t| Hour { t, temp, mm: if (hit - 3600..hit + 3600).contains(&t) { 1.2 } else { 0.0 }, snow: cold, sky: if cold { Sky::Snow } else { Sky::Rain }, wind: 25.0, gust: 45.0 }).collect();
            post.send(News::Weather(id, Weather { temp: Some(temp), feels: Some(temp - 2.0), sky: Sky::Cloud, desc: "Couvert".into(), wind: (25.0, "O".into()), gust: 45.0, hours, days: vec![], town: String::new() }));
        }
        // A picture every ten minutes, out after four, as in real life.
        let last = (now - 240).div_euclid(600) * 600;
        let new: Vec<Frame> = (0..7).map(|i| last - (6 - i) * 600).map(|t| frames.iter().find(|f| f.t == t).cloned().unwrap_or_else(|| radar::shower(t, &scene.bands(hit, now)))).collect();
        if frames.last().map(|f| f.t) != Some(last) {
            let m = radar::Flow::new(&new);
            post.send(News::Radar(id, radar::FINE, Ok((new.clone(), m))));
            frames = new;
        }
        let slots = radar::estimate(&radar::shower(now, &scene.bands(hit, now)), &DRIFT.into(), now);
        post.send(News::Rain(id, Ok(Rain::Reading { name: String::new(), updated: now - now.rem_euclid(300), slots })));
        std::thread::sleep(pace.saturating_sub(begun.elapsed()));
        warp(STEP);
    }
    post.send(News::Over);
}
