//! Test doubles: an Intiface server over TCP and over memory, the devices
//! it lists, and the streams and engine the tests run on.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::engine::{Connect, Engine};
use crate::prefs;
use crate::session::Session;
use crate::ws::{Endpoint, Link, OP_TEXT, decode_frame, encode_frame};

/// A message a client sent: its type name and body.
pub type Heard = (String, Value);

pub const DEVICE: &str = r#"{"DeviceIndex":0,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 1","StepCount":100},{"ActuatorType":"Oscillate","FeatureDescriptor":"Motor 2","StepCount":100}],"StopDeviceCmd":{}},"DeviceName":"Simulated 2-Motor Vibrator"}"#;
pub const VIBRATOR: &str = "Simulated 2-Motor Vibrator";

pub const STROKER: &str = r#"{"DeviceIndex":1,"DeviceMessageTimingGap":100,"DeviceMessages":{"LinearCmd":[{"ActuatorType":"Position","FeatureDescriptor":"Linear Axis","StepCount":1000}],"ScalarCmd":[{"ActuatorType":"Position","FeatureDescriptor":"Linear Axis","StepCount":1000}],"StopDeviceCmd":{}},"DeviceName":"Simulated Stroker"}"#;
pub const STROKER_NAME: &str = "Simulated Stroker";

/// A second device with the name of `DEVICE`.
pub const TWIN: &str = r#"{"DeviceIndex":7,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 1","StepCount":100}],"StopDeviceCmd":{}},"DeviceName":"Simulated 2-Motor Vibrator"}"#;
pub const TWIN_INDEX: u32 = 7;

/// The model of `DEVICE`, with a name given in Intiface.
pub const NAMED: &str = r#"{"DeviceIndex":8,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 1","StepCount":100}],"StopDeviceCmd":{}},"DeviceName":"Simulated 2-Motor Vibrator","DeviceDisplayName":"Left"}"#;
pub const NAMED_INDEX: u32 = 8;
/// Its section key.
pub const NAMED_KEY: &str = "Simulated 2-Motor Vibrator\u{1f}Left";

/// Another model with the name of `NAMED`.
pub const NAMESAKE: &str = r#"{"DeviceIndex":9,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor","StepCount":5}],"StopDeviceCmd":{}},"DeviceName":"Coarse","DeviceDisplayName":"Left"}"#;
pub const NAMESAKE_INDEX: u32 = 9;

/// A vibrator with only five steps.
pub const COARSE: &str = r#"{"DeviceIndex":3,"DeviceMessageTimingGap":100,"DeviceMessages":{"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor","StepCount":5}],"StopDeviceCmd":{}},"DeviceName":"Coarse"}"#;
pub const COARSE_NAME: &str = "Coarse";

/// A device whose two motors take only `RotateCmd`.
pub const ROTATOR: &str = r#"{"DeviceIndex":4,"DeviceMessageTimingGap":100,"DeviceMessages":{"RotateCmd":[{"ActuatorType":"Rotate","FeatureDescriptor":"Motor 1","StepCount":100},{"ActuatorType":"Rotate","FeatureDescriptor":"Motor 2","StepCount":10}],"StopDeviceCmd":{}},"DeviceName":"Rotator"}"#;
pub const ROTATOR_NAME: &str = "Rotator";

/// A vibrator with a second motor that takes only `RotateCmd`.
pub const NORA: &str = r#"{"DeviceIndex":5,"DeviceMessageTimingGap":100,"DeviceMessages":{"RotateCmd":[{"ActuatorType":"Rotate","FeatureDescriptor":"Motor 2","StepCount":20}],"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor 1","StepCount":20}],"StopDeviceCmd":{}},"DeviceName":"Nora"}"#;
pub const NORA_NAME: &str = "Nora";

/// A device with a vibrator and a position axis.
pub const HYBRID: &str = r#"{"DeviceIndex":2,"DeviceMessageTimingGap":100,"DeviceMessages":{"LinearCmd":[{"ActuatorType":"Position","FeatureDescriptor":"Axis","StepCount":1000}],"ScalarCmd":[{"ActuatorType":"Vibrate","FeatureDescriptor":"Motor","StepCount":100}],"StopDeviceCmd":{}},"DeviceName":"Hybrid"}"#;

