use super::*;

use crate::prefs;
use crate::testkit::{
    DEVICE, Heard, STROKER, STROKER_NAME, Scripted, StdConnect, Tap, VIBRATOR, dead_port, kinds,
    scripted_engine, serve,
};
use kopuz_plugin_sdk::integration::{Control, ControlKind, Section};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// An engine following `follow` (a choice value) at `percent` strength.
fn engine_for(port: u16, follow: &str, percent: f32) -> Engine<StdConnect> {
    let endpoint = Endpoint::parse(&format!("ws://127.0.0.1:{port}")).unwrap();
    let mut engine = Engine::new(StdConnect, endpoint);
    engine.act("", prefs::STRENGTH, percent, "").unwrap();
    engine.act("", prefs::FOLLOW, 0.0, follow).unwrap();
    engine
}

fn loud() -> [Sample; 1] {
    [Sample {
        level: 0.5,
        low: 0.5,
        beat: false,
    }]
}

fn next(rx: &Receiver<Heard>) -> Heard {
    rx.recv_timeout(Duration::from_secs(5)).expect("a message")
}

#[test]
fn the_client_shakes_hands_follows_the_music_and_stops() {
    let (port, rx) = serve();
    let mut engine = engine_for(port, "level", 50.0);

    engine.audio(&loud());
    assert_eq!(next(&rx).0, "RequestServerInfo");
    assert_eq!(next(&rx).0, "StartScanning");
    assert_eq!(next(&rx).0, "RequestDeviceList");

    // The device list is read on a later call; then the command goes out.
    let mut command = None;
    for _ in 0..200 {
        engine.audio(&loud());
        if let Ok((kind, body)) = rx.recv_timeout(Duration::from_millis(20)) {
            command = Some((kind, body));
            break;
        }
    }
    let (kind, body) = command.expect("a ScalarCmd");
    assert_eq!(kind, "ScalarCmd");
    assert_eq!(body["DeviceIndex"], 0);
    let scalar = body["Scalars"][0]["Scalar"].as_f64().unwrap();
    assert!(
        scalar > 0.0 && scalar <= 0.5,
        "capped at the strength: {scalar}"
    );

    // Once the envelope has settled, the same step sends nothing.
    for _ in 0..30 {
        engine.audio(&loud());
        std::thread::sleep(Duration::from_millis(10));
    }
    while rx.recv_timeout(Duration::from_millis(50)).is_ok() {}
    for _ in 0..5 {
        engine.audio(&loud());
    }
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

    engine.halt();
    assert_eq!(next(&rx).0, "StopAllDevices");
}

#[test]
fn dropping_the_engine_stops_the_devices() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "beat", 100.0);
    engine.audio(&loud());
    drop(engine);

    assert_eq!(
        kinds(&tap.heard()),
        [
            "RequestServerInfo",
            "StartScanning",
            "RequestDeviceList",
            "StopAllDevices"
        ]
    );
}

#[test]
fn an_unreachable_server_fails_the_check_and_backs_off() {
    let port = dead_port();
    let mut engine = engine_for(port, "level", 50.0);
    assert!(engine.check().is_err());

    engine.audio(&loud());
    assert_eq!(engine.connection.wait, BACKOFF_MIN);
    engine.audio(&loud());
    assert_eq!(engine.connection.wait, BACKOFF_MIN - 1);
}

/// Calls `audio` once; the first scalar it sends.
fn first_scalar(engine: &mut Engine<Scripted>, tap: &Tap) -> f64 {
    engine.audio(&loud());
    let heard = tap.heard();
    let (_, body) = heard
        .iter()
        .find(|(kind, _)| kind == "ScalarCmd")
        .expect("a ScalarCmd");
    body["Scalars"][0]["Scalar"].as_f64().unwrap()
}

/// Whether `audio` sends a ScalarCmd within a number of calls.
fn drives(engine: &mut Engine<Scripted>, tap: &Tap) -> bool {
    for _ in 0..40 {
        engine.audio(&loud());
    }
    kinds(&tap.heard()).contains(&"ScalarCmd")
}

fn control<'a>(section: &'a Section, key: &str) -> &'a Control {
    section.controls.iter().find(|c| c.key == key).expect(key)
}

