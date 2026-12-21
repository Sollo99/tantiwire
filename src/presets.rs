use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::mixer::{ChannelConfig, MAX_CHANNELS, MAX_GAIN_DB, MAX_NAME_LENGTH, MIN_GAIN_DB};

const SCHEMA_VERSION: u32 = 1;
const MAX_PRESET_BYTES: u64 = 64 * 1024;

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
        return Err(invalid("Preset exceeds 64 KiB"));
    }
    let preset: Preset = serde_json::from_slice(&bytes).map_err(invalid)?;
    if preset.version != SCHEMA_VERSION {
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
    }
    Ok(())
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::Signal;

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
            r#"{"version":2,"channels":[]}"#,
            r#"{"version":1,"channels":[{"name":"Tone","signal":"sine440","gain_db":19,"muted":false}]}"#,
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(load(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}
