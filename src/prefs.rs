//! What the person set in the panel: the master switch and strength, what to
//! follow, and the same per device. Devices are known only once connected, but
//! the host replays settings right after opening, so they are kept by section
//! key whether or not that device is present.

use std::collections::BTreeMap;
use std::time::Duration;

use kopuz_plugin_sdk::SourceError;

use crate::follow::{Follow, MAX_DELAY};

/// Control keys of the plugin's own section (key "").
pub const ACTIVE: &str = "active";
pub const STRENGTH: &str = "strength";
pub const FOLLOW: &str = "follow";
pub const SCAN: &str = "scan";
pub const STATUS: &str = "status";

/// Control keys of a device's section; it shares `STATUS`.
pub const NOW: &str = "now";
pub const ENABLED: &str = "enabled";
pub const LIMIT: &str = "limit";
pub const MINIMUM: &str = "minimum";
pub const DELAY: &str = "delay";
pub const FOLLOWS: &str = "follows";
pub const TEST: &str = "test";

/// What `ENABLED` and `LIMIT` were called up to 0.1.1, when two devices of one
/// name had a section each (`Toy#0`, `Toy#1`). kopuz still replays them.
const OLD_ON: &str = "on";
const OLD_LIMIT: &str = STRENGTH;
const OLD_INDEX_MARK: char = '#';

const DEFAULT_MASTER: f32 = 0.5;
/// Sliders are in percent.
pub const PERCENT: f32 = 100.0;
/// The choice value of "Default": like the plugin-wide setting.
pub const LIKE_REST: &str = "";

/// What the engine does after a setting changed.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    StopAll,
    /// The device's section key.
    StopDevice(String),
    Scan,
    Test(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DevicePrefs {
    pub on: bool,
    /// A cap from 0 to 1, on top of the master.
    pub device_cap: f32,
    /// The least its motors run at while there is music, from 0 to 1.
    pub floor: f32,
    /// How long after the music it moves.
    pub delay: Duration,
    /// `None` follows the plugin's choice.
    pub follow: Option<Follow>,
}

impl Default for DevicePrefs {
    fn default() -> Self {
        DevicePrefs {
            on: true,
            device_cap: 1.0,
            floor: 0.0,
            delay: Duration::ZERO,
            follow: None,
        }
    }
}

/// What was set in one section; `None` was never set.
#[derive(Debug, Clone, Copy, Default)]
struct Stored {
    on: Option<bool>,
    device_cap: Option<f32>,
    floor: Option<f32>,
    delay: Option<Duration>,
    /// `Some(None)` is a picked "Default".
    follow: Option<Option<Follow>>,
    old_on: Option<bool>,
    old_cap: Option<f32>,
}

/// The name in an old section key: `Toy` for `Toy#1`.
fn old_name(section: &str) -> Option<&str> {
    let (name, index) = section.rsplit_once(OLD_INDEX_MARK)?;
    index.parse::<u32>().is_ok().then_some(name)
}

#[derive(Debug, Clone)]
pub struct Prefs {
    pub active: bool,
    pub master: f32,
    pub follow: Follow,
    devices: BTreeMap<String, Stored>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            active: true,
            master: DEFAULT_MASTER,
            follow: Follow::Level,
            devices: BTreeMap::new(),
        }
    }
}

fn invalid(why: &str) -> SourceError {
    SourceError::InvalidInput(why.to_string())
}

/// From this value up a switch counts as on; kopuz sends 0 or 1.
const SWITCH_ON: f32 = 0.5;

fn is_on(value: f32) -> bool {
    value >= SWITCH_ON
}

/// A slider's percent as a fraction.
fn fraction(value: f32) -> Result<f32, SourceError> {
    if !(0.0..=PERCENT).contains(&value) {
        return Err(invalid("a strength is from 0 to 100"));
    }
    Ok(value / PERCENT)
}

/// A slider's milliseconds as a delay.
fn delay_of(value: f32) -> Result<Duration, SourceError> {
    let longest = MAX_DELAY.as_millis() as f32;
    if !(0.0..=longest).contains(&value) {
        return Err(invalid(&format!("a delay is from 0 to {longest} ms")));
    }
    Ok(Duration::from_millis(value.round() as u64))
}

