use crate::refreshes::Refreshes;
use std::time::{Duration, Instant};

#[derive(Default)]
struct LastDurations([Duration; 15]);

impl LastDurations {
    fn record(&mut self, duration: Duration) {
        self.0.rotate_right(1);
        self.0[0] = duration;
    }

    /// Returns the median of the last 15 durations, which is zero until there are eight.
    fn median(&self) -> Duration {
        *self.0.clone().select_nth_unstable(7).1
    }
}

/// How old the world of a frame is when the monitor shows it, in seconds. The age is counted from the
/// game's clock to ours, so only differences between two ages mean something.
#[derive(Default)]
struct WorldAge {
    /// The age in the newest frame, until one is aimed at a later refresh.
    last: Option<f64>,
    mean: f64,
}

impl WorldAge {
    /// If an age differs by more seconds from the mean, the game's clock has jumped.
    const MAX_DEVIATION: f64 = 0.06;
    /// Seconds added to every move, which make up for the time that a frame waits for its refresh.
    const LEAD: f64 = 0.001;

    /// Returns by how many seconds a world of this age is older than usual.
    fn deviation(&self, age: f64) -> f64 {
        age - self.mean
    }

    /// Returns by how many seconds to move on a world of this age, so that every refresh shows the
    /// same age.
    fn offset(&self, age: f64) -> f64 {
        let deviation = self.deviation(age);
        let is_jump = deviation.abs() > Self::MAX_DEVIATION;
        Self::LEAD + if is_jump { 0. } else { deviation }
    }

    /// Adds the last frame before a refresh to the mean. Nobody sees the ones before it.
    fn end_refresh(&mut self) {
        if let Some(age) = self.last.take() {
            let deviation = self.deviation(age);
            let is_jump = deviation.abs() > Self::MAX_DEVIATION;
            self.mean += if is_jump { deviation } else { deviation / 64. };
        }
    }
}

/// Decides for the draw thread at which refresh a frame is aimed, when it is presented, and by how
/// much its world moves on, so that every refresh shows a world of the same age.
pub(super) struct FramePacing {
    /// The start of our clock for [`WorldAge`].
    started_at: Instant,
    refreshes: Refreshes,
    /// When the game began its newest frame, on the clock of the command buffers.
    frame_start: Duration,
    /// The times between the starts of the game's frames.
    game_intervals: LastDurations,
    /// What the draw thread needed for the game's frames. An extra one takes less.
    costs: LastDurations,

    /// When the draw thread began the game's newest frame.
    draw_start: Instant,
    /// The refresh at which the newest frame is aimed.
    target: Instant,
    world_age: WorldAge,
}

impl FramePacing {
    /// A frame that is presented this long before a refresh is part of it.
    const SAFE_BEFORE: Duration = Duration::from_micros(500);
    /// One that is presented this long after the start of a refresh is not part of it.
    const SAFE_AFTER: Duration = Duration::from_micros(900);
    /// In between it can go either way. This long after the start is taken as the limit where one is
    /// needed.
    const LIKELY_LIMIT: Duration = Duration::from_micros(450);
    /// Seconds by which a frame moves on at most.
    const MAX_AHEAD: f64 = 0.028;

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

    /// Aims the game's next frame at the first refresh that it can reach.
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

    /// Returns when to begin an extra frame of a world that the game made at this time on its clock, or
    /// `None` if too few frames are measured yet, if the draw thread is too slow for one, or if that world
    /// is too old.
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

    /// Aims an extra frame that begins now at the first refresh that it can still reach. Returns `None` if
    /// the world is too old for it.
    pub fn aim_extra(&mut self, now: Instant, game_time: f64) -> Option<()> {
        let refresh = self.first_free_refresh(self.earliest_reachable(now), game_time)?;
        self.aim_at(refresh);
        Some(())
    }

    /// Returns the first refresh after this time that has no frame yet, or `None` if this world is too old
    /// for it.
    fn first_free_refresh(&self, time: Instant, game_time: f64) -> Option<Instant> {
        let refresh = self.refreshes.first_after(time.max(self.after_target()));
        let age = self.age_at(refresh, game_time);
        (self.world_age.deviation(age) <= Self::MAX_AHEAD).then_some(refresh)
    }

