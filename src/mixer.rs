use serde::{Deserialize, Serialize};

use crate::{dsp::rack::RackSettings, plugins::PluginSettings};

pub const MAX_CHANNELS: usize = 32;
pub const MAX_NAME_LENGTH: usize = 48;
pub const MIN_GAIN_DB: f32 = -60.0;
pub const MAX_GAIN_DB: f32 = 18.0;
pub const MAX_PORT_NAME_BYTES: usize = 512;

pub const BUS_COUNT: usize = 2;
pub const BUS_NAMES: [&str; BUS_COUNT] = ["Bus A", "Bus B"];
pub const MIN_BUS_GAIN_DB: f32 = -60.;
pub const MAX_BUS_GAIN_DB: f32 = 0.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MixerSettings {
    pub align_latency: bool,
    pub bus_gain_db: [f32; BUS_COUNT],
}

impl Default for MixerSettings {
    fn default() -> Self {
        Self {
            align_latency: true,
            bus_gain_db: [-12.; BUS_COUNT],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortKey {
    pub node: String,
    pub port: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    #[default]
    Sine440,
    Sine110,
    WhiteNoise,
    Kick,
}

impl Signal {
    pub const ALL: [Self; 4] = [Self::Sine440, Self::Sine110, Self::WhiteNoise, Self::Kick];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sine440 => "Sine / 440 Hz",
            Self::Sine110 => "Sine / 110 Hz",
            Self::WhiteNoise => "White noise",
            Self::Kick => "Synthetic kick",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelConfig {
    pub name: String,
    pub signal: Signal,
    pub gain_db: f32,
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<PortKey>,
    #[serde(default)]
    pub rack: RackSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<PluginSettings>,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub invert_polarity: bool,
    #[serde(default)]
    pub sends: [bool; BUS_COUNT],
    #[serde(default)]
    pub pan: f32,
}

impl ChannelConfig {
    pub fn new(name: impl Into<String>, signal: Signal) -> Self {
        Self {
            name: name.into(),
            signal,
            gain_db: 0.0,
            muted: false,
            input: None,
            rack: RackSettings::default(),
            plugins: Vec::new(),
            solo: false,
            invert_polarity: false,
            sends: [false; BUS_COUNT],
            pan: 0.,
        }
    }
}
