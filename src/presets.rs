use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{
    APP_NAME,
    dsp::rack::Effect,
    mixer::{
        ChannelConfig, MAX_BUS_GAIN_DB, MAX_CHANNELS, MAX_GAIN_DB, MAX_NAME_LENGTH,
        MAX_PORT_NAME_BYTES, MIN_BUS_GAIN_DB, MIN_GAIN_DB, MixerSettings, PortKey, Signal,
    },
};

const SCHEMA_VERSION: u32 = 5;
const MAX_PRESET_BYTES: u64 = 512 * 1024;

#[derive(Deserialize)]
struct Preset {
    version: u32,
    #[serde(flatten)]
    state: MixerPreset,
}

#[derive(Debug, Deserialize)]
pub struct MixerPreset {
    pub channels: Vec<ChannelConfig>,
    #[serde(default)]
    pub mixer: MixerSettings,
}

#[derive(Serialize)]
struct PresetRef<'a> {
    version: u32,
    channels: &'a [ChannelConfig],
    mixer: MixerSettings,
}

pub fn default_path() -> Option<PathBuf> {
    config_path(APP_NAME)
}

pub fn load_default(path: &Path) -> io::Result<MixerPreset> {
    let legacy_path = config_path("LinuxStudioMixer");
    load_with_fallback(path, legacy_path.as_deref())
}

fn config_path(app_name: &str) -> Option<PathBuf> {
    ProjectDirs::from("", "", app_name).map(|dirs| dirs.config_dir().join("mixer.json"))
}

fn load_with_fallback(path: &Path, legacy_path: Option<&Path>) -> io::Result<MixerPreset> {
    match load(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            legacy_path.map_or(Err(error), load)
        }
        result => result,
    }
}

pub fn drum_inputs() -> Vec<ChannelConfig> {
    const M_TRACK: &str =
        "alsa_input.usb-BurrBrown_from_Texas_Instruments_USB_AUDIO_CODEC-00.analog-stereo";
    const SNOWBALL: &str =
        "alsa_input.usb-BLUE_MICROPHONE_Blue_Snowball_SUGA_2021_01_30_42142-00.mono-fallback";
    let assignments = [
        ("M-Track Left", Signal::Sine440, M_TRACK, "capture_FL"),
        ("M-Track Right", Signal::Sine110, M_TRACK, "capture_FR"),
        ("Kick", Signal::Kick, SNOWBALL, "capture_MONO"),
    ];
    let mut channels = Vec::with_capacity(assignments.len());
    for (name, signal, node, port) in assignments {
        let mut channel = ChannelConfig::new(name, signal);
        channel.input = Some(PortKey {
            node: node.into(),
            port: port.into(),
        });
        channels.push(channel);
    }
    let rack = &mut channels[2].rack;
    for effect in [
        Effect::HighPass,
        Effect::LowPass,
        Effect::Gate,
        Effect::Compressor,
        Effect::Limiter,
    ] {
        rack.stage_mut(effect).enabled = true;
    }
    rack.stage_mut(Effect::HighPass).values[0] = 35.;
    rack.stage_mut(Effect::LowPass).values[0] = 250.;
    rack.stage_mut(Effect::Compressor).values[4] = 14.;
    channels
}

fn load(path: &Path) -> io::Result<MixerPreset> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_PRESET_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(invalid("Preset exceeds 512 KiB"));
    }
    let preset: Preset = serde_json::from_slice(&bytes).map_err(invalid)?;
    if !(1..=SCHEMA_VERSION).contains(&preset.version) {
        return Err(invalid(format!(
            "Unsupported preset version {}",
            preset.version
        )));
    }
    validate(&preset.state.channels, preset.state.mixer)?;
    Ok(preset.state)
}

