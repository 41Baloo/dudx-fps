use crate::refreshes::Refreshes;
use p101_scene::extract::MonotonicClock;
use std::time::{Duration, Instant};

#[derive(Default)]
struct LastDurations([Duration; 15]);

impl LastDurations {
    fn record(&mut self, duration: Duration) {
        self.0.rotate_right(1);
        self.0[0] = duration;
    }

    /// Zero until eight durations are recorded.
    fn median(&self) -> Duration {
        *self.0.clone().select_nth_unstable(7).1
    }
}

/// In seconds, from the game's clock to ours, so only differences between two ages mean something.
#[derive(Default)]
struct WorldAge {
    last: Option<f64>,
    mean: f64,
}

impl WorldAge {
    const MAX_DEVIATION_SECONDS: f64 = 0.06;
    const PREDICTION_LEAD_SECONDS: f64 = 0.001;

    fn deviation(&self, age: f64) -> f64 {
        age - self.mean
    }

    fn offset(&self, age: f64) -> f64 {
        let deviation = self.deviation(age);
        let is_jump = deviation.abs() > Self::MAX_DEVIATION_SECONDS;
        Self::PREDICTION_LEAD_SECONDS + if is_jump { 0. } else { deviation }
    }

    fn end_refresh(&mut self) {
        if let Some(age) = self.last.take() {
            let deviation = self.deviation(age);
            let is_jump = deviation.abs() > Self::MAX_DEVIATION_SECONDS;
            self.mean += if is_jump { deviation } else { deviation / 64. };
        }
    }
}

pub(super) struct FramePacing {
    /// The start of our clock for [`WorldAge`].
    started_at: Instant,
    refreshes: Refreshes,
    /// On the clock of the command buffers.
    frame_start: Duration,
    game_intervals: LastDurations,
    costs: LastDurations,

    draw_start: Instant,
    target: Instant,
    world_age: WorldAge,
}

impl FramePacing {
    /// A frame that is presented this long before a refresh is part of it.
    const SAFE_BEFORE: Duration = Duration::from_micros(500);
    /// One that is presented this long after the start of a refresh is not part of it.
    const SAFE_AFTER: Duration = Duration::from_micros(900);
    /// In between it can go either way: this long after the start is taken as the limit.
    const PRESENT_CUTOFF: Duration = Duration::from_micros(450);
    const MAX_AHEAD_SECONDS: f64 = 0.028;

    pub fn new() -> Self {
        let now = Instant::now();
        let interval = Duration::from_secs(1);
        Self {
            started_at: now,
            refreshes: Refreshes {
                start: now,
                interval,
            },
            frame_start: Duration::ZERO,
            game_intervals: LastDurations::default(),
            costs: LastDurations::default(),

            draw_start: now,
            target: now,
            world_age: WorldAge::default(),
        }
    }

    pub fn refresh_interval(&self) -> Duration {
        self.refreshes.interval
    }

    pub fn begin_frame(&mut self, now: Instant, refreshes: Refreshes, frame_start: Duration) {
        let game_interval = frame_start.saturating_sub(self.frame_start);
        self.game_intervals.record(game_interval);
        (self.frame_start, self.refreshes, self.draw_start) = (frame_start, refreshes, now);
        self.aim_at(refreshes.first_after(if self.has_spare_time() {
            now + self.needed()
        } else {
            self.earliest_reachable(now)
        }));
    }

    /// `None` if too few frames are measured, the draw thread is too slow, or the world is too old.
    /// `game_time` is on the game's clock.
    pub fn next_extra(&self, now: Instant, game_time: f64) -> Option<Instant> {
        let (cost, game_interval) = (self.costs.median(), self.game_intervals.median());
        let needed = self.needed();
        let is_measured = !cost.is_zero() && !game_interval.is_zero();
        let is_slow = needed > self.refreshes.interval && 2 * cost > game_interval;
        if !is_measured || is_slow {
            return None;
        }
        Some(self.first_free_refresh(now + needed, game_time)? - needed)
    }

    pub fn aim_extra(&mut self, now: Instant, game_time: f64) -> Option<()> {
        let refresh = self.first_free_refresh(self.earliest_reachable(now), game_time)?;
        self.aim_at(refresh);
        Some(())
    }