#[test]
fn the_panel_lists_the_plugin_and_each_device_and_never_drives() {
    let (mut engine, tap) = scripted_engine(&[DEVICE, STROKER], "level", 50.0);

    let sections = engine.panel();
    assert_eq!(sections.len(), 3);
    let plugin = &sections[0];
    assert_eq!(plugin.key, "");
    assert_eq!(plugin.title, "");
    assert_eq!(control(plugin, prefs::STATUS).text, "Connected");
    assert_eq!(control(plugin, prefs::ACTIVE).value, 1.0);
    assert_eq!(control(plugin, prefs::STRENGTH).value, 50.0);
    assert_eq!(control(plugin, prefs::FOLLOW).text, "level");
    assert!(matches!(
        control(plugin, prefs::SCAN).kind,
        ControlKind::Button
    ));

    let vibrator = &sections[1];
    assert_eq!(
        (vibrator.key.as_str(), vibrator.title.as_str()),
        (VIBRATOR, VIBRATOR)
    );
    let keys: Vec<&str> = vibrator.controls.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            prefs::NOW,
            prefs::ENABLED,
            prefs::LIMIT,
            prefs::MINIMUM,
            prefs::DELAY,
            prefs::FOLLOWS,
            prefs::TEST
        ]
    );
    assert_eq!(control(vibrator, prefs::ENABLED).value, 1.0);
    assert_eq!(control(vibrator, prefs::LIMIT).value, 100.0);
    assert_eq!(control(vibrator, prefs::FOLLOWS).text, "");

    let stroker = &sections[2];
    assert_eq!(stroker.key, STROKER_NAME);
    let keys: Vec<&str> = stroker.controls.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            prefs::NOW,
            prefs::ENABLED,
            prefs::LIMIT,
            prefs::DELAY,
            prefs::FOLLOWS,
            prefs::TEST
        ]
    );

    assert_eq!(
        kinds(&tap.heard()),
        ["RequestServerInfo", "StartScanning", "RequestDeviceList"]
    );
}

#[test]
fn an_unreachable_server_reads_the_same_wherever_it_shows() {
    let port = dead_port();
    let mut engine = engine_for(port, "level", 50.0);
    let sections = engine.panel();
    assert_eq!(sections.len(), 1);
    let shown = &control(&sections[0], prefs::STATUS).text;
    assert_eq!(
        shown,
        "Not reachable. Start the server in Intiface Central and check the address."
    );

    for button in [("", prefs::SCAN), (VIBRATOR, prefs::TEST)] {
        let Err(SourceError::Backend(why)) = engine.act(button.0, button.1, 0.0, "") else {
            panic!("{button:?} works without a server");
        };
        assert_eq!(why, *shown);
    }

    // The check of the settings adds where it looked and what went wrong.
    let Err(SourceError::Backend(why)) = engine.check() else {
        panic!("a server answers");
    };
    let detail = why.strip_prefix(shown.as_str()).expect("the same text");
    assert!(
        detail.starts_with(&format!(" (127.0.0.1:{port}: ")),
        "{why}"
    );
}

#[test]
fn the_master_strength_caps_what_is_sent() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 100.0);
    engine.act("", prefs::STRENGTH, 20.0, "").unwrap();

    let scalar = first_scalar(&mut engine, &tap);
    assert!(scalar > 0.0 && scalar <= 0.2, "{scalar}");
}

#[test]
fn a_device_strength_applies_on_top_of_the_master() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 100.0);
    engine.act(VIBRATOR, prefs::LIMIT, 40.0, "").unwrap();

    let scalar = first_scalar(&mut engine, &tap);
    assert!(scalar > 0.0 && scalar <= 0.4, "{scalar}");
}

#[test]
fn a_setting_acted_before_the_device_appears_applies_to_it() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 100.0);

    // As the host replays them: no connection, no devices yet.
    engine.act(VIBRATOR, prefs::LIMIT, 20.0, "").unwrap();
    engine.act(VIBRATOR, prefs::FOLLOWS, 0.0, "low").unwrap();
    assert!(tap.heard().is_empty());

    let sections = engine.panel();
    assert_eq!(control(&sections[1], prefs::LIMIT).value, 20.0);
    assert_eq!(control(&sections[1], prefs::FOLLOWS).text, "low");
    let scalar = first_scalar(&mut engine, &tap);
    assert!(scalar > 0.0 && scalar <= 0.2, "{scalar}");
}