const UPGRADE: &str = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n";
const HEAD_END: &[u8] = b"\r\n\r\n";
const READ_CHUNK: usize = 4096;

fn packet(body: Value) -> Vec<u8> {
    let text = Value::Array(vec![body]).to_string();
    encode_frame(OP_TEXT, text.as_bytes(), None)
}

fn server_info() -> Vec<u8> {
    packet(json!({"ServerInfo": {"Id": 1, "MessageVersion": 3, "MaxPingTime": 0}}))
}

fn device_list(devices: &[&str]) -> Vec<u8> {
    let devices: Vec<Value> = devices
        .iter()
        .map(|device| serde_json::from_str(device).unwrap())
        .collect();
    packet(json!({"DeviceList": {"Id": 3, "Devices": devices}}))
}

fn parse_message(payload: &[u8]) -> Heard {
    let packet: Value = serde_json::from_slice(payload).unwrap();
    let (kind, body) = packet[0].as_object().unwrap().iter().next().unwrap();
    (kind.clone(), body.clone())
}

/// The kind of each message.
pub fn kinds(heard: &[Heard]) -> Vec<&str> {
    heard.iter().map(|(kind, _)| kind.as_str()).collect()
}

/// A port nothing listens on.
pub fn dead_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// A server on a free port that upgrades, answers the handshake and the
/// device request with `DEVICE`, and reports each message it receives. One
/// test uses it, for the real connection; the others run over `Wire`.
pub fn serve() -> (u16, Receiver<Heard>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let list = device_list(&[DEVICE]);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; READ_CHUNK];
        let mut upgraded = false;
        loop {
            let n = match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            buf.extend_from_slice(&chunk[..n]);

            if !upgraded {
                let Some(end) = buf.windows(HEAD_END.len()).position(|w| w == HEAD_END) else {
                    continue;
                };
                buf.drain(..end + HEAD_END.len());
                stream.write_all(UPGRADE.as_bytes()).unwrap();
                upgraded = true;
            }
            while let Some((frame, used)) = decode_frame(&buf).unwrap() {
                buf.drain(..used);
                let (kind, body) = parse_message(&frame.payload);
                match kind.as_str() {
                    "RequestServerInfo" => stream.write_all(&server_info()).unwrap(),
                    "RequestDeviceList" => stream.write_all(&list).unwrap(),
                    _ => {}
                }
                let _ = tx.send((kind, body));
            }
        }
    });
    (port, rx)
}

impl Link for TcpStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        TcpStream::set_read_timeout(self, timeout).expect("set timeout");
    }
}

/// Connects over TCP, as the plugin does in the host.
pub struct StdConnect;

impl Connect for StdConnect {
    type Link = TcpStream;

    fn connect(&self, endpoint: &Endpoint) -> io::Result<TcpStream> {
        TcpStream::connect((endpoint.host.as_str(), endpoint.port))
    }
}

/// A scripted stream: reads what it was given, then reports a timeout.
pub struct Pipe {
    pub input: Vec<u8>,
    pub output: Vec<u8>,
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.input.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let n = buf.len().min(self.input.len());
        buf[..n].copy_from_slice(&self.input[..n]);
        self.input.drain(..n);
        Ok(n)
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Link for Pipe {
    fn set_read_timeout(&mut self, _: Option<Duration>) {}
}

/// What a test sees of a `Wire`: what the client wrote, a way to have the
/// server say more, and a switch that makes the client's writes fail.
#[derive(Clone, Default)]
pub struct Tap {
    broken: Arc<AtomicBool>,
    /// Whether the server closed the connection.
    closed: Arc<AtomicBool>,
    written: Arc<Mutex<Vec<u8>>>,
    /// What the server says next, unread so far.
    said: Arc<Mutex<Vec<u8>>>,
}

impl Tap {
    pub fn break_writes(&self) {
        self.broken.store(true, Ordering::SeqCst);
    }

