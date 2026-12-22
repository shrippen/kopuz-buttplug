//! One live Buttplug connection: handshake, the device list, and commands
//! that only go out when a device's step changed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::follow::Span;
use crate::protocol::{self, Device, Incoming, Scalar, Stroke};
use crate::ws::{Endpoint, Link, WebSocket};

/// How long each wait for the server's `ServerInfo` is, and how many.
const INFO_WAIT: Duration = Duration::from_secs(1);
const INFO_TRIES: u32 = 5;
/// A drain waits this long for more; a quiet socket costs one wait per call.
const DRAIN_WAIT: Duration = Duration::from_millis(1);
const MAX_DRAIN: u32 = 32;
/// The audio calls come about every 50 ms; a ping goes out three times per
/// `MaxPingTime`.
const CALL_MS: u32 = 50;
const PINGS_PER_WINDOW: u32 = 3;

/// A stroke covers the time to the next beat, guessed from the last interval.
const STROKE_MIN_MS: u128 = 250;
const STROKE_MAX_MS: u128 = 1000;
const STROKE_DEFAULT_MS: u32 = 500;
/// An axis closer than this to its new position, in steps, stays.
const HALF_STEP: f32 = 0.5;
/// Where a stroker's strokes are centred.
const MIDDLE: f64 = 0.5;

/// The key of a device that names itself nothing.
const DEFAULT_NAME: &str = "Device";

/// What a panel can show: Intiface's devices and what was last sent to them.
#[derive(Debug, Default, Clone)]
pub struct DeviceState {
    pub devices: BTreeMap<u32, Device>,
    /// The step last sent per (device, actuator); absent means 0.
    sent: BTreeMap<(u32, u32), u32>,
    /// When a device was last sent a command, for its timing gap.
    sent_at: BTreeMap<u32, Instant>,
    /// The position last sent per (device, axis); absent means 0.
    axes: BTreeMap<(u32, u32), f32>,
    /// The last beat stroke per device, while it follows the beat.
    beating: BTreeMap<u32, Swing>,
}

/// A stroke on a beat.
#[derive(Debug, Clone, Copy)]
struct Swing {
    at: Instant,
    end: End,
    length: f32,
}

/// The end of its stroke an axis went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    High,
    Low,
}

/// Whether a device follows the beat, and if so whether one just came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beat {
    Off,
    Wait,
    Hit,
}

/// What one device is asked to do on one call.
#[derive(Debug, Clone, Copy)]
pub struct Drive {
    /// What it follows, from 0 to 1, before any strength.
    pub level: f32,
    /// The strongest it may get, from 0 to 1; also how long a stroke on the
    /// beat is.
    pub strength: f32,
    /// The least its motors run at while there is music. An axis has no use
    /// for one: its value is a place.
    pub floor: f32,
    pub beat: Beat,
}

impl Drive {
    /// The strengths a motor runs between.
    fn motor(&self) -> Span {
        Span {
            floor: self.floor,
            cap: self.strength,
        }
    }

    /// The places an axis moves between.
    fn axis(&self) -> Span {
        Span {
            floor: 0.0,
            cap: self.strength,
        }
    }
}

/// A device's section key in the panel: its name.
fn key_of(device: &Device) -> &str {
    match device.name.is_empty() {
        true => DEFAULT_NAME,
        false => &device.name,
    }
}

impl DeviceState {
    fn sent_step(&self, device: u32, actuator: u32) -> u32 {
        self.sent.get(&(device, actuator)).copied().unwrap_or(0)
    }

    /// The devices by section key, in the order Intiface lists them. Devices of
    /// one name share a section: Intiface promises no lasting mark to tell them
    /// apart by, so a limit set for one must hold for both.
    pub fn groups(&self) -> Vec<(&str, Vec<&Device>)> {
        let mut groups: Vec<(&str, Vec<&Device>)> = Vec::new();
        for device in self.devices.values() {
            let key = key_of(device);
            match groups.iter_mut().find(|(held, _)| *held == key) {
                Some((_, devices)) => devices.push(device),
                None => groups.push((key, vec![device])),
            }
        }
        groups
    }

    /// The devices in the section `key`.
    pub fn indices_of(&self, key: &str) -> Vec<u32> {
        self.devices
            .values()
            .filter(|device| key_of(device) == key)
            .map(|device| device.index)
            .collect()
    }

