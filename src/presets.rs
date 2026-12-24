use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

mod library;
pub use library::{Library, MAX_PRESET_NAME};

use crate::{
    APP_NAME,
    mixer::{
        ChannelConfig, MAX_BUS_GAIN_DB, MAX_CHANNELS, MAX_GAIN_DB, MAX_NAME_LENGTH,
        MAX_PORT_NAME_BYTES, MIN_BUS_GAIN_DB, MIN_GAIN_DB, MixerSettings,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixerPreset {
    pub channels: Vec<ChannelConfig>,
    #[serde(default)]
    pub mixer: MixerSettings,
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
    use crate::{
        dsp::rack::Effect,
        mixer::{PortKey, Signal},
    };

    fn save_legacy(path: &Path, channels: &[ChannelConfig], mixer: MixerSettings) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let preset = serde_json::json!({"version": 5, "channels": channels, "mixer": mixer});
        fs::write(path, serde_json::to_vec(&preset).unwrap()).unwrap();
    }

    #[test]
    fn loads_the_legacy_preset_only_when_the_new_preset_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let current = directory.path().join("current/mixer.json");
        let legacy = directory.path().join("legacy/mixer.json");
        let old_channels = [ChannelConfig::new("Previous", Signal::Sine440)];
        let new_channels = [ChannelConfig::new("Current", Signal::Sine110)];
        let settings = MixerSettings::default();
        save_legacy(&legacy, &old_channels, settings);

        let read = || load_with_fallback(&current, Some(&legacy));
        assert_eq!(read().unwrap().channels, old_channels);
        assert!(!current.exists());

        save_legacy(&current, &new_channels, settings);
        assert_eq!(read().unwrap().channels, new_channels);
        assert_eq!(load(&legacy).unwrap().channels, old_channels);

        fs::write(&current, "{").unwrap();
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn manages_named_presets_and_restores_the_last_selection() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("presets.json");
        let mut library = Library::open_at(path.clone(), None).unwrap();
        let mut stale = Library::open_at(path.clone(), None).unwrap();
        let mut preset = MixerPreset {
            channels: vec![ChannelConfig::new("Voice", Signal::Sine440)],
            mixer: MixerSettings::default(),
        };
        assert!(library.save("  ", None, preset.clone()).is_err());
        library.save(" Voice ", None, preset.clone()).unwrap();
        assert!(stale.save("Other", None, preset.clone()).is_err());
        assert!(library.save("voice", None, preset.clone()).is_err());
        preset.channels[0].gain_db = -6.;
        library.save("Music", None, preset.clone()).unwrap();
        assert_eq!(library.select("Voice").unwrap().channels[0].gain_db, 0.);
        assert!(library.rename("Voice", "Music").is_err());
        library.rename("Voice", "Speech").unwrap();
        assert_eq!(
            Library::open_at(path.clone(), None).unwrap().selected(),
            Some("Speech")
        );
        library
            .save("Podcast", Some("Speech"), preset.clone())
            .unwrap();
        assert_eq!(library.names().collect::<Vec<_>>(), ["Music", "Podcast"]);
        assert_eq!(library.current(), Some(&preset));
        library.delete("Music").unwrap();
        assert_eq!(library.selected(), Some("Podcast"));
        library.delete("Podcast").unwrap();
        let restored = Library::open_at(path, None).unwrap();
        assert_eq!(restored.selected(), None);
        assert_eq!(restored.names().count(), 0);
    }

    #[test]
    fn deleting_an_imported_preset_does_not_restore_it_on_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("presets.json");
        let old = directory.path().join("mixer.json");
        let channels = [ChannelConfig::new("Old", Signal::Kick)];
        save_legacy(&old, &channels, MixerSettings::default());
        let mut library = Library::open_at(path.clone(), None).unwrap();
        assert_eq!(library.selected(), Some("Imported preset"));
        assert_eq!(library.current().unwrap().channels, channels);
        library.delete("Imported preset").unwrap();
        assert_eq!(Library::open_at(path, None).unwrap().names().count(), 0);
        assert_eq!(load(&old).unwrap().channels, channels);
    }

    #[test]
    fn saves_and_replaces_a_preset_without_losing_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config/presets.json");
        let mut library = Library::open_at(path.clone(), None).unwrap();
        let mut channels = vec![
            ChannelConfig::new("Left", Signal::Sine440),
            ChannelConfig::new("Ruído", Signal::WhiteNoise),
        ];
        library
            .save(
                "Session",
                None,
                MixerPreset {
                    channels: channels.clone(),
                    mixer: MixerSettings::default(),
                },
            )
            .unwrap();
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
        library
            .save(
                "Session",
                Some("Session"),
                MixerPreset {
                    channels: channels.clone(),
                    mixer,
                },
            )
            .unwrap();
        let restored = Library::open_at(path.clone(), None).unwrap();
        let loaded = restored.current().unwrap();
        assert_eq!(loaded.channels, channels);
        assert_eq!(loaded.mixer, mixer);
        assert!(
            library
                .save(
                    "Session",
                    Some("Session"),
                    MixerPreset {
                        channels: vec![channels[0].clone(); MAX_CHANNELS + 1],
                        mixer
                    }
                )
                .is_err()
        );
        assert_eq!(
            Library::open_at(path, None)
                .unwrap()
                .current()
                .unwrap()
                .channels,
            channels
        );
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
    fn rejects_invalid_effect_order() {
        let mut channels = [ChannelConfig::new("Tone", Signal::Sine440)];
        channels[0].rack.order[0] = Effect::Limiter;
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
