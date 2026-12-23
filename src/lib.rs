//! Drives buttplug.io devices through Intiface Central, following the music.

mod engine;
mod follow;
mod panel;
mod prefs;
mod protocol;
mod session;
#[cfg(test)]
mod testkit;
mod ws;

use std::cell::RefCell;
use std::io;
use std::time::Duration;

use kopuz_plugin_sdk::SourceError;
use kopuz_plugin_sdk::integration::{AudioFrame, Integration, PlaybackEvent, Section, Settings};
use kopuz_plugin_sdk::tcp;

use engine::{Connect, Engine};
use follow::Sample;
use ws::{Endpoint, Link};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);

impl Link for tcp::Stream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        tcp::Stream::set_read_timeout(self, timeout);
    }
}

struct TcpConnect;

impl Connect for TcpConnect {
    type Link = tcp::Stream;

    fn connect(&self, endpoint: &Endpoint) -> io::Result<tcp::Stream> {
        Ok(tcp::Stream::connect(
            &endpoint.host,
            endpoint.port,
            Some(CONNECT_TIMEOUT),
        )?)
    }
}

pub struct Buttplug {
    /// Without an engine, why the address is of no use.
    engine: Result<RefCell<Engine<TcpConnect>>, String>,
}

/// Where the address in the settings points, or what is wrong with it.
fn endpoint_of(url: Option<&str>) -> Result<Endpoint, String> {
    let Some(url) = url else {
        return Err("Buttplug.io needs the address from Intiface Central".into());
    };
    Endpoint::parse(url).map_err(|why| {
        format!(
            "that is not an address Intiface Central uses: {why}, for example ws://127.0.0.1:12345"
        )
    })
}

impl Integration for Buttplug {
    fn open(settings: Settings) -> Self {
        let engine = endpoint_of(settings.get("url"))
            .map(|endpoint| RefCell::new(Engine::new(TcpConnect, endpoint)));
        Buttplug { engine }
    }

    fn validate(&self) -> Result<(), SourceError> {
        match &self.engine {
            Ok(engine) => engine.borrow().check(),
            Err(why) => Err(SourceError::InvalidInput(why.clone())),
        }
    }

    fn on_playback(&self, event: PlaybackEvent) {
        let Ok(engine) = &self.engine else {
            return;
        };
        let mut engine = engine.borrow_mut();
        match event {
            PlaybackEvent::Started(_) => engine.next_track(),
            PlaybackEvent::Resumed(_) => engine.resume(),
            PlaybackEvent::Paused(_) | PlaybackEvent::Stopped => engine.halt(),
            PlaybackEvent::Seeked(_) => {}
        }
    }

    fn on_tick(&self) {
        if let Ok(engine) = &self.engine {
            engine.borrow_mut().tick();
        }
    }

    fn on_audio(&self, frames: Vec<AudioFrame>) {
        let samples: Vec<Sample> = frames
            .iter()
            .map(|frame| Sample {
                level: frame.level,
                low: frame.low,
                beat: frame.beat,
            })
            .collect();
        if let Ok(engine) = &self.engine {
            engine.borrow_mut().audio(&samples);
        }
    }

    fn panel(&self) -> Vec<Section> {
        match &self.engine {
            Ok(engine) => engine.borrow_mut().panel(),
            Err(_) => Vec::new(),
        }
    }

    fn act(&self, section: &str, control: &str, value: f32, text: &str) -> Result<(), SourceError> {
        match &self.engine {
            Ok(engine) => engine.borrow_mut().act(section, control, value, text),
            Err(_) => Ok(()),
        }
    }
}

kopuz_plugin_sdk::export_integration!(Buttplug);

#[cfg(test)]
mod tests {
    use super::*;

    use kopuz_plugin_sdk::integration::Setting;

    /// What the check of the settings says to `url`.
    fn refusal(url: &str) -> String {
        let setting = Setting {
            key: "url".into(),
            value: url.into(),
        };
        let plugin = Buttplug::open(Settings::new(vec![setting]));
        assert!(plugin.panel().is_empty());
        match plugin.validate() {
            Err(SourceError::InvalidInput(why)) => why,
            other => panic!("{url:?}: {other:?}"),
        }
    }

    #[test]
    fn an_address_of_no_use_is_refused_with_the_reason() {
        assert_eq!(
            refusal(""),
            "Buttplug.io needs the address from Intiface Central"
        );
        assert_eq!(
            refusal("http://box:1"),
            "that is not an address Intiface Central uses: the address must start with \
             ws://, for example ws://127.0.0.1:12345"
        );
        assert!(refusal("ws://box:nope").contains("`nope` is not a port"));
    }

    /// The release checks its tag against the manifest only, so the package's
    /// own number is held to the manifest here.
    #[test]
    fn the_package_and_the_manifest_name_one_version() {
        let manifest = include_str!("../kopuz-plugin.toml");
        let version = manifest
            .lines()
            .find_map(|line| line.strip_prefix("version = "))
            .expect("a version in the manifest");
        assert_eq!(version.trim_matches('"'), env!("CARGO_PKG_VERSION"));
    }
}