    /// The last value sent to a device, from 0 to 1: its strongest actuator,
    /// or for an axis its position (following a level) or stroke length (on
    /// the beat).
    pub fn now(&self, device: &Device) -> f32 {
        let scalars = device.actuators.iter().map(|actuator| {
            self.sent_step(device.index, actuator.index) as f32 / actuator.steps as f32
        });
        let swing = self.beating.get(&device.index);
        let axes = device.axes.iter().map(|axis| match swing {
            Some(swing) => swing.length,
            None => self
                .axes
                .get(&(device.index, axis.index))
                .copied()
                .unwrap_or(0.0),
        });
        scalars.chain(axes).fold(0.0, f32::max)
    }

    /// Forgets what was sent to a device, as when it stopped or went away.
    fn forget(&mut self, index: u32) {
        self.sent.retain(|(device, _), _| *device != index);
        self.axes.retain(|(device, _), _| *device != index);
        self.sent_at.remove(&index);
        self.beating.remove(&index);
    }

    fn forget_all(&mut self) {
        self.sent.clear();
        self.axes.clear();
        self.sent_at.clear();
        self.beating.clear();
    }

    /// The scalars to send so `device` sits at `level` within `span`; none when
    /// no step changed.
    fn scalars(&mut self, device: &Device, level: f32, span: Span) -> Vec<Scalar> {
        let steps: Vec<u32> = device
            .actuators
            .iter()
            .map(|actuator| span.step(level, actuator.steps))
            .collect();
        let changed = device
            .actuators
            .iter()
            .zip(&steps)
            .any(|(actuator, step)| self.sent_step(device.index, actuator.index) != *step);
        if !changed {
            return Vec::new();
        }

        // Every actuator goes in the one command, all at the same level.
        let mut scalars = Vec::new();
        for (actuator, step) in device.actuators.iter().zip(&steps) {
            self.sent.insert((device.index, actuator.index), *step);
            scalars.push(Scalar {
                index: actuator.index,
                kind: actuator.kind.clone(),
                value: *step as f64 / actuator.steps as f64,
            });
        }
        scalars
    }

    /// The strokes to send for `drive`: a level moves the axes to it over the
    /// device's timing gap, a beat swings them to the other end.
    fn strokes(&mut self, device: &Device, drive: &Drive, now: Instant) -> Vec<Stroke> {
        match drive.beat {
            Beat::Off => {
                self.beating.remove(&device.index);
                self.follow_strokes(device, drive)
            }
            Beat::Wait => Vec::new(),
            Beat::Hit => self.beat_strokes(device, drive.strength, now),
        }
    }

    fn follow_strokes(&mut self, device: &Device, drive: &Drive) -> Vec<Stroke> {
        let mut strokes = Vec::new();
        for axis in &device.axes {
            let step = drive.axis().step(drive.level, axis.steps);
            let position = step as f32 / axis.steps as f32;
            let before = self.axes.get(&(device.index, axis.index)).copied();
            let apart = (before.unwrap_or(0.0) - position).abs() * axis.steps as f32;
            if apart < HALF_STEP {
                continue;
            }
            self.axes.insert((device.index, axis.index), position);
            strokes.push(Stroke {
                index: axis.index,
                position: position.into(),
                duration_ms: device.timing_gap_ms,
            });
        }
        strokes
    }

    /// Swings each axis to the end it is not at (high first), over about the
    /// time since the last beat, which is when the next is expected.
    fn beat_strokes(&mut self, device: &Device, strength: f32, now: Instant) -> Vec<Stroke> {
        let last = self.beating.get(&device.index);
        let duration_ms = last.map_or(STROKE_DEFAULT_MS, |swing| {
            now.duration_since(swing.at)
                .as_millis()
                .clamp(STROKE_MIN_MS, STROKE_MAX_MS) as u32
        });
        let (top, bottom) = stroke_ends(strength);
        let (end, position) = match last.map(|swing| swing.end) {
            Some(End::High) => (End::Low, bottom),
            Some(End::Low) | None => (End::High, top),
        };
        let swing = Swing {
            at: now,
            end,
            length: strength,
        };
        self.beating.insert(device.index, swing);

        for axis in &device.axes {
            self.axes
                .insert((device.index, axis.index), position as f32);
        }
        axis_strokes(device, position, duration_ms)
    }

    /// Whether the device's timing gap has passed since its last command.
    fn gap_passed(&self, device: &Device, now: Instant) -> bool {
        let gap = Duration::from_millis(device.timing_gap_ms.into());
        self.sent_at
            .get(&device.index)
            .is_none_or(|at| now.duration_since(*at) >= gap)
    }
}

