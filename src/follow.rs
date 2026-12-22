//! Turns what the music sounds like into one drive value from 0 to 1, now or
//! a moment later.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What the plugin keeps of an audio frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub level: f32,
    pub low: f32,
    pub beat: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    Level,
    Low,
    Beat,
}

impl Follow {
    /// Every mode: one missing here is neither offered nor followed.
    pub const ALL: [Follow; 3] = [Follow::Level, Follow::Low, Follow::Beat];

    /// What a choice control carries for it.
    pub fn key(self) -> &'static str {
        match self {
            Follow::Level => "level",
            Follow::Low => "low",
            Follow::Beat => "beat",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Follow::Level => "Loudness",
            Follow::Low => "Bass",
            Follow::Beat => "Beat",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Follow::ALL.into_iter().find(|follow| follow.key() == key)
    }
}

/// An RMS of music rarely passes 0.3, so it is scaled up to fill the range.
const LEVEL_GAIN: f32 = 3.0;
/// Share of the gap to a louder frame closed per frame: fast attack.
const ATTACK: f32 = 0.6;
/// Share of the gap to a quieter frame closed per frame: about 250 ms to fade.
const RELEASE: f32 = 0.08;
/// A beat's pulse falls to nothing over about 250 ms.
const BEAT_DECAY: f32 = 0.08;

struct Follower {
    follow: Follow,
    value: f32,
}

impl Follower {
    fn new(follow: Follow) -> Self {
        Follower { follow, value: 0.0 }
    }

    fn reset(&mut self) {
        self.value = 0.0;
    }

    fn step(&mut self, sample: &Sample) {
        let input = match self.follow {
            Follow::Level => (sample.level * LEVEL_GAIN).clamp(0.0, 1.0),
            Follow::Low => (sample.low * LEVEL_GAIN).clamp(0.0, 1.0),
            Follow::Beat => {
                self.value = if sample.beat {
                    1.0
                } else {
                    (self.value - BEAT_DECAY).max(0.0)
                };
                return;
            }
        };
        let rate = if input > self.value { ATTACK } else { RELEASE };
        self.value += (input - self.value) * rate;
    }

    /// Takes the frames since the last call; returns the drive. No
    /// frames count as one silent one, so the value still fades.
    fn feed(&mut self, samples: &[Sample]) -> f32 {
        match samples.is_empty() {
            true => self.step(&Sample::default()),
            false => samples.iter().for_each(|sample| self.step(sample)),
        }
        self.value
    }
}

/// How many modes there are.
const MODES: usize = Follow::ALL.len();

/// One follower per mode, in the order of `Follow::ALL`, so each device can
/// follow its own.
pub struct Followers([Follower; MODES]);

/// What each mode drives at, from 0 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Levels {
    /// Each mode with its value.
    values: [(Follow, f32); MODES],
    /// Whether a beat came in the frames just fed.
    hit: bool,
}

impl Levels {
    pub fn hit(&self) -> bool {
        self.hit
    }

    pub fn get(&self, follow: Follow) -> f32 {
        self.values
            .iter()
            .find_map(|(held, value)| (*held == follow).then_some(*value))
            .unwrap_or(0.0)
    }
}

impl Default for Followers {
    fn default() -> Self {
        Followers(Follow::ALL.map(Follower::new))
    }
}

impl Followers {
    pub fn feed(&mut self, samples: &[Sample]) -> Levels {
        Levels {
            values: self
                .0
                .each_mut()
                .map(|follower| (follower.follow, follower.feed(samples))),
            hit: samples.iter().any(|sample| sample.beat),
        }
    }

    pub fn reset(&mut self) {
        self.0.iter_mut().for_each(Follower::reset);
    }
}

/// The longest a device can be set to lag behind.
pub const MAX_DELAY: Duration = Duration::from_millis(500);
/// Half the time between two audio calls: levels come only once per call, so
/// one this much too young is the closest there is.
const HALF_CALL: Duration = Duration::from_millis(25);

