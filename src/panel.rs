//! What the panel shows: the plugin's own section and one per device.

use std::time::Duration;

use kopuz_plugin_sdk::integration::{ChoiceOption, Control, ControlKind, Section, Slider};

use crate::follow::{Follow, MAX_DELAY};
use crate::prefs::{
    ACTIVE, DELAY, ENABLED, FOLLOW, FOLLOWS, LIKE_REST, LIMIT, MINIMUM, NOW, PERCENT, Prefs, SCAN,
    STATUS, STRENGTH, TEST,
};
use crate::protocol::Device;
use crate::session::{DeviceState, model_of};

/// What to say wherever Intiface Central does not answer.
pub const UNREACHABLE: &str =
    "Not reachable. Start the server in Intiface Central and check the address.";

/// Sliders move in steps of this many percent.
const SLIDER_STEP: f32 = 5.0;

/// The delay moves in steps of this many milliseconds, the time between two
/// audio calls; the music gives nothing finer.
const DELAY_STEP: f32 = 50.0;

/// Percent is reported to this many parts, so f32 noise from the stored
/// fraction (0.6 * 100 = 60.000004) does not show.
const PERCENT_PARTS: f32 = 1000.0;

/// How the link to Intiface Central stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connected,
    Connecting,
    Unreachable,
}

impl Status {
    fn text(self) -> &'static str {
        match self {
            Status::Connected => "Connected",
            Status::Connecting => "Connecting…",
            Status::Unreachable => UNREACHABLE,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quick {
    Yes,
    No,
}

fn control(key: &str, label: &str, kind: ControlKind, quick: Quick) -> Control {
    Control {
        key: key.into(),
        label: label.into(),
        kind,
        value: 0.0,
        text: String::new(),
        quick: quick == Quick::Yes,
    }
}

fn status(text: &str) -> Control {
    Control {
        text: text.into(),
        ..control(STATUS, "Status", ControlKind::Status, Quick::No)
    }
}

fn toggle(key: &str, label: &str, on: bool, quick: Quick) -> Control {
    Control {
        value: on.into(),
        ..control(key, label, ControlKind::Toggle, quick)
    }
}

fn slider(key: &str, label: &str, fraction: f32, quick: Quick) -> Control {
    let kind = ControlKind::Slider(Slider {
        min: 0.0,
        max: PERCENT,
        step: SLIDER_STEP,
    });
    Control {
        value: (fraction * PERCENT * PERCENT_PARTS).round() / PERCENT_PARTS,
        ..control(key, label, kind, quick)
    }
}

fn delay_slider(delay: Duration) -> Control {
    let kind = ControlKind::Slider(Slider {
        min: 0.0,
        max: MAX_DELAY.as_millis() as f32,
        step: DELAY_STEP,
    });
    Control {
        value: delay.as_millis() as f32,
        ..control(DELAY, "Delay (ms)", kind, Quick::No)
    }
}

/// A choice of what to follow; `rest` adds "Default" first.
fn choice(key: &str, label: &str, picked: &str, rest: bool, quick: Quick) -> Control {
    let mut options = Vec::new();
    if rest {
        options.push(ChoiceOption {
            value: LIKE_REST.into(),
            label: "Default".into(),
        });
    }
    options.extend(Follow::ALL.map(|follow| ChoiceOption {
        value: follow.key().into(),
        label: follow.label().into(),
    }));
    Control {
        text: picked.into(),
        ..control(key, label, ControlKind::Choice(options), quick)
    }
}

fn plugin_section(connection: Status, prefs: &Prefs) -> Section {
    Section {
        key: String::new(),
        // The app already shows the integration's name above this section.
        title: String::new(),
        controls: vec![
            Control {
                label: "Intiface Central".into(),
                ..status(connection.text())
            },
            toggle(ACTIVE, "Active", prefs.active, Quick::Yes),
            slider(STRENGTH, "Strength", prefs.master, Quick::Yes),
            choice(FOLLOW, "Follow", prefs.follow.key(), false, Quick::Yes),
            control(SCAN, "Scan for devices", ControlKind::Button, Quick::No),
        ],
    }
}

/// The section of `devices`, which share `key`.
fn device_section(key: &str, devices: &[&Device], state: &DeviceState, prefs: &Prefs) -> Section {
    let now = devices
        .iter()
        .filter(|device| device.supported())
        .map(|device| state.now(device))
        .reduce(f32::max);
    let motors = devices.iter().any(|device| device.has_motors());

    let controls = match now {
        None => vec![status("Not supported yet")],
        Some(now) => {
            let device = prefs.device(key, state.model_in(key));
            let follows = device.follow.map_or(LIKE_REST, Follow::key);
            let mut controls = vec![
                Control {
                    value: now,
                    ..control(NOW, "Level", ControlKind::Meter, Quick::Yes)
                },
                toggle(ENABLED, "On", device.on, Quick::No),
                slider(LIMIT, "Strength", device.device_cap, Quick::No),
            ];
            if motors {
                controls.push(slider(MINIMUM, "Minimum", device.floor, Quick::No));
            }
            controls.extend([
                delay_slider(device.delay),
                choice(FOLLOWS, "Follow", follows, true, Quick::No),
                control(TEST, "Test", ControlKind::Button, Quick::No),
            ]);
            controls
        }
    };
    Section {
        key: key.into(),
        title: title_of(devices),
        controls,
    }
}

/// A device section's title: the name given in Intiface with the model, or the
/// model alone, and how many share it.
fn title_of(devices: &[&Device]) -> String {
    let Some(first) = devices.first() else {
        return String::new();
    };
    let model = model_of(first);
    let name = match &first.own_name {
        Some(name) => format!("{name} ({model})"),
        None => model.to_string(),
    };
    match devices.len() {
        1 => name,
        count => format!("{name} × {count}"),
    }
}

/// The plugin's section, then one per device name Intiface knows.
pub fn sections(connection: Status, prefs: &Prefs, state: Option<&DeviceState>) -> Vec<Section> {
    let mut sections = vec![plugin_section(connection, prefs)];
    let Some(state) = state else {
        return sections;
    };

    for (key, devices) in state.groups() {
        sections.push(device_section(&key, &devices, state, prefs));
    }
    sections
}