    /// Has the server report `device` as just connected.
    pub fn add_device(&self, device: &str) {
        let device: Value = serde_json::from_str(device).unwrap();
        self.say(json!({ "DeviceAdded": device }));
    }

    /// Has the server report the device at `index` as gone.
    pub fn remove_device(&self, index: u32) {
        self.say(json!({"DeviceRemoved": {"Id": 0, "DeviceIndex": index}}));
    }

    /// Has the server answer the message `id` with an error.
    pub fn refuse(&self, id: &Value) {
        self.say(json!({"Error": {"Id": id, "ErrorCode": 4, "ErrorMessage": "no answer"}}));
    }

    /// Has the server close the connection.
    pub fn hang_up(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// A new connection starts whole.
    fn mend(&self) {
        self.broken.store(false, Ordering::SeqCst);
        self.closed.store(false, Ordering::SeqCst);
    }

    fn say(&self, message: Value) {
        self.said.lock().unwrap().extend(packet(message));
    }

    /// The messages written since the last call.
    pub fn heard(&self) -> Vec<Heard> {
        let mut written = self.written.lock().unwrap();
        if written.starts_with(b"GET ") {
            let end = written.windows(HEAD_END.len()).position(|w| w == HEAD_END);
            written.drain(..end.expect("a whole head") + HEAD_END.len());
        }
        let mut heard = Vec::new();
        while let Some((frame, used)) = decode_frame(&written).unwrap() {
            written.drain(..used);
            heard.push(parse_message(&frame.payload));
        }
        heard
    }
}

/// A server in memory: it has already said what a server says (upgrade,
/// handshake, `devices`); what the client writes goes to the `Tap`.
pub struct Wire {
    pipe: Pipe,
    tap: Tap,
}

impl Wire {
    fn new(devices: &[&str], tap: Tap) -> Wire {
        let mut input = UPGRADE.as_bytes().to_vec();
        input.extend(server_info());
        input.extend(device_list(devices));
        let pipe = Pipe {
            input,
            output: Vec::new(),
        };
        Wire { pipe, tap }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.tap.closed.load(Ordering::SeqCst) {
            return Ok(0);
        }
        self.pipe.input.append(&mut self.tap.said.lock().unwrap());
        self.pipe.read(buf)
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.tap.broken.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.tap.written.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Link for Wire {
    fn set_read_timeout(&mut self, _: Option<Duration>) {}
}

/// Connects to a `Wire` listing `devices`, each time anew.
pub struct Scripted {
    pub tap: Tap,
    pub devices: Vec<&'static str>,
}

impl Connect for Scripted {
    type Link = Wire;

    fn connect(&self, _: &Endpoint) -> io::Result<Wire> {
        self.tap.mend();
        Ok(Wire::new(&self.devices, self.tap.clone()))
    }
}

/// A session over a `Wire` listing `devices`, its handshake already heard.
/// The device list is read by the session's first `poll` or `drive`.
pub fn wired(devices: &[&str]) -> (Session<Wire>, Tap) {
    let tap = Tap::default();
    let endpoint = Endpoint::parse("ws://127.0.0.1:1").unwrap();
    let session = Session::open(Wire::new(devices, tap.clone()), &endpoint, 1).unwrap();
    tap.heard();
    (session, tap)
}

/// An engine on a `Wire` listing `devices`, following `follow` (a choice
/// value) at `percent` strength. It connects on its first call.
pub fn scripted_engine(
    devices: &[&'static str],
    follow: &str,
    percent: f32,
) -> (Engine<Scripted>, Tap) {
    let tap = Tap::default();
    let endpoint = Endpoint::parse("ws://127.0.0.1:1").unwrap();
    let connector = Scripted {
        tap: tap.clone(),
        devices: devices.to_vec(),
    };
    let mut engine = Engine::new(connector, endpoint);
    engine.act("", prefs::STRENGTH, percent, "").unwrap();
    engine.act("", prefs::FOLLOW, 0.0, follow).unwrap();
    (engine, tap)
}