/// What the music gave lately, for devices that follow it with a delay.
#[derive(Debug, Default)]
pub struct Trail {
    /// Oldest first; at most one that every device was past a call ago.
    past: VecDeque<(Instant, Levels)>,
    /// When the last call came, and the one before it.
    now: Option<Instant>,
    before: Option<Instant>,
    /// Since when no music has come, but for the time it was held up.
    quiet_since: Option<Instant>,
}

impl Trail {
    pub fn push(&mut self, now: Instant, levels: Levels) {
        self.before = self.now.replace(now);
        self.quiet_since = Some(now);
        self.past.push_back((now, levels));

        let Some(before) = self.before else {
            return;
        };
        while let Some((second, _)) = self.past.get(1) {
            if before.duration_since(*second) < MAX_DELAY {
                break;
            }
            self.past.pop_front();
        }
    }

    /// What the music gave `delay` ago; `None` while it is not that old. A beat
    /// counts in the one call in which it comes of age, so none is lost or
    /// felt twice.
    pub fn at(&self, delay: Duration) -> Option<Levels> {
        let now = self.now?;
        let delay = delay.saturating_sub(HALF_CALL);
        let due = |at: Instant, call: Instant| {
            call.checked_duration_since(at)
                .is_some_and(|age| age >= delay)
        };

        let ripe = || self.past.iter().filter(|(at, _)| due(*at, now));
        let hit = ripe()
            .filter(|(at, _)| self.before.is_none_or(|before| !due(*at, before)))
            .any(|(_, levels)| levels.hit);
        ripe()
            .next_back()
            .map(|(_, levels)| Levels { hit, ..*levels })
    }

    /// Whether music came once and none has for `wait`.
    pub fn ran_dry(&self, now: Instant, wait: Duration) -> bool {
        self.quiet_since
            .is_some_and(|since| now.duration_since(since) >= wait)
    }

    /// Leaves out `held`, a time in which the plugin itself let no music in.
    pub fn excuse(&mut self, held: Duration) {
        self.quiet_since = self.quiet_since.map(|since| since + held);
    }

    /// Forgets everything, so nothing from before is felt later.
    pub fn clear(&mut self) {
        *self = Trail::default();
    }
}

/// A level under this counts as silence for a device with a floor: a fade never
/// quite reaches 0, and the floor would hold the device running meanwhile.
const SILENCE: f32 = 0.02;
/// A level this high starts it again. The gap keeps quiet music around one
/// threshold from switching it between the floor and off.
const START: f32 = 0.04;
/// Room for f32 noise when a strength is cut to whole steps.
const STEP_SLACK: f32 = 0.001;

/// The strengths a device moves between, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// The least it runs at while there is music; 0 for none.
    pub floor: f32,
    /// The most it ever runs at. It wins over a higher floor.
    pub cap: f32,
}

