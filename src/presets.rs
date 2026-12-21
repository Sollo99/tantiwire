use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::mixer::{
    ChannelConfig, MAX_CHANNELS, MAX_GAIN_DB, MAX_NAME_LENGTH, MAX_PORT_NAME_BYTES, MIN_GAIN_DB,
};

const SCHEMA_VERSION: u32 = 2;
const MAX_PRESET_BYTES: u64 = 256 * 1024;

#[derive(Deserialize)]
struct Preset {
    version: u32,
    channels: Vec<ChannelConfig>,
}

#[derive(Serialize)]
struct PresetRef<'a> {
    version: u32,
    channels: &'a [ChannelConfig],
}

pub fn default_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "LinuxStudioMixer").map(|dirs| dirs.config_dir().join("mixer.json"))
}

pub fn load(path: &Path) -> io::Result<Vec<ChannelConfig>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_PRESET_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(invalid("Preset exceeds 256 KiB"));
    }
    let preset: Preset = serde_json::from_slice(&bytes).map_err(invalid)?;
    if !(1..=SCHEMA_VERSION).contains(&preset.version) {
        return Err(invalid(format!(
            "Unsupported preset version {}",
            preset.version
        )));
    }
    validate(&preset.channels)?;
    Ok(preset.channels)
}

pub fn save(path: &Path, channels: &[ChannelConfig]) -> io::Result<()> {
    validate(channels)?;
    let directory = path
        .parent()
        .ok_or_else(|| invalid("Missing preset directory"))?;
    fs::create_dir_all(directory)?;
    let mut temporary = NamedTempFile::new_in(directory)?;
    let preset = PresetRef {
        version: SCHEMA_VERSION,
        channels,
    };
    serde_json::to_writer_pretty(&mut temporary, &preset).map_err(io::Error::other)?;
    temporary.write_all(b"\n")?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn validate(channels: &[ChannelConfig]) -> io::Result<()> {
    if channels.len() > MAX_CHANNELS {
        return Err(invalid(format!(
            "A preset can contain up to {MAX_CHANNELS} channels"
        )));
    }
    for channel in channels {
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
    use crate::mixer::{PortKey, Signal};

    #[test]
    fn saves_and_replaces_a_preset_without_losing_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config/mixer.json");
        let mut channels = vec![
            ChannelConfig::new("Left", Signal::Sine440),
            ChannelConfig::new("Ruído", Signal::WhiteNoise),
        ];
        save(&path, &channels).unwrap();
        channels[1].gain_db = -12.5;
        channels[1].muted = true;
        channels[1].input = Some(PortKey {
            node: "alsa_input.usb-interface".into(),
            port: "capture_FR".into(),
        });
        channels.swap(0, 1);
        save(&path, &channels).unwrap();
        assert_eq!(load(&path).unwrap(), channels);
        assert!(save(&path, &vec![channels[0].clone(); MAX_CHANNELS + 1]).is_err());
        assert_eq!(load(&path).unwrap(), channels);
    }

    #[test]
    fn rejects_invalid_presets() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixer.json");
        for contents in [
            "{",
            r#"{"version":3,"channels":[]}"#,
            r#"{"version":1,"channels":[{"name":"Tone","signal":"sine440","gain_db":19,"muted":false}]}"#,
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(load(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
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
            load(&path).unwrap(),
            [ChannelConfig::new("Tone", Signal::Sine440)]
        );
    }
}