    /// Aims the newest frame at this refresh. If it is a later one than the target, the frame before was
    /// the last for its own, and its age counts.
    pub fn aim_at(&mut self, refresh: Instant) {
        if refresh > self.after_target() {
            self.world_age.end_refresh();
        }
        self.target = refresh;
    }

    /// Returns a time that is after the target and before the next refresh. It lies in the middle, because
    /// the measured times of a refresh differ from frame to frame.
    fn after_target(&self) -> Instant {
        self.target + self.refreshes.interval / 2
    }

    /// Counts the age of a world that the game made at this time on its clock, also if the frame is then
    /// not moved on. Returns by how many seconds to move it on.
    pub fn record_world_age(&mut self, game_time: f64) -> f64 {
        let age = self.age_at(self.target, game_time);
        self.world_age.last = Some(age);
        self.world_age.offset(age).min(Self::MAX_AHEAD)
    }

    pub fn record_cost(&mut self, now: Instant) {
        self.costs.record(now - self.draw_start);
    }

    /// Returns when the ready frame may be presented: once the compositor cannot show it a refresh too
    /// early any more, at most a refresh from now, and at once if the draw thread is slower than the game.
    pub fn earliest_present(&self, now: Instant) -> Instant {
        if !self.has_spare_time() {
            return now;
        }
        let interval = self.refreshes.interval;
        (self.target - interval + Self::SAFE_AFTER).min(now + interval)
    }

    /// Returns the earliest time at which a refresh can still show a frame that begins now.
    fn earliest_reachable(&self, now: Instant) -> Instant {
        now + self.costs.median() - Self::LIKELY_LIMIT
    }

    /// Returns how long before its refresh a frame has to begin.
    fn needed(&self) -> Duration {
        self.costs.median() + Self::SAFE_BEFORE
    }

    /// Returns whether the draw thread is faster than the game, so that a wait holds up nothing.
    fn has_spare_time(&self) -> bool {
        self.needed() <= self.game_intervals.median()
    }

    /// Returns how old a world is at this refresh, if the game made it at `game_time` on its clock.
    fn age_at(&self, refresh: Instant, game_time: f64) -> f64 {
        (refresh - self.started_at).as_secs_f64() - game_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Plays frames of these lengths. Returns each refresh in order with the game time that it shows.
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

    #[test]
    fn slow_draw_thread_gives_no_extra_frames() {
        let interval = 10 * MS;
        let mut pace = FramePacing::new();
        let start = pace.started_at;
        let refreshes = Refreshes { start, interval };
        let mut play = |cost: Duration, game_interval: Duration| {
            for _ in 0..15 {
                let frame_start = pace.frame_start + game_interval;
                pace.begin_frame(start, refreshes, frame_start);
                pace.record_cost(start + cost);
            }
            pace.next_extra(start, 0.01).is_some()
        };
        assert!(play(9 * MS, 11 * MS));
        assert!(!play(10 * MS, 11 * MS));
        assert!(play(12 * MS, 25 * MS));
    }

    #[test]
    fn late_draw_thread_repeats_no_old_frame() {
        let mut pace = FramePacing::new();
        let mut now = pace.started_at;
        let (start, interval) = (now, 7 * MS);
        let refreshes = Refreshes { start, interval };
        for _ in 0..30 {
            let frame_start = pace.frame_start + interval;
            pace.begin_frame(now, refreshes, frame_start);
            pace.record_world_age(frame_start.as_secs_f64());
            pace.record_cost(now + 3 * MS);
            now += interval;
        }
        let time = pace.frame_start.as_secs_f64();
        let begin = pace.next_extra(now, time).unwrap();
        let woken_late = pace.aim_extra(begin + 100 * MS, time);
        assert_eq!(woken_late, None);
        assert_eq!(pace.aim_extra(begin + MS / 2, time), Some(()));
        assert_eq!(pace.target, begin + pace.needed());
    }

    #[test]
    fn world_stops_when_game_does() {
        let mut lengths = [7 * MS; 30];
        lengths[29] = 100 * MS;
        let shown = shown_times(144, 3 * MS, &lengths);
        let last_frame = 29. * 0.007;
        let ahead = shown.last().unwrap().1 - last_frame;
        assert!(
            (0.02..=0.028).contains(&ahead),
            "the extra frames stop 20 to 28 ms ahead of the game's last frame: {ahead} s"
        );
    }
}
