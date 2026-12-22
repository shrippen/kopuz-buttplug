//! Buttplug protocol v3: the messages the plugin sends and reads. Every
//! packet is a JSON array of messages, each with an `Id`.

use serde_json::{Value, json};

const MESSAGE_VERSION: u32 = 3;
const CLIENT_NAME: &str = "kopuz";
/// The actuator types a plain 0 to 1 scalar drives; a stroker's `Position`
/// is a place, not a strength, and goes through `LinearCmd` instead.
const DRIVEN: [&str; 5] = ["Vibrate", "Oscillate", "Rotate", "Constrict", "Inflate"];
/// A motor that turns; it may be listed under `ScalarCmd`, `RotateCmd` or both.
const ROTATE: &str = "Rotate";
/// Pause between commands to a device when it names none.
const DEFAULT_GAP_MS: u32 = 100;

/// Values go out rounded to this many parts, so f32 noise stays off the wire.
const WIRE_PARTS: f64 = 10_000.0;

/// The `Id` of the opening handshake; later messages count up from it.
pub const HANDSHAKE_ID: u32 = 1;

fn rounded(value: f64) -> f64 {
    (value * WIRE_PARTS).round() / WIRE_PARTS
}

fn packet(message: Value) -> String {
    Value::Array(vec![message]).to_string()
}

pub fn handshake(id: u32) -> String {
    packet(json!({ "RequestServerInfo": {
        "Id": id, "ClientName": CLIENT_NAME, "MessageVersion": MESSAGE_VERSION,
    }}))
}

pub fn ping(id: u32) -> String {
    packet(json!({ "Ping": { "Id": id } }))
}

pub fn start_scanning(id: u32) -> String {
    packet(json!({ "StartScanning": { "Id": id } }))
}

pub fn request_device_list(id: u32) -> String {
    packet(json!({ "RequestDeviceList": { "Id": id } }))
}

pub fn stop_all(id: u32) -> String {
    packet(json!({ "StopAllDevices": { "Id": id } }))
}

pub fn stop_device(id: u32, device: u32) -> String {
    packet(json!({ "StopDeviceCmd": { "Id": id, "DeviceIndex": device } }))
}

/// One actuator's new value, 0 to 1.
pub struct Scalar {
    pub index: u32,
    pub kind: String,
    pub value: f64,
}

pub fn scalar_cmd(id: u32, device: u32, scalars: &[Scalar]) -> String {
    let scalars: Vec<Value> = scalars
        .iter()
        .map(|scalar| {
            json!({
                "Index": scalar.index,
                "Scalar": rounded(scalar.value),
                "ActuatorType": scalar.kind,
            })
        })
        .collect();
    packet(json!({ "ScalarCmd": { "Id": id, "DeviceIndex": device, "Scalars": scalars } }))
}

/// One axis's move: to `position` (0 to 1) over `duration_ms`.
pub struct Stroke {
    pub index: u32,
    pub position: f64,
    pub duration_ms: u32,
}

pub fn linear_cmd(id: u32, device: u32, strokes: &[Stroke]) -> String {
    let vectors: Vec<Value> = strokes
        .iter()
        .map(|stroke| {
            json!({
                "Index": stroke.index,
                "Duration": stroke.duration_ms,
                "Position": rounded(stroke.position),
            })
        })
        .collect();
    packet(json!({ "LinearCmd": { "Id": id, "DeviceIndex": device, "Vectors": vectors } }))
}

/// One rotating motor's new speed, 0 to 1. It always turns clockwise: the
/// music gives a strength, not a direction.
pub struct Turn {
    pub index: u32,
    pub speed: f64,
}

pub fn rotate_cmd(id: u32, device: u32, turns: &[Turn]) -> String {
    let rotations: Vec<Value> = turns
        .iter()
        .map(|turn| {
            json!({
                "Index": turn.index,
                "Speed": rounded(turn.speed),
                "Clockwise": true,
            })
        })
        .collect();
    packet(json!({ "RotateCmd": { "Id": id, "DeviceIndex": device, "Rotations": rotations } }))
}

/// A motor of a device, driven by `ScalarCmd` or `RotateCmd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actuator {
    /// Its place in the device's list for that command, which a command names.
    pub index: u32,
    pub kind: String,
    pub steps: u32,
}

