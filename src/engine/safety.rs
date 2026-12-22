//! What must hold for every device whatever happens: no strength past its
//! limit, and no device left running.

use super::*;

use crate::prefs;
use crate::testkit::{
    COARSE, COARSE_NAME, DEVICE, Heard, NAMED, NAMED_INDEX, NAMED_KEY, NAMESAKE, NAMESAKE_INDEX,
    NORA, NORA_NAME, ROTATOR, ROTATOR_NAME, Scripted, TWIN, TWIN_INDEX, Tap, VIBRATOR, kinds,
    scripted_engine,
};
use std::thread::sleep;

/// Longer than the timing gap of the test devices.
const GAP: Duration = Duration::from_millis(110);
/// About the time between two audio calls.
const CALL: Duration = Duration::from_millis(50);
/// Calls until a level has settled at its loudest.
const SETTLE: u32 = 6;
/// Calls until a full level has faded to silence.
const FADE: u32 = 60;

type TestEngine = Engine<Scripted>;

/// An engine at full strength following the loudness, on `devices`.
fn engine_with(devices: &[&'static str]) -> (TestEngine, Tap) {
    scripted_engine(devices, "level", 100.0)
}

const LOUD: Sample = Sample {
    level: 1.0,
    low: 1.0,
    beat: false,
};

/// Plays loud music until every device had time to reach its strength.
fn play(engine: &mut TestEngine) {
    for _ in 0..SETTLE {
        engine.audio(&[LOUD]);
    }
    sleep(GAP);
    engine.audio(&[LOUD]);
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
fn a_rotating_device_keeps_its_limit_and_stops_like_the_others() {
    let (mut engine, tap) = engine_with(&[ROTATOR]);
    engine.act(ROTATOR_NAME, prefs::LIMIT, 35.0, "").unwrap();
    engine.act(ROTATOR_NAME, prefs::MINIMUM, 50.0, "").unwrap();
    play(&mut engine);
    let heard = tap.heard();
    let (kind, last) = heard.last().unwrap();
    assert_eq!(kind, "RotateCmd");
    assert_eq!(last["Rotations"][0]["Speed"], 0.35);
    assert_eq!(
        last["Rotations"][1]["Speed"], 0.3,
        "ten steps, 3.5 cut to 3"
    );

    engine.act(ROTATOR_NAME, prefs::TEST, 0.0, "").unwrap();
    let heard = tap.heard();
    assert_eq!(kinds(&heard).last(), Some(&"StopDeviceCmd"));

    // The test stopped it, so the music starts it anew; then a pause.
    sleep(GAP);
    play(&mut engine);
    assert_eq!(kinds(&tap.heard()), ["RotateCmd"]);
    engine.halt();
    engine.audio(&[LOUD]);
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
}

#[test]
fn a_vibrator_that_also_rotates_keeps_one_limit_for_both_motors() {
    let (mut engine, tap) = engine_with(&[NORA]);
    engine.act(NORA_NAME, prefs::LIMIT, 35.0, "").unwrap();
    play(&mut engine);
    let heard = tap.heard();
    let last = |kind: &str| &heard.iter().rfind(|(held, _)| held == kind).unwrap().1;
    assert_eq!(last("ScalarCmd")["Scalars"][0]["Scalar"], 0.35);
    assert_eq!(last("RotateCmd")["Rotations"][0]["Speed"], 0.35);

    engine.halt();
    engine.audio(&[LOUD]);
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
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

/// The delay of a device whose values are still to come in the tests below.
const LATE_MS: f32 = 300.0;

/// An engine with one device on a delay, running, and louder music held back
/// for it: a level of about 0.2 is felt, a full one is not yet.
fn engine_holding_back() -> (TestEngine, Tap) {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::DELAY, LATE_MS, "").unwrap();

    let soft = [Sample {
        level: 0.1,
        ..Sample::default()
    }];
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(LATE_MS as u64) + GAP {
        engine.audio(&soft);
        sleep(CALL);
    }
    engine.audio(&[LOUD]);

    let felt = strongest(&tap.heard(), 0).expect("the device runs");
    assert!(felt < 0.4, "the loud music is felt already: {felt}");
    (engine, tap)
}

/// Goes on with `music` until what was held back would have come; the device
/// may not run.
fn assert_stays_still(engine: &mut TestEngine, tap: &Tap, music: Sample) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(LATE_MS as u64) + GAP {
        engine.audio(&[music]);
        engine.tick();
        engine.panel();
        sleep(CALL);
    }
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), None, "{heard:?}");
}