    fn first_free_refresh(&self, time: Instant, game_time: f64) -> Option<Instant> {
        let refresh = self.refreshes.first_after(time.max(self.after_target()));
        let age = self.age_at(refresh, game_time);
        (self.world_age.deviation(age) <= Self::MAX_AHEAD_SECONDS).then_some(refresh)
    }

    pub fn aim_at(&mut self, refresh: Instant) {
        if refresh > self.after_target() {
            self.world_age.end_refresh();
        }
        self.target = refresh;
    }

    fn after_target(&self) -> Instant {
        self.target + self.refreshes.interval / 2
    }

    /// Returns the seconds to advance the world by.
    pub fn record_world_age(&mut self, game_time: f64) -> f64 {
        let age = self.age_at(self.target, game_time);
        self.world_age.last = Some(age);
        let offset = self.world_age.offset(age).min(Self::MAX_AHEAD_SECONDS);
        if self.has_spare_time() {
            return offset;
        }
        let frame_age = MonotonicClock::now().saturating_sub(self.frame_start);
        offset.min(frame_age.as_secs_f64())
    }

    pub fn record_cost(&mut self, ready: Instant) {
        self.costs.record(ready - self.draw_start);
    }

    /// When time permits, delay presentation to avoid showing the frame a refresh early.
    pub fn earliest_present(&self, now: Instant) -> Instant {
        if !self.has_spare_time() {
            return now;
        }
        let interval = self.refreshes.interval;
        (self.target - interval + Self::SAFE_AFTER).min(now + interval)
    }

    fn earliest_reachable(&self, now: Instant) -> Instant {
        now + self.costs.median() - Self::PRESENT_CUTOFF
    }

    fn needed(&self) -> Duration {
        self.costs.median() + Self::SAFE_BEFORE
    }

    pub fn has_spare_time(&self) -> bool {
        self.needed() <= self.game_intervals.median()
    }

    fn age_at(&self, refresh: Instant, game_time: f64) -> f64 {
        (refresh - self.started_at).as_secs_f64() - game_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn shown_times(rate: u32, cost: Duration, lengths: &[Duration]) -> Vec<(Instant, f64)> {
        let mut pace = FramePacing::new();
        let start = pace.started_at;
        let refreshes = Refreshes {
            start,
            interval: Duration::from_secs(1) / rate,
        };
        let mut now = start;
        let mut frame_start = Duration::ZERO;
        let mut shown = vec![];
        let mut show = |pace: &mut FramePacing, time| {
            let frame = (pace.target, time + pace.record_world_age(time));
            if shown.last().is_some_and(|(last, _)| *last == frame.0) {
                shown.pop();
            }
            shown.push(frame);
        };
        for length in lengths {
            let time = frame_start.as_secs_f64();
            pace.begin_frame(now, refreshes, frame_start);
            show(&mut pace, time);
            now += cost;
            pace.record_cost(now);
            frame_start += *length;
            let next = start + frame_start;
            while let Some(begin) = pace.next_extra(now, time)
                && begin < next
            {
                pace.aim_extra(begin, time).unwrap();
                show(&mut pace, time);
                now = begin + cost;
            }
            now = now.max(next);
        }
        shown
    }

    #[test]
    fn every_refresh_moves_world_equally() {
        for (rate, game_interval) in [(60, 5), (60, 20), (144, 5), (144, 7), (144, 15), (240, 9)] {
            let lengths = [7, 13, 8, 12, 10].map(|share| game_interval * MS * share / 10);
            let shown = shown_times(rate, 3 * MS, &lengths.repeat(50));
            let interval = 1. / f64::from(rate);
            for (last, next) in shown.iter().zip(&shown[1..]).skip(30) {
                let refreshes = (next.0 - last.0).as_secs_f64() / interval;
                let step = (next.1 - last.1) / interval;
                let is_even = (refreshes - 1.).abs() < 0.01 && (step - 1.).abs() < 0.05;
                assert!(
                    is_even,
                    "at {rate} Hz with game frames of {game_interval} ms every refresh shows the world one refresh later: {refreshes} refreshes, {step} steps"
                );
            }
        }
    }
}