/// A position axis of a device, driven by `LinearCmd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Axis {
    /// Its place in the device's `LinearCmd` list, which a command names.
    pub index: u32,
    pub steps: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub index: u32,
    /// What it calls itself, the same for every device of a model.
    pub name: String,
    /// The name the person gave it in Intiface.
    pub own_name: Option<String>,
    /// The motors a `ScalarCmd` drives.
    pub actuators: Vec<Actuator>,
    /// The motors only a `RotateCmd` drives.
    pub rotators: Vec<Actuator>,
    pub axes: Vec<Axis>,
    /// The least time between two commands to it.
    pub timing_gap_ms: u32,
}

impl Device {
    /// Whether any of its actuators or axes can be driven.
    pub fn supported(&self) -> bool {
        self.has_motors() || !self.axes.is_empty()
    }

    /// Whether anything of it runs at a strength, not to a place.
    pub fn has_motors(&self) -> bool {
        !self.actuators.is_empty() || !self.rotators.is_empty()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    ServerInfo {
        max_ping_ms: u32,
    },
    DeviceList(Vec<Device>),
    DeviceAdded(Device),
    DeviceRemoved(u32),
    /// `id` is that of the message it answers; 0 for none.
    Error {
        id: u32,
        why: String,
    },
}

/// What a device lists for `command`, each entry with its place in the list.
fn features<'a>(device: &'a Value, command: &str) -> impl Iterator<Item = (u32, &'a Value)> {
    device["DeviceMessages"][command]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(at, feature)| (at as u32, feature))
}

fn steps_of(feature: &Value) -> u32 {
    feature["StepCount"].as_u64().unwrap_or(1).max(1) as u32
}