#[test]
fn a_delayed_device_follows_by_its_delay() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::DELAY, LATE_MS, "").unwrap();

    let start = Instant::now();
    while strongest(&tap.heard(), 0).is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "never came");
        engine.audio(&[LOUD]);
        sleep(Duration::from_millis(5));
    }
    let late = start.elapsed().as_millis();
    assert!((275..400).contains(&late), "came after {late} ms");
}

#[test]
fn a_pause_stops_at_once_whatever_is_held_back() {
    let (mut engine, tap) = engine_holding_back();
    engine.halt();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);

    // What kopuz still had queued changes nothing.
    assert_stays_still(&mut engine, &tap, LOUD);
}

#[test]
fn music_still_queued_at_a_pause_does_not_start_a_device_again() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    play(&mut engine);
    tap.heard();

    engine.halt();
    sleep(GAP);
    engine.audio(&[LOUD]);
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
}

#[test]
fn after_a_pause_only_new_music_is_felt() {
    let (mut engine, tap) = engine_holding_back();
    engine.halt();
    tap.heard();

    engine.resume();
    sleep(GAP);
    engine.audio(&[LOUD]);
    assert_eq!(strongest(&tap.heard(), 0), None, "nothing is due yet");
}

#[test]
fn the_end_of_a_track_stops_at_once_whatever_is_held_back() {
    let (mut engine, tap) = engine_holding_back();
    engine.next_track();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
    assert_stays_still(&mut engine, &tap, Sample::default());
}

#[test]
fn a_gap_between_tracks_stops_without_a_word_from_kopuz() {
    let (mut engine, tap) = engine_holding_back();
    engine.tick();
    assert!(tap.heard().is_empty(), "music came just now");

    sleep(DRY_AFTER);
    engine.tick();
    engine.tick();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"], "stopped once");
    assert_stays_still(&mut engine, &tap, Sample::default());
}

#[test]
fn switching_off_stops_at_once_whatever_is_held_back() {
    let (mut engine, tap) = engine_holding_back();
    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    assert_eq!(kinds(&tap.heard()), ["StopDeviceCmd"]);
    assert_stays_still(&mut engine, &tap, LOUD);

    let (mut engine, tap) = engine_holding_back();
    engine.act("", prefs::ACTIVE, 0.0, "").unwrap();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
    assert_stays_still(&mut engine, &tap, LOUD);
}

#[test]
fn a_lost_connection_stops_the_devices_and_forgets_what_is_held_back() {
    let (mut engine, tap) = engine_holding_back();
    tap.hang_up();
    engine.audio(&[Sample::default()]);
    assert!(engine.connection.session.is_none());
    let heard = tap.heard();
    assert_eq!(kinds(&heard).last(), Some(&"StopAllDevices"), "{heard:?}");
    assert_eq!(strongest(&heard, 0), None);

    // Back again, only what plays from now on counts.
    engine.connection.wait = 0;
    assert_stays_still(&mut engine, &tap, Sample::default());
    assert!(engine.connection.session.is_some());
}

#[test]
fn a_failed_send_forgets_what_is_held_back() {
    let (mut engine, tap) = engine_holding_back();
    tap.break_writes();
    engine.act("", prefs::SCAN, 0.0, "").unwrap_err();
    assert!(engine.connection.session.is_none());

    // The new connection works again.
    engine.connection.wait = 0;
    assert_stays_still(&mut engine, &tap, Sample::default());
    assert!(engine.connection.session.is_some());
}