fn follow_of(text: &str) -> Result<Follow, SourceError> {
    Follow::from_key(text).ok_or_else(|| invalid("that is not something to follow"))
}

impl Prefs {
    /// The settings of the section `key`, which holds devices of `models`; the
    /// defaults for what was never set. A device given a name in Intiface gets a
    /// section of its own, and until something is set there, what was set under
    /// its model holds: a limit must not vanish with a new name. Of several
    /// models the most careful value holds.
    pub fn device(&self, key: &str, models: &[&str]) -> DevicePrefs {
        let own = self.section(key);
        let before: Vec<Stored> = models
            .iter()
            .filter(|model| **model != key)
            .map(|model| self.section(model))
            .collect();
        let before = || before.iter();
        let defaults = DevicePrefs::default();

        DevicePrefs {
            on: own
                .on
                .unwrap_or_else(|| before().all(|stored| stored.on.unwrap_or(defaults.on))),
            device_cap: own
                .device_cap
                .or_else(|| {
                    before()
                        .filter_map(|stored| stored.device_cap)
                        .reduce(f32::min)
                })
                .unwrap_or(defaults.device_cap),
            floor: own
                .floor
                .or_else(|| {
                    before()
                        .map(|stored| stored.floor.unwrap_or(defaults.floor))
                        .reduce(f32::min)
                })
                .unwrap_or(defaults.floor),
            delay: own
                .delay
                .or_else(|| before().find_map(|stored| stored.delay))
                .unwrap_or(defaults.delay),
            follow: own
                .follow
                .or_else(|| before().find_map(|stored| stored.follow))
                .unwrap_or(defaults.follow),
        }
    }

    /// What was set in the section `key`. Where only values from 0.1.1 or older
    /// are there, the most careful of them holds, as nothing tells which of two
    /// devices of one name an old value was for: off beats on, and the lowest
    /// limit wins.
    fn section(&self, key: &str) -> Stored {
        let own = self.devices.get(key).copied().unwrap_or_default();
        let old = || {
            self.devices
                .iter()
                .filter(|(section, _)| *section == key || old_name(section) == Some(key))
                .map(|(_, stored)| stored)
        };

        Stored {
            on: own.on.or_else(|| {
                old()
                    .filter_map(|stored| stored.old_on)
                    .reduce(|all, on| all && on)
            }),
            device_cap: own
                .device_cap
                .or_else(|| old().filter_map(|stored| stored.old_cap).reduce(f32::min)),
            follow: own
                .follow
                .or_else(|| old().find_map(|stored| stored.follow)),
            ..own
        }
    }

    /// What a device follows: its own choice, else the plugin's.
    pub fn follows(&self, key: &str, models: &[&str]) -> Follow {
        self.device(key, models).follow.unwrap_or(self.follow)
    }

    /// Takes a change from the panel. Any section but the plugin's own is
    /// taken as a device's, present or not.
    pub fn act(
        &mut self,
        section: &str,
        control: &str,
        value: f32,
        text: &str,
    ) -> Result<Action, SourceError> {
        match section.is_empty() {
            true => self.act_plugin(control, value, text),
            false => self.act_device(section, control, value, text),
        }
    }

    fn act_plugin(&mut self, control: &str, value: f32, text: &str) -> Result<Action, SourceError> {
        match control {
            ACTIVE => {
                self.active = is_on(value);
                Ok(match self.active {
                    true => Action::Nothing,
                    false => Action::StopAll,
                })
            }
            STRENGTH => {
                self.master = fraction(value)?;
                Ok(Action::Nothing)
            }
            FOLLOW => {
                self.follow = follow_of(text)?;
                Ok(Action::Nothing)
            }
            SCAN => Ok(Action::Scan),
            _ => Err(invalid("there is no such control")),
        }
    }

    fn act_device(
        &mut self,
        section: &str,
        control: &str,
        value: f32,
        text: &str,
    ) -> Result<Action, SourceError> {
        if control == TEST {
            return Ok(Action::Test(section.to_string()));
        }

        // Kept only once the value is known to be good.
        let mut device = self.devices.get(section).copied().unwrap_or_default();
        device.set(control, value, text)?;
        self.devices.insert(section.to_string(), device);
        Ok(match (control, device.on) {
            (ENABLED, Some(false)) => Action::StopDevice(section.to_string()),
            _ => Action::Nothing,
        })
    }
}

