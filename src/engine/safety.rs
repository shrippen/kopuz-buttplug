//! What must hold for every device whatever happens: no strength past its
//! limit, and no device left running.

use super::*;

use crate::prefs;
use crate::testkit::{
    COARSE, COARSE_NAME, DEVICE, Heard, Scripted, TWIN, TWIN_INDEX, Tap, VIBRATOR, kinds,
};
use std::thread::sleep;

/// Longer than the timing gap of the test devices.
const GAP: Duration = Duration::from_millis(110);
/// Calls until a level has settled at its loudest.
const SETTLE: u32 = 6;
/// Calls until a full level has faded to silence.
const FADE: u32 = 60;

type TestEngine = Engine<Scripted>;

/// An engine at full strength following the loudness, with `devices` listed.
fn engine_with(devices: &[&'static str]) -> (TestEngine, Tap) {
    let tap = Tap::default();
    let endpoint = Endpoint::parse("ws://127.0.0.1:1").unwrap();
    let connector = Scripted {
        tap: tap.clone(),
        devices: devices.to_vec(),
    };
    let mut engine = Engine::new(connector, endpoint);
    engine.act("", prefs::STRENGTH, 100.0, "").unwrap();
    engine.act("", prefs::FOLLOW, 0.0, "level").unwrap();
    (engine, tap)
}

fn loud() -> [Sample; 1] {
    [Sample {
        level: 1.0,
        low: 1.0,
        beat: false,
    }]
}

/// Plays loud music until every device had time to reach its strength.
fn play(engine: &mut TestEngine) {
    for _ in 0..SETTLE {
        engine.audio(&loud());
    }
    sleep(GAP);
    engine.audio(&loud());
}

/// The strongest scalar sent to `device`; `None` when none was.
fn strongest(heard: &[Heard], device: u32) -> Option<f64> {
    heard
        .iter()
        .filter(|(kind, body)| kind == "ScalarCmd" && body["DeviceIndex"] == device)
        .flat_map(|(_, body)| body["Scalars"].as_array().unwrap())
        .map(|scalar| scalar["Scalar"].as_f64().unwrap())
        .reduce(f64::max)
}

#[test]
fn a_limit_holds_when_a_second_device_of_that_name_joins() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::LIMIT, 20.0, "").unwrap();
    play(&mut engine);
    assert_eq!(strongest(&tap.heard(), 0), Some(0.2));

    tap.add_device(TWIN);
    engine.act("", prefs::STRENGTH, 95.0, "").unwrap();
    sleep(GAP);
    play(&mut engine);
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), Some(0.19));
    assert_eq!(strongest(&heard, TWIN_INDEX), Some(0.19));
}

#[test]
fn a_limit_holds_when_the_first_of_two_equal_devices_leaves() {
    let (mut engine, tap) = engine_with(&[DEVICE, TWIN]);
    engine.act(VIBRATOR, prefs::LIMIT, 20.0, "").unwrap();
    play(&mut engine);
    tap.heard();

    tap.remove_device(0);
    engine.act("", prefs::STRENGTH, 95.0, "").unwrap();
    sleep(GAP);
    play(&mut engine);
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), None);
    assert_eq!(strongest(&heard, TWIN_INDEX), Some(0.19));
}

#[test]
fn two_equal_devices_are_switched_off_and_tested_together() {
    let (mut engine, tap) = engine_with(&[DEVICE, TWIN]);
    play(&mut engine);
    tap.heard();

    engine.act(VIBRATOR, prefs::TEST, 0.0, "").unwrap();
    let heard = tap.heard();
    let stops = ["StopDeviceCmd", "StopDeviceCmd"];
    assert_eq!(kinds(&heard)[kinds(&heard).len() - 2..], stops);

    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    let heard = tap.heard();
    assert_eq!(kinds(&heard), stops);
    assert_eq!(heard[0].1["DeviceIndex"], 0);
    assert_eq!(heard[1].1["DeviceIndex"], TWIN_INDEX);

    sleep(GAP);
    play(&mut engine);
    assert!(tap.heard().is_empty());
}

#[test]
fn limits_set_in_an_older_version_hold_for_both_equal_devices() {
    let (mut engine, tap) = engine_with(&[DEVICE, TWIN]);
    // As kopuz replays what 0.1.1 had stored.
    engine
        .act("Simulated 2-Motor Vibrator#0", "strength", 80.0, "")
        .unwrap();
    engine
        .act("Simulated 2-Motor Vibrator#7", "strength", 30.0, "")
        .unwrap();

    play(&mut engine);
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), Some(0.3));
    assert_eq!(strongest(&heard, TWIN_INDEX), Some(0.3));
}

#[test]
fn rounding_to_a_coarse_device_never_passes_the_limit() {
    let (mut engine, tap) = engine_with(&[COARSE]);
    // 35 % of five steps is 1.75 steps: one is within the limit, two are not.
    engine.act(COARSE_NAME, prefs::LIMIT, 35.0, "").unwrap();
    play(&mut engine);
    assert_eq!(strongest(&tap.heard(), 3), Some(0.2));
}

#[test]
fn a_minimum_never_lifts_a_device_past_its_limit_or_out_of_silence() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::MINIMUM, 80.0, "").unwrap();
    engine.act(VIBRATOR, prefs::LIMIT, 30.0, "").unwrap();
    play(&mut engine);
    assert_eq!(strongest(&tap.heard(), 0), Some(0.3));

    // The music fades to silence without a pause.
    for _ in 0..FADE {
        engine.audio(&[Sample::default()]);
    }
    sleep(GAP);
    engine.audio(&[Sample::default()]);
    let heard = tap.heard();
    assert_eq!(heard.last().unwrap().1["Scalars"][0]["Scalar"], 0.0);
}
