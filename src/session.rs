//! One live Buttplug connection: handshake, the device list, and commands
//! that only go out when a device's step changed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::follow::Span;
use crate::protocol::{self, Actuator, Device, Incoming, Scalar, Stroke, Turn};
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

/// How long a device rests after Intiface could not drive it.
const FAULT_REST: Duration = Duration::from_secs(2);
/// Sent commands kept, to tell which device an error is about. Intiface
/// answers within a few.
const MAX_ORDERS: usize = 64;

/// The key of a device that names itself nothing.
const DEFAULT_NAME: &str = "Device";

/// A step per (device, motor).
type Steps = BTreeMap<(u32, u32), u32>;

/// What a panel can show: Intiface's devices and what was last sent to them.
#[derive(Debug, Default, Clone)]
pub struct DeviceState {
    pub devices: BTreeMap<u32, Device>,
    /// The step last sent per (device, actuator); absent means 0.
    sent: Steps,
    /// The same for the motors a `RotateCmd` drives, which count on their own.
    turned: Steps,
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

/// Between the model and the name in the section key of a named device; neither
/// can be typed with it.
const KEY_MARK: char = '\u{1f}';

/// A device's section key in the panel: its model, with the name given to it in
/// Intiface if it has one. The model stays in it so that the devices of a
/// section share all they go by, whichever of them are connected.
fn key_of(device: &Device) -> String {
    let model = model_of(device);
    match &device.own_name {
        Some(name) => format!("{model}{KEY_MARK}{name}"),
        None => model.to_string(),
    }
}

/// What a device calls itself.
pub fn model_of(device: &Device) -> &str {
    match device.name.is_empty() {
        true => DEFAULT_NAME,
        false => &device.name,
    }
}

fn step_in(held: &Steps, device: u32, motor: u32) -> u32 {
    held.get(&(device, motor)).copied().unwrap_or(0)
}

/// Sets the `motors` of `device` to `level` within `span` in `held`; each with
/// its new value from 0 to 1, or none when no step changed. They all go in one
/// command.
fn change<'a>(
    held: &mut Steps,
    device: &Device,
    motors: &'a [Actuator],
    level: f32,
    span: Span,
) -> Vec<(&'a Actuator, f64)> {
    let steps: Vec<(&Actuator, u32)> = motors
        .iter()
        .map(|motor| {
            let before = step_in(held, device.index, motor.index);
            (motor, span.step(level, motor.steps, before))
        })
        .collect();
    let same = |(motor, step): &(&Actuator, u32)| step_in(held, device.index, motor.index) == *step;
    if steps.iter().all(same) {
        return Vec::new();
    }

    held.extend(
        steps
            .iter()
            .map(|(motor, step)| ((device.index, motor.index), *step)),
    );
    steps
        .into_iter()
        .map(|(motor, step)| (motor, step as f64 / motor.steps as f64))
        .collect()
}

/// What goes out to one device on one call.
#[derive(Default)]
struct Orders {
    scalars: Vec<Scalar>,
    turns: Vec<Turn>,
    strokes: Vec<Stroke>,
}

impl Orders {
    fn is_empty(&self) -> bool {
        self.scalars.is_empty() && self.turns.is_empty() && self.strokes.is_empty()
    }
}

impl DeviceState {
    /// The devices by section key, in the order Intiface lists them. Devices of
    /// one name share a section: but for a name given to it in Intiface, nothing
    /// lasting tells them apart, so a limit set for one must hold for both.
    pub fn groups(&self) -> Vec<(String, Vec<&Device>)> {
        let mut groups: Vec<(String, Vec<&Device>)> = Vec::new();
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

    /// The model of the devices in the section `key`; without any connected, the
    /// key itself.
    pub fn model_in<'a>(&'a self, key: &'a str) -> &'a str {
        self.devices
            .values()
            .find(|device| key_of(device) == key)
            .map_or(key, model_of)
    }

    /// The last value sent to a device, from 0 to 1: its strongest motor,
    /// or for an axis its position (following a level) or stroke length (on
    /// the beat).
    pub fn now(&self, device: &Device) -> f32 {
        let share = |held: &Steps, motor: &Actuator| {
            step_in(held, device.index, motor.index) as f32 / motor.steps as f32
        };
        let scalars = device
            .actuators
            .iter()
            .map(|motor| share(&self.sent, motor));
        let turns = device
            .rotators
            .iter()
            .map(|motor| share(&self.turned, motor));
        let swing = self.beating.get(&device.index);
        let axes = device.axes.iter().map(|axis| match swing {
            Some(swing) => swing.length,
            None => self
                .axes
                .get(&(device.index, axis.index))
                .copied()
                .unwrap_or(0.0),
        });
        scalars.chain(turns).chain(axes).fold(0.0, f32::max)
    }

    /// Forgets what was sent to a device, as when it stopped or went away.
    fn forget(&mut self, index: u32) {
        self.sent.retain(|(device, _), _| *device != index);
        self.turned.retain(|(device, _), _| *device != index);
        self.axes.retain(|(device, _), _| *device != index);
        self.sent_at.remove(&index);
        self.beating.remove(&index);
    }

    fn forget_all(&mut self) {
        self.sent.clear();
        self.turned.clear();
        self.axes.clear();
        self.sent_at.clear();
        self.beating.clear();
    }

    /// The scalars to send so `device` sits at `level` within `span`; none when
    /// no step changed.
    fn scalars(&mut self, device: &Device, level: f32, span: Span) -> Vec<Scalar> {
        change(&mut self.sent, device, &device.actuators, level, span)
            .into_iter()
            .map(|(actuator, value)| Scalar {
                index: actuator.index,
                kind: actuator.kind.clone(),
                value,
            })
            .collect()
    }

    /// Like `scalars`, for the motors only a `RotateCmd` drives.
    fn turns(&mut self, device: &Device, level: f32, span: Span) -> Vec<Turn> {
        change(&mut self.turned, device, &device.rotators, level, span)
            .into_iter()
            .map(|(rotator, speed)| Turn {
                index: rotator.index,
                speed,
            })
            .collect()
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
            let step = drive.axis().step(drive.level, axis.steps, 0);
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
    /// The strength is below the first step of every motor.
    TooWeak,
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
    /// The device each of the last commands was for, by message id.
    orders: BTreeMap<u32, u32>,
    /// Devices Intiface could not drive that are still to be stopped.
    faulty: Vec<u32>,
    /// Until when a device that failed is left alone.
    resting: BTreeMap<u32, Instant>,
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
            orders: BTreeMap::new(),
            faulty: Vec::new(),
            resting: BTreeMap::new(),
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
            self.stop_faulty()?;
        }
        Ok(())
    }