pub fn save(path: &Path, channels: &[ChannelConfig], mixer: MixerSettings) -> io::Result<()> {
    validate(channels, mixer)?;
    let directory = path
        .parent()
        .ok_or_else(|| invalid("Missing preset directory"))?;
    fs::create_dir_all(directory)?;
    let mut temporary = NamedTempFile::new_in(directory)?;
    let preset = PresetRef {
        version: SCHEMA_VERSION,
        channels,
        mixer,
    };
    serde_json::to_writer_pretty(&mut temporary, &preset).map_err(io::Error::other)?;
    temporary.write_all(b"\n")?;
    if temporary.as_file().metadata()?.len() > MAX_PRESET_BYTES {
        return Err(invalid("Preset exceeds 512 KiB"));
    }
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn validate(channels: &[ChannelConfig], mixer: MixerSettings) -> io::Result<()> {
    if channels.len() > MAX_CHANNELS {
        return Err(invalid(format!(
            "A preset can contain up to {MAX_CHANNELS} channels"
        )));
    }
    if mixer
        .bus_gain_db
        .iter()
        .any(|gain| !(MIN_BUS_GAIN_DB..=MAX_BUS_GAIN_DB).contains(gain))
    {
        return Err(invalid("Invalid bus gain"));
    }
    for channel in channels {
        if !crate::plugins::valid_chain(&channel.plugins) {
            return Err(invalid("Invalid plugin settings"));
        }
        if !(-1.0..=1.0).contains(&channel.pan) {
            return Err(invalid("Invalid pan"));
        }
        if !channel.rack.valid() {
            return Err(invalid("Invalid effect settings or rack order"));
        }
        if channel.name.chars().count() > MAX_NAME_LENGTH {
            return Err(invalid(format!(
                "Channel names can contain up to {MAX_NAME_LENGTH} characters"
            )));
        }
        if !(MIN_GAIN_DB..=MAX_GAIN_DB).contains(&channel.gain_db) {
            return Err(invalid(format!(
                "Gain must be between {MIN_GAIN_DB} and {MAX_GAIN_DB} dB"
            )));
        }
        if let Some(input) = &channel.input
            && [&input.node, &input.port].iter().any(|name| {
                name.is_empty() || name.len() > MAX_PORT_NAME_BYTES || name.contains('\0')
            })
        {
            return Err(invalid("Invalid PipeWire node or port name"));
        }
    }
    Ok(())
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_the_legacy_preset_only_when_the_new_preset_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let current = directory.path().join("current/mixer.json");
        let legacy = directory.path().join("legacy/mixer.json");
        let old_channels = [ChannelConfig::new("Previous", Signal::Sine440)];
        let new_channels = [ChannelConfig::new("Current", Signal::Sine110)];
        let settings = MixerSettings::default();
        save(&legacy, &old_channels, settings).unwrap();

        let read = || load_with_fallback(&current, Some(&legacy));
        assert_eq!(read().unwrap().channels, old_channels);
        assert!(!current.exists());

        save(&current, &new_channels, settings).unwrap();
        assert_eq!(read().unwrap().channels, new_channels);
        assert_eq!(load(&legacy).unwrap().channels, old_channels);

        fs::write(&current, "{").unwrap();
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn saves_and_replaces_a_preset_without_losing_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config/mixer.json");
        let mut channels = vec![
            ChannelConfig::new("Left", Signal::Sine440),
            ChannelConfig::new("Ruído", Signal::WhiteNoise),
        ];
        save(&path, &channels, MixerSettings::default()).unwrap();
        channels[1].gain_db = -12.5;
        channels[1].muted = true;
        channels[1].solo = true;
        channels[1].invert_polarity = true;
        channels[1].sends = [true, false];
        channels[1].pan = -0.4;
        channels[1].input = Some(PortKey {
            node: "alsa_input.usb-interface".into(),
            port: "capture_FR".into(),
        });
        channels[1].rack.stage_mut(Effect::Bell).enabled = true;
        channels[1].rack.stage_mut(Effect::Bell).values[1] = 6.;
        channels[1].rack.order.swap(2, 3);
        channels[1].plugins = vec![
            crate::plugins::PluginSettings {
                id: crate::plugins::PluginId::Lv2("urn:example:amp".into()),
                enabled: true,
                controls: [("drive".into(), 0.5)].into(),
                model: Some("/models/amp.nam".into()),
            },
            crate::plugins::PluginSettings {
                id: crate::plugins::PluginId::Ladspa(1234),
                enabled: false,
                controls: Default::default(),
                model: None,
            },
        ];
        channels.swap(0, 1);
        let mixer = MixerSettings {
            align_latency: false,
            bus_gain_db: [-6., -15.],
        };
        save(&path, &channels, mixer).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.channels, channels);
        assert_eq!(loaded.mixer, mixer);
        assert!(save(&path, &vec![channels[0].clone(); MAX_CHANNELS + 1], mixer).is_err());
        assert_eq!(load(&path).unwrap().channels, channels);
    }

    #[test]
    fn rejects_invalid_presets() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixer.json");
        for contents in [
            "{",
            r#"{"version":6,"channels":[]}"#,
            r#"{"version":4,"channels":[],"mixer":{"bus_gain_db":[-12,18]}}"#,
            r#"{"version":1,"channels":[{"name":"Tone","signal":"sine440","gain_db":19,"muted":false}]}"#,
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(load(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn loads_v2_mappings_with_disabled_effects() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixer.json");
        fs::write(&path, r#"{"version":2,"channels":[{"name":"Tone","signal":"sine440","gain_db":0,"muted":false,"input":{"node":"usb","port":"capture_FL"}}]}"#).unwrap();
        let preset = load(&path).unwrap();
        assert_eq!(preset.mixer, MixerSettings::default());
        let channels = preset.channels;
        assert_eq!(channels[0].input.as_ref().unwrap().port, "capture_FL");
        assert_eq!(channels[0].rack.enabled_count(), 0);
    }

    #[test]
    fn drum_preset_only_processes_the_kick_and_rejects_invalid_orders() {
        let mut channels = drum_inputs();
        assert!(validate(&channels, MixerSettings::default()).is_ok());
        assert_eq!(
            channels
                .iter()
                .map(|c| c.rack.enabled_count())
                .collect::<Vec<_>>(),
            [0, 0, 5]
        );
        assert_eq!(channels[2].signal, Signal::Kick);
        channels[2].rack.order[0] = Effect::Limiter;
        assert!(validate(&channels, MixerSettings::default()).is_err());
    }

    #[test]
    fn loads_v1_channels_without_assigning_physical_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixer.json");
        fs::write(
            &path,
            r#"{"version":1,"channels":[{"name":"Tone","signal":"sine440","gain_db":0,"muted":false}]}"#,
        )
        .unwrap();
        assert_eq!(
            load(&path).unwrap().channels,
            [ChannelConfig::new("Tone", Signal::Sine440)]
        );
    }
}