/// Why a device's test did not complete.
#[derive(Debug)]
pub enum TestError {
    /// The device has nothing to drive.
    Undrivable,
    /// The connection failed.
    Send(String),
}

pub struct Session<L: Link> {
    socket: WebSocket<L>,
    next_id: u32,
    pub state: DeviceState,
    /// Calls between pings; `None` when the server wants none.
    ping_every: Option<u32>,
    calls: u32,
}

impl<L: Link> Session<L> {
    /// Upgrades `link`, shakes hands and asks for devices.
    pub fn open(link: L, endpoint: &Endpoint, seed: u64) -> Result<Self, String> {
        let mut socket = WebSocket::connect(link, endpoint, seed).map_err(|e| e.to_string())?;
        socket
            .send_text(&protocol::handshake(protocol::HANDSHAKE_ID))
            .map_err(|e| e.to_string())?;
        let max_ping_ms = wait_for_info(&mut socket)?;

        let mut session = Session {
            socket,
            next_id: protocol::HANDSHAKE_ID + 1,
            state: DeviceState::default(),
            ping_every: (max_ping_ms > 0)
                .then(|| (max_ping_ms / PINGS_PER_WINDOW / CALL_MS).max(1)),
            calls: 0,
        };
        let scan = protocol::start_scanning(session.take_id());
        session.send(&scan)?;
        let list = protocol::request_device_list(session.take_id());
        session.send(&list)?;
        Ok(session)
    }

    fn take_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn send(&mut self, text: &str) -> Result<(), String> {
        self.socket.send_text(text).map_err(|e| e.to_string())
    }

    /// Reads what the server sent, so its buffer never fills.
    fn drain(&mut self) -> Result<(), String> {
        for _ in 0..MAX_DRAIN {
            let Some(text) = self
                .socket
                .next_text(DRAIN_WAIT)
                .map_err(|e| e.to_string())?
            else {
                return Ok(());
            };
            for message in protocol::parse(&text) {
                self.apply(message);
            }
        }
        Ok(())
    }

    fn apply(&mut self, message: Incoming) {
        match message {
            Incoming::DeviceList(devices) => {
                self.state.devices = devices.into_iter().map(|d| (d.index, d)).collect();
            }
            Incoming::DeviceAdded(device) => {
                self.state.devices.insert(device.index, device);
            }
            Incoming::DeviceRemoved(index) => {
                self.state.devices.remove(&index);
                self.state.forget(index);
            }
            Incoming::Error(why) => kopuz_plugin_sdk::warn!("Intiface reported: {why}"),
            Incoming::ServerInfo { .. } => {}
        }
    }

    fn ping_if_due(&mut self) -> Result<(), String> {
        let Some(every) = self.ping_every else {
            return Ok(());
        };
        self.calls += 1;
        if self.calls < every {
            return Ok(());
        }
        self.calls = 0;
        let ping = protocol::ping(self.take_id());
        self.send(&ping)
    }

    /// Reads what the server sent, for a panel that only looks.
    pub fn poll(&mut self) -> Result<(), String> {
        self.drain()
    }

    /// Reads the server, keeps it pinged and sends each device what
    /// `drive_for` gives for its key (`None` leaves it alone), within its
    /// timing gap: a scalar command when a step changed, strokes for its axes.
    pub fn drive(
        &mut self,
        mut drive_for: impl FnMut(&str) -> Option<Drive>,
    ) -> Result<(), String> {
        self.drain()?;
        self.ping_if_due()?;

        let mut commands = Vec::new();
        let now = Instant::now();
        let devices: Vec<Device> = self.state.devices.values().cloned().collect();
        for device in devices {
            if !device.supported() || !self.state.gap_passed(&device, now) {
                continue;
            }
            let Some(drive) = drive_for(key_of(&device)) else {
                continue;
            };
            let scalars = self.state.scalars(&device, drive.level, drive.motor());
            let strokes = self.state.strokes(&device, &drive, now);
            if scalars.is_empty() && strokes.is_empty() {
                continue;
            }
            self.state.sent_at.insert(device.index, now);
            commands.push((device.index, scalars, strokes));
        }
        for (device, scalars, strokes) in commands {
            self.send_scalars(device, &scalars)?;
            self.send_strokes(device, &strokes)?;
        }
        Ok(())
    }