    /// Stops each device a command failed for: how it runs now is unknown.
    fn stop_faulty(&mut self) -> Result<(), String> {
        let faulty = std::mem::take(&mut self.faulty);
        let until = Instant::now() + FAULT_REST;
        self.resting
            .extend(faulty.iter().map(|index| (*index, until)));
        self.stop_devices(&faulty)
    }

    /// Whether a device failed a moment ago.
    fn rests(&self, index: u32, now: Instant) -> bool {
        self.resting.get(&index).is_some_and(|until| now < *until)
    }

    /// The id of a command that drives `device`.
    fn take_order(&mut self, device: u32) -> u32 {
        let id = self.take_id();
        self.orders.insert(id, device);
        while self.orders.len() > MAX_ORDERS {
            self.orders.pop_first();
        }
        id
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
            Incoming::Error { id, why } => {
                kopuz_plugin_sdk::warn!("Intiface reported: {why}");
                self.faulty.extend(self.orders.remove(&id));
            }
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
    /// `drive_for` gives for its section key and its model (`None` leaves it
    /// alone), within its timing gap: a command for its motors when a step
    /// changed, strokes for its axes.
    pub fn drive(
        &mut self,
        mut drive_for: impl FnMut(&str, &str) -> Option<Drive>,
    ) -> Result<(), String> {
        self.drain()?;
        self.ping_if_due()?;

        let mut commands = Vec::new();
        let now = Instant::now();
        let devices: Vec<Device> = self.state.devices.values().cloned().collect();
        for device in devices {
            let ready = self.state.gap_passed(&device, now) && !self.rests(device.index, now);
            if !device.supported() || !ready {
                continue;
            }
            let Some(drive) = drive_for(&key_of(&device), model_of(&device)) else {
                continue;
            };
            let orders = Orders {
                scalars: self.state.scalars(&device, drive.level, drive.motor()),
                turns: self.state.turns(&device, drive.level, drive.motor()),
                strokes: self.state.strokes(&device, &drive, now),
            };
            if orders.is_empty() {
                continue;
            }
            self.state.sent_at.insert(device.index, now);
            commands.push((device.index, orders));
        }
        for (device, orders) in commands {
            self.send_orders(device, &orders)?;
        }
        Ok(())
    }

    /// One message per kind of command that has something to say.
    fn send_orders(&mut self, device: u32, orders: &Orders) -> Result<(), String> {
        if !orders.scalars.is_empty() {
            let id = self.take_order(device);
            self.send(&protocol::scalar_cmd(id, device, &orders.scalars))?;
        }
        if !orders.turns.is_empty() {
            let id = self.take_order(device);
            self.send(&protocol::rotate_cmd(id, device, &orders.turns))?;
        }
        if !orders.strokes.is_empty() {
            let id = self.take_order(device);
            self.send(&protocol::linear_cmd(id, device, &orders.strokes))?;
        }
        Ok(())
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
        if !devices.iter().any(|device| moves(device, span)) {
            return Err(TestError::TooWeak);
        }
        for device in &devices {
            let orders = Orders {
                scalars: self.state.scalars(device, 1.0, span),
                turns: self.state.turns(device, 1.0, span),
                ..Orders::default()
            };
            self.send_orders(device.index, &orders)
                .map_err(TestError::Send)?;
        }

        let half = hold / 2;
        let duration_ms = half.as_millis() as u32;
        let (top, bottom) = stroke_ends(strength);
        for position in [top, bottom] {
            for device in &devices {
                let orders = Orders {
                    strokes: axis_strokes(device, position, duration_ms),
                    ..Orders::default()
                };
                self.send_orders(device.index, &orders)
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

/// Whether `device` does anything at the top of `span`: an axis always strokes,
/// a motor needs a step within the cap.
fn moves(device: &Device, span: Span) -> bool {
    let mut motors = device.actuators.iter().chain(&device.rotators);
    !device.axes.is_empty() || motors.any(|motor| span.step(1.0, motor.steps, 0) > 0)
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
                Incoming::Error { why, .. } => return Err(format!("the server refused: {why}")),
                _ => {}
            }
        }
    }
    Err("the server did not answer the handshake".to_string())
}

#[cfg(test)]
mod tests;
