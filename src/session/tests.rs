use super::*;

use crate::testkit::{DEVICE, HYBRID, Heard, ROTATOR, STROKER, Tap, kinds, wired};
use serde_json::Value;

/// Longer than any device's timing gap in the test devices.
const GAP: Duration = Duration::from_millis(100);

fn level(level: f32) -> Drive {
    Drive {
        level,
        strength: 1.0,
        floor: 0.0,
        beat: Beat::Off,
    }
}

fn beat(strength: f32) -> Drive {
    Drive {
        level: 0.0,
        strength,
        floor: 0.0,
        beat: Beat::Hit,
    }
}

/// `drive` with the same orders for each device.
fn drive(session: &mut Session<impl Link>, drive: Drive) {
    session.drive(|_, _| Some(drive)).unwrap();
}

fn position(body: &Value) -> f64 {
    body["Vectors"][0]["Position"].as_f64().unwrap()
}

fn duration(body: &Value) -> u64 {
    body["Vectors"][0]["Duration"].as_u64().unwrap()
}

fn only(tap: &Tap, kind: &str) -> Heard {
    let mut heard = tap.heard();
    assert_eq!(kinds(&heard), [kind]);
    heard.remove(0)
}

fn device(index: u32, name: &str) -> Device {
    Device {
        index,
        name: name.into(),
        own_name: None,
        actuators: Vec::new(),
        rotators: Vec::new(),
        axes: Vec::new(),
        timing_gap_ms: 100,
    }
}

#[test]
fn devices_sharing_a_name_share_a_section() {
    let mut state = DeviceState::default();
    for (index, name) in [(0, "Toy"), (1, "Toy"), (2, "Other"), (3, "")] {
        state.devices.insert(index, device(index, name));
    }
    let keys: Vec<String> = state.groups().into_iter().map(|(key, _)| key).collect();
    assert_eq!(keys, ["Toy", "Other", "Device"]);
    assert_eq!(state.indices_of("Toy"), [0, 1]);
    assert_eq!(state.indices_of("Device"), [3]);
    assert!(state.indices_of("Toy#1").is_empty());
}

#[test]
fn a_device_named_in_intiface_has_a_section_of_its_own() {
    let mut state = DeviceState::default();
    let own = [None, Some("Left"), Some("Right"), Some("Left")];
    for (index, own_name) in (0..).zip(own) {
        let model = if index == 3 { "Other" } else { "Toy" };
        let device = Device {
            own_name: own_name.map(str::to_string),
            ..device(index, model)
        };
        state.devices.insert(index, device);
    }
    let keys: Vec<String> = state.groups().into_iter().map(|(key, _)| key).collect();
    let [toy, left, right, other_left] = &keys[..] else {
        panic!("four sections: {keys:?}");
    };
    assert_eq!(state.indices_of(toy), [0]);
    assert_eq!(state.indices_of(left), [1]);
    assert_eq!(state.indices_of(right), [2]);
    assert_eq!(state.indices_of(other_left), [3]);
    assert_eq!(state.model_in(left), "Toy");
    assert_eq!(state.model_in(other_left), "Other");
    assert_eq!(state.model_in("gone"), "gone");
}

#[test]
fn a_device_is_not_sent_commands_faster_than_its_gap() {
    let (mut session, tap) = wired(&[DEVICE]);

    drive(&mut session, level(0.5));
    only(&tap, "ScalarCmd");

    // A new step, but the device was just sent one.
    drive(&mut session, level(0.8));
    assert!(tap.heard().is_empty());

    std::thread::sleep(GAP);
    drive(&mut session, level(0.8));
    only(&tap, "ScalarCmd");
}

#[test]
fn one_command_sets_every_actuator_to_the_same_step() {
    let (mut session, tap) = wired(&[DEVICE]);

    drive(&mut session, level(0.5));
    let (_, body) = only(&tap, "ScalarCmd");
    let scalars = body["Scalars"].as_array().unwrap();
    assert_eq!(scalars.len(), 2);
    assert_eq!(scalars[0]["ActuatorType"], "Vibrate");
    assert_eq!(scalars[1]["ActuatorType"], "Oscillate");
    assert_eq!(scalars[0]["Scalar"], 0.5);
    assert_eq!(scalars[1]["Scalar"], 0.5);
}

#[test]
fn a_floor_lifts_a_motor_but_not_an_axis() {
    let (mut session, tap) = wired(&[HYBRID]);
    let quiet = Drive {
        floor: 0.3,
        ..level(0.1)
    };

    drive(&mut session, quiet);
    let heard = tap.heard();
    assert_eq!(kinds(&heard), ["ScalarCmd", "LinearCmd"]);
    assert_eq!(heard[0].1["Scalars"][0]["Scalar"], 0.37);
    assert_eq!(position(&heard[1].1), 0.1);
}

#[test]
fn a_rotator_turns_all_its_motors_when_a_step_changed() {
    let (mut session, tap) = wired(&[ROTATOR]);

    drive(&mut session, level(0.52));
    let (_, body) = only(&tap, "RotateCmd");
    assert_eq!(body["DeviceIndex"], 4);
    assert_eq!(
        body["Rotations"],
        serde_json::json!([
            {"Index": 0, "Speed": 0.52, "Clockwise": true},
            {"Index": 1, "Speed": 0.5, "Clockwise": true},
        ])
    );
    let rotator = &session.state.devices[&4];
    assert_eq!(session.state.now(rotator), 0.52);

    // The same steps send nothing.
    std::thread::sleep(GAP);
    drive(&mut session, level(0.52));
    assert!(tap.heard().is_empty());
}