fn device(value: &Value) -> Option<Device> {
    let index = value.get("DeviceIndex")?.as_u64()? as u32;
    let actuators: Vec<Actuator> = features(value, "ScalarCmd")
        .map(|(index, actuator)| Actuator {
            index,
            kind: actuator["ActuatorType"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            steps: steps_of(actuator),
        })
        .filter(|actuator| DRIVEN.contains(&actuator.kind.as_str()))
        .collect();
    // Intiface lists a motor that turns both ways under both commands; two
    // commands to one motor would fight.
    let scalar_turns = actuators.iter().any(|actuator| actuator.kind == ROTATE);
    let rotators = features(value, "RotateCmd")
        .filter(|_| !scalar_turns)
        .map(|(index, rotator)| Actuator {
            index,
            kind: ROTATE.to_string(),
            steps: steps_of(rotator),
        })
        .collect();
    let axes = features(value, "LinearCmd")
        .map(|(index, axis)| Axis {
            index,
            steps: steps_of(axis),
        })
        .collect();
    let name = value["DeviceName"].as_str().unwrap_or_default().to_string();
    let own_name = value["DeviceDisplayName"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .map(str::to_string);
    let timing_gap_ms = value["DeviceMessageTimingGap"]
        .as_u64()
        .map_or(DEFAULT_GAP_MS, |gap| gap as u32);
    Some(Device {
        index,
        name,
        own_name,
        actuators,
        rotators,
        axes,
        timing_gap_ms,
    })
}

fn message(kind: &str, body: &Value) -> Option<Incoming> {
    match kind {
        "ServerInfo" => Some(Incoming::ServerInfo {
            max_ping_ms: body["MaxPingTime"].as_u64().unwrap_or(0) as u32,
        }),
        "DeviceList" => {
            let devices = body["Devices"].as_array()?;
            Some(Incoming::DeviceList(
                devices.iter().filter_map(device).collect(),
            ))
        }
        "DeviceAdded" => device(body).map(Incoming::DeviceAdded),
        "DeviceRemoved" => body["DeviceIndex"]
            .as_u64()
            .map(|index| Incoming::DeviceRemoved(index as u32)),
        "Error" => Some(Incoming::Error {
            id: body["Id"].as_u64().unwrap_or(0) as u32,
            why: body["ErrorMessage"]
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
        }),
        _ => None,
    }
}

/// The messages of a packet this plugin cares about; anything else is skipped.
pub fn parse(text: &str) -> Vec<Incoming> {
    let Ok(Value::Array(messages)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    messages
        .iter()
        .filter_map(|entry| entry.as_object()?.iter().next())
        .filter_map(|(kind, body)| message(kind, body))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testkit::{ROTATOR, STROKER};

    #[test]
    fn the_handshake_names_the_client_and_version() {
        let sent: Value = serde_json::from_str(&handshake(1)).unwrap();
        let body = &sent[0]["RequestServerInfo"];
        assert_eq!(body["Id"], 1);
        assert_eq!(body["ClientName"], "kopuz");
        assert_eq!(body["MessageVersion"], 3);
    }

    #[test]
    fn a_scalar_command_names_device_actuator_and_type() {
        let scalars = [Scalar {
            index: 1,
            kind: "Vibrate".into(),
            value: 0.30000000000000004,
        }];
        let sent: Value = serde_json::from_str(&scalar_cmd(7, 2, &scalars)).unwrap();
        let body = &sent[0]["ScalarCmd"];
        assert_eq!(body["Id"], 7);
        assert_eq!(body["DeviceIndex"], 2);
        assert_eq!(body["Scalars"][0]["Index"], 1);
        assert_eq!(body["Scalars"][0]["Scalar"], 0.3);
        assert_eq!(body["Scalars"][0]["ActuatorType"], "Vibrate");
    }

    #[test]
    fn a_stop_command_names_one_device() {
        let sent: Value = serde_json::from_str(&stop_device(5, 3)).unwrap();
        assert_eq!(sent[0]["StopDeviceCmd"]["DeviceIndex"], 3);
        assert_eq!(sent[0]["StopDeviceCmd"]["Id"], 5);
    }

    #[test]
    fn server_info_carries_the_ping_time() {
        let text =
            r#"[{"ServerInfo":{"Id":1,"MessageVersion":3,"MaxPingTime":500,"ServerName":"x"}}]"#;
        assert_eq!(parse(text), vec![Incoming::ServerInfo { max_ping_ms: 500 }]);
    }

    const TOY: &str = r#"{"DeviceName":"Toy","DeviceIndex":4,"DeviceMessages":{"ScalarCmd":[
        {"StepCount":20,"FeatureDescriptor":"a","ActuatorType":"Position"},
        {"StepCount":10,"FeatureDescriptor":"b","ActuatorType":"Vibrate"}]}}"#;

    #[test]
    fn a_device_keeps_its_vibrators_at_their_list_index() {
        let expected = Device {
            index: 4,
            name: "Toy".into(),
            own_name: None,
            actuators: vec![Actuator {
                index: 1,
                kind: "Vibrate".into(),
                steps: 10,
            }],
            rotators: Vec::new(),
            axes: Vec::new(),
            timing_gap_ms: DEFAULT_GAP_MS,
        };
        let list = format!(r#"[{{"DeviceList":{{"Id":2,"Devices":[{TOY}]}}}}]"#);
        assert_eq!(
            parse(&list),
            vec![Incoming::DeviceList(vec![expected.clone()])]
        );

        let added = format!(
            r#"[{{"DeviceAdded":{}}}]"#,
            TOY.replacen('{', r#"{"Id":0,"#, 1)
        );
        assert_eq!(parse(&added), vec![Incoming::DeviceAdded(expected)]);
    }

    #[test]
    fn removal_and_errors_parse_and_the_rest_is_skipped() {
        let text = r#"[{"DeviceRemoved":{"Id":0,"DeviceIndex":4}},{"Ok":{"Id":3}},
            {"Error":{"Id":5,"ErrorCode":2,"ErrorMessage":"bad"}}]"#;
        assert_eq!(
            parse(text),
            vec![
                Incoming::DeviceRemoved(4),
                Incoming::Error {
                    id: 5,
                    why: "bad".into()
                }
            ]
        );
        assert!(parse("not json").is_empty());
    }

    const TWO_MOTOR: &str = r#"[{"DeviceAdded":{"DeviceIndex":3,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 1","StepCount":100},{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 2","StepCount":100}],"StopDeviceCmd":{}},"DeviceName":"Simulated 2-Motor Vibrator","Id":0}}]"#;

    #[test]
    fn a_two_motor_device_gets_both_actuators_and_its_gap() {
        let [Incoming::DeviceAdded(device)] = &parse(TWO_MOTOR)[..] else {
            panic!("one added device");
        };
        assert_eq!(device.name, "Simulated 2-Motor Vibrator");
        assert_eq!(device.timing_gap_ms, 100);
        assert_eq!(device.actuators.len(), 2);
        assert_eq!(device.actuators[1].index, 1);
        assert_eq!(device.actuators[1].steps, 100);
        assert!(device.supported());
    }

    #[test]
    fn a_stroker_has_an_axis_and_no_scalar_actuator() {
        let added = format!(r#"[{{"DeviceAdded":{STROKER}}}]"#);
        let [Incoming::DeviceAdded(device)] = &parse(&added)[..] else {
            panic!("one added device");
        };
        assert!(device.actuators.is_empty());
        assert_eq!(
            device.axes,
            [Axis {
                index: 0,
                steps: 1000
            }]
        );
        assert!(device.supported());
    }

    #[test]
    fn a_device_with_only_rotate_commands_is_supported() {
        let added = format!(r#"[{{"DeviceAdded":{ROTATOR}}}]"#);
        let [Incoming::DeviceAdded(device)] = &parse(&added)[..] else {
            panic!("one added device");
        };
        assert!(device.actuators.is_empty());
        assert_eq!(device.rotators.len(), 2);
        assert_eq!(device.rotators[1].index, 1);
        assert_eq!(device.rotators[1].steps, 10);
        assert!(device.supported() && device.has_motors());
    }

    #[test]
    fn a_motor_listed_under_both_commands_is_driven_by_one() {
        let text = r#"[{"DeviceAdded":{"DeviceIndex":2,"DeviceName":"R","DeviceMessages":{
            "ScalarCmd":[{"ActuatorType":"Rotate","StepCount":20}],
            "RotateCmd":[{"ActuatorType":"Rotate","StepCount":20}]}}}]"#;
        let [Incoming::DeviceAdded(device)] = &parse(text)[..] else {
            panic!("one added device");
        };
        assert_eq!(device.actuators.len(), 1);
        assert!(device.rotators.is_empty());
    }

    /// The message as the v3 specification shows it, section RotateCmd.
    #[test]
    fn a_rotate_command_names_motor_speed_and_direction() {
        let turns = [
            Turn {
                index: 0,
                speed: 0.5,
            },
            Turn {
                index: 1,
                speed: 0.30000000000000004,
            },
        ];
        let sent: Value = serde_json::from_str(&rotate_cmd(1, 0, &turns)).unwrap();
        let expected = json!([{ "RotateCmd": { "Id": 1, "DeviceIndex": 0, "Rotations": [
            { "Index": 0, "Speed": 0.5, "Clockwise": true },
            { "Index": 1, "Speed": 0.3, "Clockwise": true },
        ]}}]);
        assert_eq!(sent, expected);
    }

    #[test]
    fn a_name_given_in_intiface_is_read_and_a_blank_one_is_none() {
        for (given, expected) in [
            (r#""DeviceDisplayName":"Left","#, Some("Left")),
            (r#""DeviceDisplayName":" ","#, None),
            (r#""DeviceDisplayName":null,"#, None),
            ("", None),
        ] {
            let text = format!(
                r#"[{{"DeviceAdded":{{{given}"DeviceIndex":2,"DeviceName":"Toy","DeviceMessages":{{}}}}}}]"#
            );
            let [Incoming::DeviceAdded(device)] = &parse(&text)[..] else {
                panic!("one added device");
            };
            assert_eq!(device.own_name.as_deref(), expected, "{given}");
            assert_eq!(device.name, "Toy");
        }
    }

    #[test]
    fn a_device_with_nothing_to_drive_is_unsupported() {
        let text = r#"[{"DeviceAdded":{"DeviceIndex":2,"DeviceName":"S","DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Position","StepCount":5}]}}}]"#;
        let [Incoming::DeviceAdded(device)] = &parse(text)[..] else {
            panic!("one added device");
        };
        assert!(!device.supported());
    }

    #[test]
    fn a_linear_command_names_axis_duration_and_position() {
        let strokes = [Stroke {
            index: 0,
            position: 0.30000000000000004,
            duration_ms: 400,
        }];
        let sent: Value = serde_json::from_str(&linear_cmd(9, 1, &strokes)).unwrap();
        let body = &sent[0]["LinearCmd"];
        assert_eq!(body["Id"], 9);
        assert_eq!(body["DeviceIndex"], 1);
        assert_eq!(body["Vectors"][0]["Index"], 0);
        assert_eq!(body["Vectors"][0]["Duration"], 400);
        assert_eq!(body["Vectors"][0]["Position"], 0.3);
    }

    #[test]
    fn other_scalar_types_are_driven_and_a_missing_gap_defaults() {
        let text = r#"[{"DeviceAdded":{"DeviceIndex":2,"DeviceName":"O","DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Oscillate","StepCount":5}]}}}]"#;
        let [Incoming::DeviceAdded(device)] = &parse(text)[..] else {
            panic!("one added device");
        };
        assert_eq!(device.actuators[0].kind, "Oscillate");
        assert_eq!(device.timing_gap_ms, DEFAULT_GAP_MS);
    }
}