#[test]
fn a_device_that_fails_is_stopped_and_rests_while_the_others_go_on() {
    let (mut engine, tap) = engine_with(&[DEVICE, COARSE]);
    play(&mut engine);
    let heard = tap.heard();
    let failed = heard
        .iter()
        .rfind(|(kind, body)| kind == "ScalarCmd" && body["DeviceIndex"] == 0)
        .expect("a command");

    tap.refuse(&failed.1["Id"]);
    engine.act("", prefs::STRENGTH, 60.0, "").unwrap();
    sleep(GAP);
    play(&mut engine);
    let heard = tap.heard();
    let stop = heard.iter().find(|(kind, _)| kind == "StopDeviceCmd");
    let stop = stop.expect("a stop");
    assert_eq!(stop.1["DeviceIndex"], 0);
    assert_eq!(strongest(&heard, 0), None, "it rests");
    assert_eq!(strongest(&heard, 3), Some(0.6));

    // An error about the stop itself starts nothing.
    tap.refuse(&stop.1["Id"]);
    engine.audio(&[LOUD]);
    assert!(!kinds(&tap.heard()).contains(&"StopDeviceCmd"));
}

#[test]
fn a_failing_device_gets_nothing_that_was_held_back() {
    let (mut engine, tap) = engine_holding_back();
    engine.audio(&[LOUD]);
    sleep(GAP);
    engine.audio(&[LOUD]);
    tap.heard();
    // The handshake takes three ids; the first command has the next.
    tap.refuse(&serde_json::json!(4));
    assert_stays_still(&mut engine, &tap, LOUD);
}

#[test]
fn quiet_music_around_the_threshold_does_not_make_a_minimum_pulse() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::MINIMUM, 50.0, "").unwrap();
    let quiet = |level| Sample {
        level,
        ..Sample::default()
    };

    // About -42 and -50 dB in turn, 200 ms each.
    for _ in 0..8 {
        for level in [0.008, 0.003] {
            for _ in 0..4 {
                engine.audio(&[quiet(level)]);
                sleep(CALL);
            }
        }
    }
    let heard = tap.heard();
    let commands = kinds(&heard)
        .iter()
        .filter(|kind| **kind == "ScalarCmd")
        .count();
    assert!(commands <= 1, "{commands} commands: {heard:?}");
}

#[test]
fn a_test_that_the_limit_keeps_still_says_so() {
    let (mut engine, tap) = engine_with(&[COARSE]);
    engine.panel();
    tap.heard();

    // One of five steps is 20 %.
    engine.act(COARSE_NAME, prefs::LIMIT, 15.0, "").unwrap();
    let Err(SourceError::InvalidInput(why)) = engine.act(COARSE_NAME, prefs::TEST, 0.0, "") else {
        panic!("the test says nothing");
    };
    assert!(why.contains("strength"), "{why}");
    assert_eq!(strongest(&tap.heard(), 3), None);
}

#[test]
fn a_running_device_with_a_minimum_stays_on_through_quiet_music() {
    let (mut engine, tap) = engine_with(&[DEVICE]);
    engine.act(VIBRATOR, prefs::MINIMUM, 50.0, "").unwrap();
    let quiet = |level| Sample {
        level,
        ..Sample::default()
    };

    // It starts, then the level sways between the two thresholds.
    engine.audio(&[quiet(0.02); 10]);
    assert!(strongest(&tap.heard(), 0) > Some(0.5));
    for _ in 0..4 {
        for level in [0.008, 0.016] {
            sleep(GAP);
            engine.audio(&[quiet(level); 20]);
        }
    }
    let heard = tap.heard();
    let off = |body: &serde_json::Value| body["Scalars"][0]["Scalar"] == 0.0;
    assert!(!heard.is_empty());
    assert!(heard.iter().all(|(_, body)| !off(body)), "{heard:?}");
}

