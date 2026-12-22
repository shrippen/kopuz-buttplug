//! The plugin's logic over any way of connecting: follows the music, keeps a
//! session open and reopens it after an error.

use std::io;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kopuz_plugin_sdk::SourceError;
use kopuz_plugin_sdk::integration::Section;

use crate::follow::{Follow, Followers, Sample, Trail};
use crate::panel::{self, Status, UNREACHABLE};
use crate::prefs::{Action, Prefs};
use crate::session::{Beat, DeviceState, Drive, Session, TestError};
use crate::ws::{Endpoint, Link};

/// Calls (about 50 ms each) to wait after a failure, doubling up to the max.
const BACKOFF_MIN: u32 = 40;
const BACKOFF_MAX: u32 = 600;
/// A panel poll comes about every 200 ms, four audio calls' worth.
const PANEL_TICKS: u32 = 4;
/// Music this late has stopped, whether or not kopuz said so: between two
/// tracks it says nothing. Six audio calls' worth.
const DRY_AFTER: Duration = Duration::from_millis(300);
/// How long a device's test button drives it.
const TEST_HOLD: Duration = Duration::from_millis(500);

const UNDRIVABLE: &str = "that device cannot be driven";
const TOO_WEAK: &str = "the strength is below the first step of that device; set it higher";

pub trait Connect {
    type Link: Link;

    fn connect(&self, endpoint: &Endpoint) -> io::Result<Self::Link>;
}

/// Whether kopuz plays, as far as it said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Music {
    Playing,
    Halted,
}

pub struct Engine<C: Connect> {
    connection: Connection<C>,
    followers: Followers,
    /// What the followers gave lately, for devices with a delay.
    trail: Trail,
    music: Music,
    prefs: Prefs,
}

/// The one session with Intiface, and when to try for another.
struct Connection<C: Connect> {
    connector: C,
    endpoint: Endpoint,
    session: Option<Session<C::Link>>,
    /// Calls left before the next attempt to connect.
    wait: u32,
    penalty: u32,
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x9E37_79B9, |since| since.as_nanos() as u64)
}

impl<C: Connect> Connection<C> {
    fn open(&self) -> Result<Session<C::Link>, String> {
        let link = self
            .connector
            .connect(&self.endpoint)
            .map_err(|e| e.to_string())?;
        Session::open(link, &self.endpoint, seed())
    }

    /// Drops the session, if any, and waits before the next.
    fn fail(&mut self, why: &str) {
        kopuz_plugin_sdk::warn!("Intiface Central: {why}");
        // Intiface stops the devices of a client that goes; where the
        // connection still carries it, they are told first.
        if let Some(mut session) = self.session.take() {
            let _ = session.stop_all();
        }
        self.penalty = (self.penalty * 2).clamp(BACKOFF_MIN, BACKOFF_MAX);
        self.wait = self.penalty;
    }

    /// The session, opened if the backoff allows; each call counts `ticks`
    /// audio calls towards the end of the backoff.
    fn ready(&mut self, ticks: u32) -> Option<&mut Session<C::Link>> {
        if self.session.is_none() && self.wait > 0 {
            self.wait = self.wait.saturating_sub(ticks);
            return None;
        }
        self.now()
    }

    /// The session, opened now if need be, whatever the backoff says.
    fn now(&mut self) -> Option<&mut Session<C::Link>> {
        if self.session.is_none() {
            match self.open() {
                Ok(session) => {
                    self.session = Some(session);
                    self.penalty = 0;
                }
                Err(why) => self.fail(&why),
            }
        }
        self.session.as_mut()
    }
}

impl<C: Connect> Engine<C> {
    pub fn new(connector: C, endpoint: Endpoint) -> Self {
        Engine {
            connection: Connection {
                connector,
                endpoint,
                session: None,
                wait: 0,
                penalty: 0,
            },
            followers: Followers::default(),
            trail: Trail::default(),
            music: Music::Playing,
            prefs: Prefs::default(),
        }
    }

    /// Whether a server answers at the address; the connection is dropped again.
    pub fn check(&self) -> Result<(), SourceError> {
        let Endpoint { host, port, .. } = &self.connection.endpoint;
        self.connection
            .open()
            .map(drop)
            .map_err(|why| SourceError::Backend(format!("{UNREACHABLE} ({host}:{port}: {why})")))
    }

    fn fail(&mut self, why: &str) {
        self.connection.fail(why);
        self.followers.reset();
        self.trail.clear();
    }

    /// Drives the devices to follow `samples`. After a halt it waits for the
    /// music to go on: kopuz may still have older samples queued.
    pub fn audio(&mut self, samples: &[Sample]) {
        if self.music == Music::Halted {
            return;
        }
        self.trail
            .push(Instant::now(), self.followers.feed(samples));
        let (prefs, trail) = (&self.prefs, &self.trail);
        let Some(session) = self.connection.ready(1) else {
            return;
        };
        if let Err(why) = session.drive(|key, models| drive_for(prefs, trail, key, models)) {
            self.fail(&why);
        }
    }