#[test]
fn a_device_follows_its_own_source() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 100.0);

    // A beat never comes in `loud`, so a device following it stays still.
    engine.act(VIBRATOR, prefs::FOLLOWS, 0.0, "beat").unwrap();
    assert!(!drives(&mut engine, &tap));

    engine.act(VIBRATOR, prefs::FOLLOWS, 0.0, "").unwrap();
    assert!(drives(&mut engine, &tap));
}

#[test]
fn a_device_switched_off_is_stopped_and_skipped() {
    let (mut engine, tap) = scripted_engine(&[DEVICE, STROKER], "level", 100.0);
    engine.panel();
    tap.heard();

    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    let sent = tap.heard();
    assert_eq!(kinds(&sent), ["StopDeviceCmd"]);
    assert_eq!(sent[0].1["DeviceIndex"], 0);

    assert!(!drives(&mut engine, &tap));
    engine.act(VIBRATOR, prefs::ENABLED, 1.0, "").unwrap();
    assert!(drives(&mut engine, &tap));
}

#[test]
fn switching_active_off_stops_everything_until_on_again() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 100.0);
    first_scalar(&mut engine, &tap);

    engine.act("", prefs::ACTIVE, 0.0, "").unwrap();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
    assert!(!drives(&mut engine, &tap));

    engine.act("", prefs::ACTIVE, 1.0, "").unwrap();
    assert!(drives(&mut engine, &tap));
}

#[test]
fn the_test_button_drives_one_device_and_stops_just_it() {
    let (mut engine, tap) = scripted_engine(&[DEVICE, STROKER], "level", 50.0);
    engine.panel();
    tap.heard();

    engine.act(VIBRATOR, prefs::LIMIT, 50.0, "").unwrap();
    engine.act(VIBRATOR, prefs::TEST, 0.0, "").unwrap();
    let sent = tap.heard();
    assert_eq!(kinds(&sent), ["ScalarCmd", "StopDeviceCmd"]);
    assert_eq!(sent[0].1["DeviceIndex"], 0);
    assert_eq!(sent[0].1["Scalars"][0]["Scalar"], 0.25);
    assert_eq!(sent[1].1["DeviceIndex"], 0);

    // A stroker is driven for `TEST_HOLD`, half of it each way.
    engine.act(STROKER_NAME, prefs::TEST, 0.0, "").unwrap();
    let sent = tap.heard();
    let half = TEST_HOLD.as_millis() as u64 / 2;
    assert_eq!(sent[0].1["Vectors"][0]["Duration"], half);
}

#[test]
fn the_test_button_needs_a_reachable_server_and_a_known_device() {
    let port = dead_port();
    let mut engine = engine_for(port, "level", 50.0);
    assert!(matches!(
        engine.act(VIBRATOR, prefs::TEST, 0.0, ""),
        Err(SourceError::Backend(_))
    ));
    assert!(matches!(
        engine.act("", prefs::SCAN, 0.0, ""),
        Err(SourceError::Backend(_))
    ));
}

#[test]
fn the_test_button_refuses_a_device_that_is_off() {
    // Listed, so only the switches keep the test from driving it.
    let (mut engine, _tap) = scripted_engine(&[DEVICE], "level", 50.0);
    engine.panel();
    engine.act(VIBRATOR, prefs::ENABLED, 0.0, "").unwrap();
    assert!(matches!(
        engine.act(VIBRATOR, prefs::TEST, 0.0, ""),
        Err(SourceError::InvalidInput(_))
    ));

    engine.act(VIBRATOR, prefs::ENABLED, 1.0, "").unwrap();
    engine.act("", prefs::ACTIVE, 0.0, "").unwrap();
    assert!(matches!(
        engine.act(VIBRATOR, prefs::TEST, 0.0, ""),
        Err(SourceError::InvalidInput(_))
    ));
}