impl Stored {
    fn set(&mut self, control: &str, value: f32, text: &str) -> Result<(), SourceError> {
        match control {
            ENABLED => self.on = Some(is_on(value)),
            LIMIT => self.device_cap = Some(fraction(value)?),
            MINIMUM => self.floor = Some(fraction(value)?),
            DELAY => self.delay = Some(delay_of(value)?),
            OLD_ON => self.old_on = Some(is_on(value)),
            OLD_LIMIT => self.old_cap = Some(fraction(value)?),
            FOLLOWS => {
                self.follow = Some(match text {
                    LIKE_REST => None,
                    _ => Some(follow_of(text)?),
                })
            }
            _ => return Err(invalid("there is no such control")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_on_half_strength_and_the_loudness() {
        let prefs = Prefs::default();
        assert!(prefs.active);
        assert_eq!(prefs.master, 0.5);
        assert_eq!(prefs.follows("any", &[]), Follow::Level);
        assert_eq!(prefs.device("any", &[]), DevicePrefs::default());
    }

    #[test]
    fn a_device_setting_is_kept_before_the_device_exists() {
        let mut prefs = Prefs::default();
        prefs.act("Toy", LIMIT, 40.0, "").unwrap();
        prefs.act("Toy", FOLLOWS, 0.0, "beat").unwrap();
        assert_eq!(prefs.device("Toy", &[]).device_cap, 0.4);
        assert_eq!(prefs.follows("Toy", &[]), Follow::Beat);
        assert_eq!(prefs.follows("Other", &[]), Follow::Level);

        prefs.act("Toy", FOLLOWS, 0.0, LIKE_REST).unwrap();
        assert_eq!(prefs.follows("Toy", &[]), Follow::Level);
    }

    #[test]
    fn switching_off_asks_for_a_stop() {
        let mut prefs = Prefs::default();
        assert_eq!(prefs.act("", ACTIVE, 0.0, "").unwrap(), Action::StopAll);
        assert_eq!(
            prefs.act("Toy", ENABLED, 0.0, "").unwrap(),
            Action::StopDevice("Toy".into())
        );
        assert_eq!(prefs.act("Toy", ENABLED, 1.0, "").unwrap(), Action::Nothing);
        assert_eq!(prefs.act("", SCAN, 0.0, "").unwrap(), Action::Scan);
        assert_eq!(
            prefs.act("Toy", TEST, 0.0, "").unwrap(),
            Action::Test("Toy".into())
        );
    }

    #[test]
    fn old_values_carry_over_and_the_most_careful_wins() {
        let mut prefs = Prefs::default();
        prefs.act("Toy", OLD_LIMIT, 60.0, "").unwrap();
        prefs.act("Toy#0", OLD_LIMIT, 20.0, "").unwrap();
        prefs.act("Toy#1", OLD_LIMIT, 80.0, "").unwrap();
        prefs.act("Toy", OLD_ON, 1.0, "").unwrap();
        prefs.act("Toy#1", OLD_ON, 0.0, "").unwrap();
        prefs.act("Toy#1", FOLLOWS, 0.0, "beat").unwrap();
        prefs.act("Toys#1", OLD_LIMIT, 5.0, "").unwrap();
        prefs.act("Toy#x", OLD_LIMIT, 5.0, "").unwrap();

        let toy = prefs.device("Toy", &[]);
        assert_eq!(toy.device_cap, 0.2);
        assert!(!toy.on);
        assert_eq!(toy.follow, Some(Follow::Beat));
    }

    #[test]
    fn a_new_value_replaces_the_old_ones_whatever_the_replay_order() {
        let new = [(LIMIT, 70.0, ""), (ENABLED, 1.0, ""), (FOLLOWS, 0.0, "")];
        let old = [(OLD_LIMIT, 20.0, ""), (OLD_ON, 0.0, "")];
        for new_first in [true, false] {
            let mut prefs = Prefs::default();
            let mut acts: Vec<_> = new.map(|act| ("Toy", act)).to_vec();
            acts.extend(old.map(|act| ("Toy#0", act)));
            acts.push(("Toy#0", (FOLLOWS, 0.0, "beat")));
            if !new_first {
                acts.reverse();
            }
            for (section, (control, value, text)) in acts {
                prefs.act(section, control, value, text).unwrap();
            }

            let toy = prefs.device("Toy", &[]);
            assert_eq!(toy.device_cap, 0.7);
            assert!(toy.on);
            assert_eq!(toy.follow, None);
        }
    }

    #[test]
    fn a_name_that_looks_like_an_old_key_keeps_its_own_settings() {
        let mut prefs = Prefs::default();
        prefs.act("Toy#2", LIMIT, 30.0, "").unwrap();
        assert_eq!(prefs.device("Toy#2", &[]).device_cap, 0.3);
        assert_eq!(prefs.device("Toy", &[]).device_cap, 1.0);
    }

    #[test]
    fn a_named_device_goes_by_its_models_settings_until_it_has_its_own() {
        let mut prefs = Prefs::default();
        prefs.act("Toy", LIMIT, 20.0, "").unwrap();
        prefs.act("Toy", MINIMUM, 10.0, "").unwrap();
        prefs.act("Toy", DELAY, 100.0, "").unwrap();
        prefs.act("Toy", FOLLOWS, 0.0, "beat").unwrap();
        prefs.act("Toy#1", OLD_ON, 0.0, "").unwrap();
        assert_eq!(
            prefs.device("Left", &["Toy"]),
            prefs.device("Toy", &["Toy"])
        );
        assert!(!prefs.device("Left", &["Toy"]).on);

        prefs.act("Left", LIMIT, 60.0, "").unwrap();
        prefs.act("Left", ENABLED, 1.0, "").unwrap();
        let left = prefs.device("Left", &["Toy"]);
        assert_eq!(left.device_cap, 0.6);
        assert!(left.on);
        assert_eq!(left.follow, Some(Follow::Beat));
        assert_eq!(prefs.device("Toy", &["Toy"]).device_cap, 0.2);
    }

    #[test]
    fn of_several_models_under_one_name_the_most_careful_value_holds() {
        let mut prefs = Prefs::default();
        prefs.act("Toy", LIMIT, 20.0, "").unwrap();
        prefs.act("Toy", MINIMUM, 10.0, "").unwrap();
        prefs.act("Other", LIMIT, 70.0, "").unwrap();
        prefs.act("Other", ENABLED, 0.0, "").unwrap();

        let left = prefs.device("Left", &["Other", "Toy"]);
        assert_eq!(left.device_cap, 0.2);
        assert_eq!(left.floor, 0.0);
        assert!(!left.on);
    }

    #[test]
    fn bad_values_are_refused_and_change_nothing() {
        let mut prefs = Prefs::default();
        for (section, control, value, text) in [
            ("", STRENGTH, 101.0, ""),
            ("", STRENGTH, -1.0, ""),
            ("", STRENGTH, f32::NAN, ""),
            ("", FOLLOW, 0.0, "bogus"),
            ("", FOLLOW, 0.0, LIKE_REST),
            ("", "nope", 0.0, ""),
            ("", NOW, 0.0, ""),
            ("Toy", LIMIT, 120.0, ""),
            ("Toy", OLD_LIMIT, 120.0, ""),
            ("Toy", MINIMUM, 120.0, ""),
            ("Toy", DELAY, 501.0, ""),
            ("Toy", DELAY, -1.0, ""),
            ("Toy", DELAY, f32::NAN, ""),
            ("Toy", FOLLOWS, 0.0, "bogus"),
            ("Toy", "nope", 0.0, ""),
            ("Toy", STATUS, 0.0, ""),
        ] {
            let got = prefs.act(section, control, value, text);
            assert!(
                matches!(got, Err(SourceError::InvalidInput(_))),
                "{section}/{control}: {got:?}"
            );
        }
        assert_eq!(prefs.master, DEFAULT_MASTER);
        assert_eq!(prefs.device("Toy", &[]), DevicePrefs::default());
    }
}