impl Span {
    /// `level` (0 to 1) as whole steps of a device with `step_count` steps:
    /// 0 stays 0, the rest is spread from the floor to the cap. With a floor
    /// of 0.2 and a cap of 0.6, a level of 0.5 is 0.4: step 4 of 10. No step
    /// passes the cap, so a cap below the first step keeps the device still.
    /// `before` is the step it is at: a floor holds a running device longer
    /// than it starts a still one.
    pub fn step(self, level: f32, step_count: u32, before: u32) -> u32 {
        let steps = step_count as f32;
        let level = level.clamp(0.0, 1.0);
        let floor = self.floor.clamp(0.0, self.cap);
        let audible = if before > 0 { SILENCE } else { START };
        if floor > 0.0 && level < audible {
            return 0;
        }

        let lowest = (floor * steps - STEP_SLACK).ceil() as u32;
        let highest = (self.cap * steps + STEP_SLACK).floor() as u32;
        let wanted = (floor + level * (self.cap - floor)) * steps;
        (wanted.round() as u32).max(lowest).min(highest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud(level: f32) -> Sample {
        Sample {
            level,
            low: level,
            beat: false,
        }
    }

    #[test]
    fn the_level_rises_fast_and_falls_slowly() {
        let mut follower = Follower::new(Follow::Level);
        let up = follower.feed(&[loud(0.3), loud(0.3)]);
        assert!(up > 0.7, "attack was {up}");

        let down = follower.feed(&[loud(0.0)]);
        assert!(down > 0.7 * up, "release was {down}");
        assert!(follower.feed(&[]) < down);
    }

    #[test]
    fn the_bass_ignores_the_overall_level() {
        let mut follower = Follower::new(Follow::Low);
        let quiet_bass = Sample {
            level: 0.9,
            low: 0.0,
            beat: false,
        };
        assert_eq!(follower.feed(&[quiet_bass]), 0.0);
        assert!(follower.feed(&[loud(0.3)]) > 0.5);
    }

    #[test]
    fn a_beat_pulses_to_full_and_fades_in_about_250_ms() {
        let mut follower = Follower::new(Follow::Beat);
        let beat = Sample {
            level: 0.0,
            low: 0.0,
            beat: true,
        };
        assert_eq!(follower.feed(&[beat]), 1.0);

        let mut frames = 0;
        while follower.feed(&[Sample::default()]) > 0.0 {
            frames += 1;
        }
        assert!((10..=14).contains(&frames), "faded after {frames} frames");
    }

    #[test]
    fn a_follow_mode_round_trips_through_its_key() {
        for follow in Follow::ALL {
            assert_eq!(Follow::from_key(follow.key()), Some(follow));
        }
        assert_eq!(Follow::from_key(""), None);
        assert_eq!(Follow::from_key("bogus"), None);
    }

    #[test]
    fn every_mode_follows_at_once() {
        let mut followers = Followers::default();
        let beat = Sample {
            level: 0.0,
            low: 0.3,
            beat: true,
        };
        let levels = followers.feed(&[beat]);
        assert_eq!(levels.get(Follow::Beat), 1.0);
        assert!(levels.hit());
        assert!(!followers.feed(&[]).hit());
        assert_eq!(levels.get(Follow::Level), 0.0);
        assert!(levels.get(Follow::Low) > 0.4);
        followers.reset();
        assert_eq!(followers.feed(&[]).get(Follow::Beat), 0.0);
    }

    #[test]
    fn a_reset_silences_every_mode() {
        let mut followers = Followers::default();
        let all = Sample {
            level: 1.0,
            low: 1.0,
            beat: true,
        };
        let levels = followers.feed(&[all]);
        assert!(Follow::ALL.iter().all(|follow| levels.get(*follow) > 0.0));

        followers.reset();
        let levels = followers.feed(&[]);
        assert!(Follow::ALL.iter().all(|follow| levels.get(*follow) == 0.0));
    }

    /// A trail fed every 50 ms, each call with its number as the level in
    /// hundredths and a beat in call `beat`; what a device `delay` behind gets.
    fn follow_behind(delay: Duration, calls: u32, beat: u32) -> Vec<Option<(f32, bool)>> {
        let start = Instant::now();
        let mut trail = Trail::default();
        (0..calls)
            .map(|call| {
                let levels = Levels {
                    values: Follow::ALL.map(|follow| (follow, call as f32 / 100.0)),
                    hit: call == beat,
                };
                trail.push(start + Duration::from_millis(50) * call, levels);
                trail
                    .at(delay)
                    .map(|levels| (levels.get(Follow::Level), levels.hit()))
            })
            .collect()
    }

    #[test]
    fn values_and_beats_come_later_by_the_delay() {
        for late in 0..=10 {
            let delay = Duration::from_millis(50) * late;
            let felt = follow_behind(delay, 30, 4);
            for (call, felt) in felt.into_iter().enumerate() {
                let expected = (call as u32)
                    .checked_sub(late)
                    .map(|from| (from as f32 / 100.0, from == 4));
                assert_eq!(felt, expected, "{delay:?}, call {call}");
            }
        }
    }

    #[test]
    fn a_beat_is_felt_once_when_calls_come_unevenly() {
        let start = Instant::now();
        for delay in [0, 50, 100, 150, 300, 500] {
            let mut trail = Trail::default();
            let mut hits = 0;
            for (call, at) in [0, 50, 170, 175, 180, 290, 400, 410, 600, 700, 900]
                .into_iter()
                .enumerate()
            {
                let levels = Levels {
                    values: Follow::ALL.map(|follow| (follow, 0.5)),
                    hit: call == 2,
                };
                trail.push(start + Duration::from_millis(at), levels);
                let felt = trail.at(Duration::from_millis(delay));
                hits += u32::from(felt.is_some_and(|levels| levels.hit()));
            }
            assert_eq!(hits, 1, "{delay} ms");
        }
    }

    #[test]
    fn a_cleared_trail_holds_nothing_back() {
        let mut trail = Trail::default();
        let start = Instant::now();
        assert!(!trail.ran_dry(start, Duration::ZERO));
        trail.push(start, Followers::default().feed(&[loud(1.0)]));
        assert!(trail.ran_dry(start + MAX_DELAY, MAX_DELAY));

        trail.clear();
        assert!(trail.at(Duration::ZERO).is_none());
        assert!(!trail.ran_dry(start + MAX_DELAY, MAX_DELAY));
    }

    fn up_to(cap: f32) -> Span {
        Span { floor: 0.0, cap }
    }

    #[test]
    fn values_snap_to_a_devices_steps() {
        assert_eq!(up_to(1.0).step(0.5, 10, 0), 5);
        assert_eq!(up_to(1.0).step(0.54, 10, 0), 5);
        assert_eq!(up_to(1.0).step(0.56, 10, 0), 6);
        assert_eq!(up_to(1.0).step(0.04, 10, 0), 0);
        assert_eq!(up_to(1.0).step(2.0, 20, 0), 20);
        assert_eq!(up_to(1.0).step(-1.0, 20, 0), 0);
    }

    #[test]
    fn no_step_passes_the_cap_and_a_whole_one_is_reached() {
        for percent in 0..=100 {
            let cap = percent as f32 / 100.0;
            for steps in [1, 5, 10, 20, 100] {
                let step = up_to(cap).step(1.0, steps, 0);
                assert_eq!(step, percent * steps / 100, "{percent} % of {steps}");
            }
        }
    }

    #[test]
    fn a_floor_lifts_quiet_music_and_leaves_silence_at_0() {
        let span = Span {
            floor: 0.2,
            cap: 0.6,
        };
        assert_eq!(span.step(0.0, 100, 0), 0);
        assert_eq!(span.step(SILENCE / 2.0, 100, 20), 0);
        // Between the thresholds it stays as it is, running or still.
        assert_eq!(span.step(SILENCE, 100, 20), 21);
        assert_eq!(span.step(SILENCE, 100, 0), 0);
        assert_eq!(span.step(START, 100, 0), 22);
        assert_eq!(span.step(0.5, 100, 0), 40);
        assert_eq!(span.step(1.0, 100, 0), 60);
        for part in 2..=100 {
            let step = span.step(part as f32 / 100.0, 100, 20);
            assert!((20..=60).contains(&step), "{part}: {step}");
        }
    }

    #[test]
    fn a_floor_is_reached_even_on_a_coarse_device() {
        let span = Span {
            floor: 0.05,
            cap: 1.0,
        };
        assert_eq!(span.step(START, 5, 0), 1);
        assert_eq!(span.step(0.0, 5, 0), 0);
    }

    #[test]
    fn the_cap_wins_over_a_higher_floor() {
        let span = Span {
            floor: 0.5,
            cap: 0.3,
        };
        assert_eq!(span.step(0.1, 100, 0), 30);
        assert_eq!(span.step(1.0, 100, 0), 30);
        let off = Span {
            floor: 0.5,
            cap: 0.0,
        };
        assert_eq!(off.step(1.0, 100, 0), 0);
    }
}
