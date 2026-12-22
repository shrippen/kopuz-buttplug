//! Turns what the music sounds like into one drive value from 0 to 1.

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

pub struct Follower {
    follow: Follow,
    value: f32,
}

impl Follower {
    pub fn new(follow: Follow) -> Self {
        Follower { follow, value: 0.0 }
    }

    pub fn reset(&mut self) {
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
    pub fn feed(&mut self, samples: &[Sample]) -> f32 {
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

/// A level under this counts as silence for a device with a floor: a fade never
/// quite reaches 0, and the floor would hold the device running meanwhile.
const SILENCE: f32 = 0.02;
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
    pub fn step(self, level: f32, step_count: u32) -> u32 {
        let steps = step_count as f32;
        let level = level.clamp(0.0, 1.0);
        let floor = self.floor.clamp(0.0, self.cap);
        if floor > 0.0 && level < SILENCE {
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

    fn up_to(cap: f32) -> Span {
        Span { floor: 0.0, cap }
    }

    #[test]
    fn values_snap_to_a_devices_steps() {
        assert_eq!(up_to(1.0).step(0.5, 10), 5);
        assert_eq!(up_to(1.0).step(0.54, 10), 5);
        assert_eq!(up_to(1.0).step(0.56, 10), 6);
        assert_eq!(up_to(1.0).step(0.04, 10), 0);
        assert_eq!(up_to(1.0).step(2.0, 20), 20);
        assert_eq!(up_to(1.0).step(-1.0, 20), 0);
    }

    #[test]
    fn no_step_passes_the_cap_and_a_whole_one_is_reached() {
        for percent in 0..=100 {
            let cap = percent as f32 / 100.0;
            for steps in [1, 5, 10, 20, 100] {
                let step = up_to(cap).step(1.0, steps);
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
        assert_eq!(span.step(0.0, 100), 0);
        assert_eq!(span.step(SILENCE / 2.0, 100), 0);
        assert_eq!(span.step(SILENCE, 100), 21);
        assert_eq!(span.step(0.5, 100), 40);
        assert_eq!(span.step(1.0, 100), 60);
        for part in 2..=100 {
            let step = span.step(part as f32 / 100.0, 100);
            assert!((20..=60).contains(&step), "{part}: {step}");
        }
    }

    #[test]
    fn a_floor_is_reached_even_on_a_coarse_device() {
        let span = Span {
            floor: 0.05,
            cap: 1.0,
        };
        assert_eq!(span.step(SILENCE, 5), 1);
        assert_eq!(span.step(0.0, 5), 0);
    }

    #[test]
    fn the_cap_wins_over_a_higher_floor() {
        let span = Span {
            floor: 0.5,
            cap: 0.3,
        };
        assert_eq!(span.step(0.1, 100), 30);
        assert_eq!(span.step(1.0, 100), 30);
        let off = Span {
            floor: 0.5,
            cap: 0.0,
        };
        assert_eq!(off.step(1.0, 100), 0);
    }
}