    /// What to show; reads the server and connects when the backoff allows,
    /// but never drives a device.
    pub fn panel(&mut self) -> Vec<Section> {
        let polled = self.connection.ready(PANEL_TICKS).map(Session::poll);
        if let Some(Err(why)) = polled {
            self.fail(&why);
        }

        let session = self.connection.session.as_ref();
        let status = match session {
            Some(_) => Status::Connected,
            None if self.connection.penalty == 0 => Status::Connecting,
            None => Status::Unreachable,
        };
        let state = session.map(|session| &session.state);
        panel::sections(status, &self.prefs, state)
    }

    /// Takes a change from the panel.
    pub fn act(
        &mut self,
        section: &str,
        control: &str,
        value: f32,
        text: &str,
    ) -> Result<(), SourceError> {
        match self.prefs.act(section, control, value, text)? {
            Action::Nothing => {}
            Action::StopAll => self.stop(),
            Action::StopDevice(key) => self.stop_device(&key),
            Action::Scan => return self.scan(),
            Action::Test(key) => return self.test(&key),
        }
        Ok(())
    }

    fn unreachable() -> SourceError {
        SourceError::Backend(UNREACHABLE.into())
    }

    fn scan(&mut self) -> Result<(), SourceError> {
        let Some(session) = self.connection.now() else {
            return Err(Self::unreachable());
        };
        session.scan().map_err(|why| {
            self.fail(&why);
            SourceError::Backend(why)
        })
    }

    /// Stops the devices of one section that was turned off, if any is
    /// connected, and with them those that go by its settings.
    fn stop_device(&mut self, key: &str) {
        let Some(session) = self.connection.session.as_mut() else {
            return;
        };
        let indices = off_with(&self.prefs, &session.state, key);
        if let Err(why) = session.stop_devices(&indices) {
            self.fail(&why);
        }
    }

    /// Drives the devices of one section at the master times their own cap for
    /// a moment.
    fn test(&mut self, key: &str) -> Result<(), SourceError> {
        let session = self.connection.session.as_ref();
        let models = session.map_or_else(Vec::new, |session| session.state.models_of(key));
        let Some(value) = strength_of(&self.prefs, key, &models) else {
            return Err(SourceError::InvalidInput(
                "turn Active and the device on first".into(),
            ));
        };
        let Some(session) = self.connection.now() else {
            return Err(Self::unreachable());
        };
        let indices = session.state.indices_of(key);
        if indices.is_empty() {
            return Err(SourceError::InvalidInput(
                "that device is not connected".into(),
            ));
        }
        session
            .test(&indices, value, TEST_HOLD)
            .map_err(|error| match error {
                TestError::Undrivable => SourceError::Backend(UNDRIVABLE.into()),
                TestError::TooWeak => SourceError::InvalidInput(TOO_WEAK.into()),
                TestError::Send(why) => {
                    self.fail(&why);
                    SourceError::Backend(why)
                }
            })
    }

    /// The music paused or stopped.
    pub fn halt(&mut self) {
        self.music = Music::Halted;
        self.stop();
    }

    /// The music goes on after a pause.
    pub fn resume(&mut self) {
        self.music = Music::Playing;
    }

    /// Another track began: the one before it is over, and with it what a
    /// device still had to come.
    pub fn next_track(&mut self) {
        self.stop();
        self.music = Music::Playing;
    }

    /// Stops the devices once no music comes any more.
    pub fn tick(&mut self) {
        if self.trail.ran_dry(Instant::now(), DRY_AFTER) {
            self.stop();
        }
    }

    /// Stops every device now and forgets what was still to come.
    fn stop(&mut self) {
        self.followers.reset();
        self.trail.clear();
        let Some(session) = self.connection.session.as_mut() else {
            return;
        };
        if let Err(why) = session.stop_all() {
            self.fail(&why);
        }
    }
}

/// The devices to stop now that the section `key` is off: its own, and those
/// with a name of their own that go by it and so are off too.
fn off_with(prefs: &Prefs, state: &DeviceState, key: &str) -> Vec<u32> {
    let mut indices = state.indices_of(key);
    for (section, _) in state.groups() {
        let models = state.models_of(section);
        let follows = section != key && models.contains(&key);
        if follows && !prefs.device(section, &models).on {
            indices.extend(state.indices_of(section));
        }
    }
    indices
}

/// The master times a device's own cap; `None` when it must not be driven.
fn strength_of(prefs: &Prefs, key: &str, models: &[&str]) -> Option<f32> {
    let device = prefs.device(key, models);
    if !prefs.active || !device.on {
        return None;
    }
    Some(prefs.master * device.device_cap)
}

/// How a device is driven now; `None` when it must not be.
fn drive_for(prefs: &Prefs, trail: &Trail, key: &str, models: &[&str]) -> Option<Drive> {
    let strength = strength_of(prefs, key, models)?;
    let device = prefs.device(key, models);
    let levels = trail.at(device.delay)?;
    let follow = prefs.follows(key, models);
    let beat = match (follow, levels.hit()) {
        (Follow::Beat, true) => Beat::Hit,
        (Follow::Beat, false) => Beat::Wait,
        _ => Beat::Off,
    };
    Some(Drive {
        level: levels.get(follow),
        strength,
        floor: device.floor,
        beat,
    })
}

impl<C: Connect> Drop for Engine<C> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod safety;

#[cfg(test)]
mod tests;