#[test]
fn a_stroker_swings_between_the_ends_on_each_beat() {
    let (mut session, tap) = wired(&[STROKER]);
    let wait = Drive {
        beat: Beat::Wait,
        ..beat(0.5)
    };

    // No beat, no stroke.
    drive(&mut session, wait);
    assert!(tap.heard().is_empty());

    // The first beat has no interval to go by: the default, to the high end.
    drive(&mut session, beat(0.5));
    let (_, first) = only(&tap, "LinearCmd");
    assert_eq!(first["DeviceIndex"], 1);
    assert_eq!(position(&first), 0.75);
    assert_eq!(duration(&first), 500);

    // The next goes to the low end over the time since the last beat.
    std::thread::sleep(Duration::from_millis(300));
    drive(&mut session, beat(0.5));
    let (_, second) = only(&tap, "LinearCmd");
    assert_eq!(position(&second), 0.25);
    assert!((300..=400).contains(&duration(&second)), "{second}");

    // A slow beat is clamped to a second.
    std::thread::sleep(Duration::from_millis(1100));
    drive(&mut session, beat(0.5));
    let (_, third) = only(&tap, "LinearCmd");
    assert_eq!(position(&third), 0.75);
    assert_eq!(duration(&third), 1000);

    // The panel shows the stroke length.
    let stroker = &session.state.devices[&1];
    assert_eq!(session.state.now(stroker), 0.5);
}

#[test]
fn a_stroker_switched_from_the_beat_to_the_level_moves_to_it() {
    let (mut session, tap) = wired(&[STROKER]);

    // A stroke of length 0.5 ends at 0.75, so a level of 0.5 is elsewhere.
    drive(&mut session, beat(0.5));
    let (_, stroke) = only(&tap, "LinearCmd");
    assert_eq!(position(&stroke), 0.75);

    std::thread::sleep(GAP);
    drive(&mut session, level(0.5));
    let (_, moved) = only(&tap, "LinearCmd");
    assert_eq!(position(&moved), 0.5);

    let stroker = &session.state.devices[&1];
    assert_eq!(session.state.now(stroker), 0.5);
}

#[test]
fn a_stroker_already_at_the_level_after_a_beat_shows_it() {
    let (mut session, tap) = wired(&[STROKER]);
    drive(&mut session, beat(0.5));
    only(&tap, "LinearCmd");

    std::thread::sleep(GAP);
    drive(&mut session, level(0.75));
    assert!(tap.heard().is_empty());
    let stroker = &session.state.devices[&1];
    assert_eq!(session.state.now(stroker), 0.75);
}

#[test]
fn a_stroker_follows_the_level_over_its_timing_gap() {
    let (mut session, tap) = wired(&[STROKER]);

    drive(&mut session, level(0.8));
    let (_, body) = only(&tap, "LinearCmd");
    assert_eq!(position(&body), 0.8);
    assert_eq!(duration(&body), 100);

    // A new position, but the device was just sent one.
    drive(&mut session, level(0.3));
    assert!(tap.heard().is_empty());
}

#[test]
fn a_device_with_a_vibrator_and_an_axis_gets_both_commands() {
    let (mut session, tap) = wired(&[HYBRID]);

    drive(&mut session, level(1.0));
    assert_eq!(kinds(&tap.heard()), ["ScalarCmd", "LinearCmd"]);
}

#[test]
fn the_test_strokes_a_stroker_out_and_back_then_stops_it() {
    let (mut session, tap) = wired(&[STROKER]);
    session.poll().unwrap();

    session.test(&[1], 0.5, GAP).unwrap();
    let sent = tap.heard();
    assert_eq!(kinds(&sent), ["LinearCmd", "LinearCmd", "StopDeviceCmd"]);
    assert_eq!(position(&sent[0].1), 0.75);
    assert_eq!(position(&sent[1].1), 0.25);
    assert_eq!(duration(&sent[0].1), GAP.as_millis() as u64 / 2);
    assert_eq!(duration(&sent[1].1), GAP.as_millis() as u64 / 2);
    assert_eq!(sent[2].1["DeviceIndex"], 1);
}

#[test]
fn a_device_that_cannot_be_driven_is_refused_and_still_stopped() {
    let (mut session, tap) = wired(&[]);
    session.poll().unwrap();

    assert!(matches!(
        session.test(&[5], 0.5, GAP),
        Err(TestError::Undrivable)
    ));
    assert_eq!(kinds(&tap.heard()), ["StopDeviceCmd"]);
}

#[test]
fn a_failed_stop_after_a_refused_test_is_a_send_error() {
    let (mut session, tap) = wired(&[]);
    session.poll().unwrap();
    tap.break_writes();

    assert!(matches!(
        session.test(&[5], 0.5, GAP),
        Err(TestError::Send(_))
    ));
}

#[test]
fn a_device_named_like_another_model_does_not_join_its_section() {
    let mut state = DeviceState::default();
    let named = Device {
        own_name: Some("Other".into()),
        ..device(0, "Toy")
    };
    state.devices.insert(0, named);
    state.devices.insert(1, device(1, "Other"));
    assert_eq!(state.indices_of("Other"), [1]);
}