    fn send_scalars(&mut self, device: u32, scalars: &[Scalar]) -> Result<(), String> {
        if scalars.is_empty() {
            return Ok(());
        }
        let command = protocol::scalar_cmd(self.take_id(), device, scalars);
        self.send(&command)
    }

    fn send_strokes(&mut self, device: u32, strokes: &[Stroke]) -> Result<(), String> {
        if strokes.is_empty() {
            return Ok(());
        }
        let command = protocol::linear_cmd(self.take_id(), device, strokes);
        self.send(&command)
    }

    pub fn scan(&mut self) -> Result<(), String> {
        let scan = protocol::start_scanning(self.take_id());
        self.send(&scan)
    }

    /// Stops the devices at `indices`; one that cannot be told does not keep
    /// the others from it.
    pub fn stop_devices(&mut self, indices: &[u32]) -> Result<(), String> {
        let mut stopped = Ok(());
        for index in indices {
            self.state.forget(*index);
            let stop = protocol::stop_device(self.take_id(), *index);
            stopped = stopped.and(self.send(&stop));
        }
        stopped
    }

    /// Drives the devices at `indices` together at `strength` for `hold`, then
    /// stops them; the stop goes out even when the drive failed. An axis
    /// strokes out and back, each in half of `hold`.
    pub fn test(
        &mut self,
        indices: &[u32],
        strength: f32,
        hold: Duration,
    ) -> Result<(), TestError> {
        let driven = self.test_drive(indices, strength, hold);
        let stopped = self.stop_devices(indices).map_err(TestError::Send);
        // A failed send outranks a refused drive: it must close the link.
        stopped.and(driven)
    }

    fn test_drive(
        &mut self,
        indices: &[u32],
        strength: f32,
        hold: Duration,
    ) -> Result<(), TestError> {
        let devices: Vec<Device> = indices
            .iter()
            .filter_map(|index| self.state.devices.get(index))
            .filter(|device| device.supported())
            .cloned()
            .collect();
        if devices.is_empty() {
            return Err(TestError::Undrivable);
        }
        let span = Span {
            floor: 0.0,
            cap: strength,
        };
        for device in &devices {
            let scalars = self.state.scalars(device, 1.0, span);
            self.send_scalars(device.index, &scalars)
                .map_err(TestError::Send)?;
        }

        let half = hold / 2;
        let duration_ms = half.as_millis() as u32;
        let (top, bottom) = stroke_ends(strength);
        for position in [top, bottom] {
            for device in &devices {
                let strokes = axis_strokes(device, position, duration_ms);
                self.send_strokes(device.index, &strokes)
                    .map_err(TestError::Send)?;
            }
            std::thread::sleep(half);
        }
        Ok(())
    }

    pub fn stop_all(&mut self) -> Result<(), String> {
        self.state.forget_all();
        let stop = protocol::stop_all(self.take_id());
        self.send(&stop)
    }
}

/// The two ends of a stroke as long as `strength`, centred on `MIDDLE`:
/// (high, low).
fn stroke_ends(strength: f32) -> (f64, f64) {
    let half = f64::from(strength) / 2.0;
    (MIDDLE + half, MIDDLE - half)
}

/// One stroke per axis of `device`, all to `position`.
fn axis_strokes(device: &Device, position: f64, duration_ms: u32) -> Vec<Stroke> {
    device
        .axes
        .iter()
        .map(|axis| Stroke {
            index: axis.index,
            position,
            duration_ms,
        })
        .collect()
}

fn wait_for_info<L: Link>(socket: &mut WebSocket<L>) -> Result<u32, String> {
    for _ in 0..INFO_TRIES {
        let Some(text) = socket.next_text(INFO_WAIT).map_err(|e| e.to_string())? else {
            continue;
        };
        for message in protocol::parse(&text) {
            match message {
                Incoming::ServerInfo { max_ping_ms } => return Ok(max_ping_ms),
                Incoming::Error(why) => return Err(format!("the server refused: {why}")),
                _ => {}
            }
        }
    }
    Err("the server did not answer the handshake".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testkit::{DEVICE, HYBRID, Heard, STROKER, Tap, kinds, wired};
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
        session.drive(|_| Some(drive)).unwrap();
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
            actuators: Vec::new(),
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
        let keys: Vec<&str> = state.groups().into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["Toy", "Other", "Device"]);
        assert_eq!(state.indices_of("Toy"), [0, 1]);
        assert_eq!(state.indices_of("Device"), [3]);
        assert!(state.indices_of("Toy#1").is_empty());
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
}