#[test]
fn pressing_test_again_and_again_does_not_put_off_the_stop() {
    // One test that runs takes longer than the wait for music; one its limit
    // refuses takes no time.
    for (limit, presses) in [(100.0, 1), (15.0, 7)] {
        let (mut engine, tap) = engine_with(&[DEVICE, COARSE]);
        engine.act(COARSE_NAME, prefs::LIMIT, limit, "").unwrap();
        play(&mut engine);
        tap.heard();

        // The music has ended.
        for _ in 0..presses {
            let _ = engine.act(COARSE_NAME, prefs::TEST, 0.0, "");
            sleep(CALL);
            engine.tick();
        }
        let heard = tap.heard();
        assert!(
            kinds(&heard).contains(&"StopAllDevices"),
            "{limit} %: {heard:?}"
        );
    }
}

#[test]
fn a_device_named_in_intiface_keeps_the_limit_of_its_model_until_it_has_its_own() {
    let (mut engine, tap) = engine_with(&[DEVICE, NAMED]);
    engine.act(VIBRATOR, prefs::LIMIT, 20.0, "").unwrap();
    play(&mut engine);
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), Some(0.2));
    assert_eq!(strongest(&heard, NAMED_INDEX), Some(0.2));

    engine.act(NAMED_KEY, prefs::LIMIT, 30.0, "").unwrap();
    engine.act(VIBRATOR, prefs::LIMIT, 10.0, "").unwrap();
    sleep(GAP);
    play(&mut engine);
    let heard = tap.heard();
    assert_eq!(strongest(&heard, 0), Some(0.1));
    assert_eq!(strongest(&heard, NAMED_INDEX), Some(0.3));
}

#[test]
fn turning_a_model_off_stops_the_named_devices_that_go_by_it() {
    let (mut engine, tap) = engine_with(&[DEVICE, NAMED]);
    play(&mut engine);
    tap.heard();

    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    let heard = tap.heard();
    assert_eq!(kinds(&heard), ["StopDeviceCmd", "StopDeviceCmd"]);
    assert_eq!(heard[1].1["DeviceIndex"], NAMED_INDEX);

    // Turned on by itself, it no longer goes by the model.
    engine.act(NAMED_KEY, prefs::ENABLED, 1.0, "").unwrap();
    sleep(GAP);
    play(&mut engine);
    tap.heard();
    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    let heard = tap.heard();
    assert_eq!(kinds(&heard), ["StopDeviceCmd"]);
    assert_eq!(heard[0].1["DeviceIndex"], 0);
}

#[test]
fn another_model_of_the_same_name_neither_lifts_nor_silences_a_named_device() {
    // The limit, then the switch, of the other model alone.
    for (control, value) in [(prefs::LIMIT, 20.0), (prefs::ENABLED, 0.0)] {
        let (mut engine, tap) = engine_with(&[NAMED]);
        engine.act(VIBRATOR, prefs::LIMIT, 50.0, "").unwrap();
        engine.act(COARSE_NAME, control, value, "").unwrap();
        play(&mut engine);
        tap.heard();

        tap.add_device(NAMESAKE);
        engine.act("", prefs::STRENGTH, 90.0, "").unwrap();
        sleep(GAP);
        play(&mut engine);
        assert_eq!(strongest(&tap.heard(), NAMED_INDEX), Some(0.45));

        tap.remove_device(NAMESAKE_INDEX);
        engine.act("", prefs::STRENGTH, 80.0, "").unwrap();
        sleep(GAP);
        play(&mut engine);
        assert_eq!(strongest(&tap.heard(), NAMED_INDEX), Some(0.4));
    }
}

#[test]
fn the_panel_shows_a_named_device_apart_and_with_its_model() {
    let (mut engine, _tap) = engine_with(&[DEVICE, NAMED]);
    engine.act(VIBRATOR, prefs::LIMIT, 20.0, "").unwrap();
    let sections = engine.panel();
    let titles: Vec<&str> = sections.iter().map(|held| held.title.as_str()).collect();
    assert_eq!(titles, ["", VIBRATOR, "Left (Simulated 2-Motor Vibrator)"]);

    let limit = |at: usize| {
        let mut controls = sections[at].controls.iter();
        controls
            .find(|held| held.key == prefs::LIMIT)
            .unwrap()
            .value
    };
    assert_eq!([limit(1), limit(2)], [20.0, 20.0]);
    assert_eq!(sections[2].key, NAMED_KEY);
}