#[test]
fn a_failed_send_by_the_test_button_drops_the_connection() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 50.0);
    assert_eq!(engine.panel().len(), 2, "the device is listed");

    tap.break_writes();
    assert!(matches!(
        engine.act(VIBRATOR, prefs::TEST, 0.0, ""),
        Err(SourceError::Backend(_))
    ));
    assert!(
        engine.connection.session.is_none(),
        "the broken connection is kept"
    );
    assert!(engine.connection.wait > 0, "no backoff after the failure");
}

#[test]
fn scanning_connects_and_asks_for_it() {
    let (mut engine, tap) = scripted_engine(&[DEVICE], "level", 50.0);

    engine.act("", prefs::SCAN, 0.0, "").unwrap();
    assert_eq!(
        kinds(&tap.heard()),
        [
            "RequestServerInfo",
            "StartScanning",
            "RequestDeviceList",
            "StartScanning"
        ]
    );
}

#[test]
fn invalid_values_are_refused() {
    let (mut engine, _tap) = scripted_engine(&[DEVICE], "level", 50.0);
    for (section, control, value, text) in [
        ("", prefs::STRENGTH, 150.0, ""),
        ("", prefs::FOLLOW, 0.0, "bogus"),
        ("", "bogus", 0.0, ""),
        (VIBRATOR, prefs::LIMIT, -5.0, ""),
        (VIBRATOR, prefs::FOLLOWS, 0.0, "bogus"),
        (VIBRATOR, "bogus", 0.0, ""),
    ] {
        assert!(
            matches!(
                engine.act(section, control, value, text),
                Err(SourceError::InvalidInput(_))
            ),
            "{section}/{control}"
        );
    }
}

fn beat() -> [Sample; 1] {
    [Sample {
        level: 0.0,
        low: 0.0,
        beat: true,
    }]
}

#[test]
fn the_strength_scales_what_a_device_follows() {
    let mut prefs = Prefs::default();
    prefs.act("", prefs::STRENGTH, 25.0, "").unwrap();
    prefs.act("", prefs::FOLLOW, 0.0, "beat").unwrap();
    let mut trail = Trail::default();
    trail.push(Instant::now(), Followers::default().feed(&beat()));

    let drive = drive_for(&prefs, &trail, "Toy", &["Toy"]).unwrap();
    assert_eq!(drive.level, 1.0);
    assert_eq!(drive.strength, 0.25);
}

/// A connected engine with the stroker listed and the handshake heard.
fn stroker_engine(follow: &str, percent: f32) -> (Engine<Scripted>, Tap) {
    let (mut engine, tap) = scripted_engine(&[STROKER], follow, percent);
    engine.panel();
    tap.heard();
    (engine, tap)
}

#[test]
fn a_stroker_is_skipped_when_off_and_stopped_by_the_buttons() {
    let (mut engine, tap) = stroker_engine("beat", 100.0);

    engine.act(STROKER_NAME, prefs::ENABLED, 0.0, "").unwrap();
    let sent = tap.heard();
    assert_eq!(kinds(&sent), ["StopDeviceCmd"]);
    assert_eq!(sent[0].1["DeviceIndex"], 1);
    engine.audio(&beat());
    assert!(tap.heard().is_empty());

    engine.act(STROKER_NAME, prefs::ENABLED, 1.0, "").unwrap();
    engine.audio(&beat());
    assert_eq!(kinds(&tap.heard()), ["LinearCmd"]);

    engine.halt();
    assert_eq!(kinds(&tap.heard()), ["StopAllDevices"]);
}

#[test]
fn a_slider_reports_exactly_the_percent_it_was_set_to() {
    let (mut engine, _tap) = scripted_engine(&[DEVICE], "level", 50.0);
    assert_eq!(engine.panel().len(), 2);

    for percent in [60.0, 35.0, 85.0] {
        engine.act("", prefs::STRENGTH, percent, "").unwrap();
        engine.act(VIBRATOR, prefs::LIMIT, percent, "").unwrap();
        let sections = engine.panel();
        assert_eq!(control(&sections[0], prefs::STRENGTH).value, percent);
        assert_eq!(control(&sections[1], prefs::LIMIT).value, percent);
    }
}
