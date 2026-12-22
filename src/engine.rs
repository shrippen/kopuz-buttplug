//! The plugin's logic over any way of connecting: follows the music, keeps a
//! session open and reopens it after an error.

use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kopuz_plugin_sdk::SourceError;
use kopuz_plugin_sdk::integration::Section;

use crate::follow::{Follow, Followers, Levels, Sample};
use crate::panel::{self, Status};
use crate::prefs::{Action, Prefs};
use crate::session::{Beat, Drive, Session, TestError};
use crate::ws::{Endpoint, Link};

/// Calls (about 50 ms each) to wait after a failure, doubling up to the max.
const BACKOFF_MIN: u32 = 40;
const BACKOFF_MAX: u32 = 600;
/// A panel poll comes about every 200 ms, four audio calls' worth.
const PANEL_TICKS: u32 = 4;
/// How long a device's test button drives it.
const TEST_HOLD: Duration = Duration::from_millis(500);

const UNDRIVABLE: &str = "that device cannot be driven";

pub trait Connect {
    type Link: Link;

    fn connect(&self, endpoint: &Endpoint) -> io::Result<Self::Link>;
}

pub struct Engine<C: Connect> {
    connector: C,
    endpoint: Endpoint,
    followers: Followers,
    prefs: Prefs,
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

impl<C: Connect> Engine<C> {
    pub fn new(connector: C, endpoint: Endpoint) -> Self {
        Engine {
            connector,
            endpoint,
            followers: Followers::default(),
            prefs: Prefs::default(),
            session: None,
            wait: 0,
            penalty: 0,
        }
    }

    fn open(&self) -> Result<Session<C::Link>, String> {
        let link = self
            .connector
            .connect(&self.endpoint)
            .map_err(|e| e.to_string())?;
        Session::open(link, &self.endpoint, seed())
    }

    /// Whether a server answers at the address; the connection is dropped again.
    pub fn check(&self) -> Result<(), String> {
        self.open().map(drop)
    }

    fn fail(&mut self, why: &str) {
        kopuz_plugin_sdk::warn!("Intiface Central: {why}");
        self.session = None;
        self.penalty = (self.penalty * 2).clamp(BACKOFF_MIN, BACKOFF_MAX);
        self.wait = self.penalty;
    }

    /// Makes sure a session is open, if the backoff allows; each call counts
    /// `ticks` audio calls towards the end of the backoff.
    fn ensure(&mut self, ticks: u32) -> bool {
        if self.session.is_some() {
            return true;
        }
        if self.wait > 0 {
            self.wait = self.wait.saturating_sub(ticks);
            return false;
        }
        self.connect_now()
    }

    /// Opens a session now, whatever the backoff says.
    fn connect_now(&mut self) -> bool {
        if self.session.is_some() {
            return true;
        }
        match self.open() {
            Ok(session) => {
                self.session = Some(session);
                self.penalty = 0;
                true
            }
            Err(why) => {
                self.fail(&why);
                false
            }
        }
    }

    /// Drives the devices to follow `samples`.
    pub fn audio(&mut self, samples: &[Sample]) {
        let levels = self.followers.feed(samples);
        if !self.ensure(1) {
            return;
        }

        let prefs = &self.prefs;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Err(why) = session.drive(|key| drive_for(prefs, &levels, key)) {
            self.fail(&why);
        }
    }

    /// What to show; reads the server and connects when the backoff allows,
    /// but never drives a device.
    pub fn panel(&mut self) -> Vec<Section> {
        if self.ensure(PANEL_TICKS) {
            let polled = self.session.as_mut().map(Session::poll);
            if let Some(Err(why)) = polled {
                self.fail(&why);
            }
        }
        let connection = match &self.session {
            Some(_) => Status::Connected,
            None if self.penalty == 0 => Status::Connecting,
            None => Status::Unreachable,
        };
        let state = self.session.as_ref().map(|session| &session.state);
        panel::sections(connection, &self.prefs, state)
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
        SourceError::Backend("Intiface Central is not reachable. Start its server.".into())
    }

    fn scan(&mut self) -> Result<(), SourceError> {
        if !self.connect_now() {
            return Err(Self::unreachable());
        }
        let Some(session) = self.session.as_mut() else {
            return Err(Self::unreachable());
        };
        session.scan().map_err(|why| {
            self.fail(&why);
            SourceError::Backend(why)
        })
    }

    /// Stops the devices of one section, if any is connected.
    fn stop_device(&mut self, key: &str) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let indices = session.state.indices_of(key);
        if let Err(why) = session.stop_devices(&indices) {
            self.fail(&why);
        }
    }

    /// Drives the devices of one section at the master times their own cap for
    /// a moment.
    fn test(&mut self, key: &str) -> Result<(), SourceError> {
        let Some(value) = strength_of(&self.prefs, key) else {
            return Err(SourceError::InvalidInput(
                "turn Active and the device on first".into(),
            ));
        };
        if !self.connect_now() {
            return Err(Self::unreachable());
        }

        let Some(session) = self.session.as_mut() else {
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
                TestError::Send(why) => {
                    self.fail(&why);
                    SourceError::Backend(why)
                }
            })
    }

    /// Stops every device, for a pause or the end of the music.
    pub fn stop(&mut self) {
        self.followers.reset();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Err(why) = session.stop_all() {
            self.fail(&why);
        }
    }
}

/// The master times a device's own cap; `None` when it must not be driven.
fn strength_of(prefs: &Prefs, key: &str) -> Option<f32> {
    let device = prefs.device(key);
    if !prefs.active || !device.on {
        return None;
    }
    Some(prefs.master * device.device_cap)
}

/// How a device is driven now; `None` when it must not be.
fn drive_for(prefs: &Prefs, levels: &Levels, key: &str) -> Option<Drive> {
    let strength = strength_of(prefs, key)?;
    let follow = prefs.follows(key);
    let beat = match (follow, levels.hit()) {
        (Follow::Beat, true) => Beat::Hit,
        (Follow::Beat, false) => Beat::Wait,
        _ => Beat::Off,
    };
    Some(Drive {
        level: levels.get(follow),
        strength,
        floor: prefs.device(key).floor,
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
