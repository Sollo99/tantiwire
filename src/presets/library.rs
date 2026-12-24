use std::collections::BTreeMap;

use super::*;

pub const MAX_PRESET_NAME: usize = 48;
const MAX_LIBRARY_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Collection {
    version: u32,
    selected: Option<String>,
    presets: BTreeMap<String, MixerPreset>,
}

pub struct Library {
    path: PathBuf,
    data: Collection,
    original: Option<Vec<u8>>,
}

impl Library {
    pub fn open() -> io::Result<Self> {
        let path = config_path(APP_NAME)
            .ok_or_else(|| invalid("No user configuration directory is available"))?;
        let legacy = config_path("LinuxStudioMixer");
        Self::open_at(path.with_file_name("presets.json"), legacy.as_deref())
    }

    pub(super) fn open_at(path: PathBuf, legacy: Option<&Path>) -> io::Result<Self> {
        let original = read_library(&path)?;
        let data = if let Some(bytes) = &original {
            let data: Collection = serde_json::from_slice(bytes).map_err(invalid)?;
            if data.version != SCHEMA_VERSION {
                return Err(invalid("Unsupported preset library version"));
            }
            if data
                .selected
                .as_ref()
                .is_some_and(|name| !data.presets.contains_key(name))
            {
                return Err(invalid("Selected preset is missing"));
            }
            for (name, preset) in &data.presets {
                validate_name(name)?;
                validate(&preset.channels, preset.mixer)?;
            }
            data
        } else {
            let mut data = Collection {
                version: SCHEMA_VERSION,
                selected: None,
                presets: BTreeMap::new(),
            };
            match load_with_fallback(&path.with_file_name("mixer.json"), legacy) {
                Ok(preset) => {
                    let name = "Imported preset".to_owned();
                    data.selected = Some(name.clone());
                    data.presets.insert(name, preset);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            data
        };
        Ok(Self {
            path,
            data,
            original,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.data.presets.keys().map(String::as_str)
    }

    pub fn selected(&self) -> Option<&str> {
        self.data.selected.as_deref()
    }

    pub fn current(&self) -> Option<&MixerPreset> {
        self.data.presets.get(self.selected()?)
    }

    pub fn check_name(&self, name: &str, previous: Option<&str>) -> io::Result<()> {
        let name = name.trim();
        validate_name(name)?;
        let key = name.to_lowercase();
        if self
            .names()
            .any(|other| Some(other) != previous && other.to_lowercase() == key)
        {
            return Err(invalid("A preset with this name already exists"));
        }
        Ok(())
    }

    pub fn select(&mut self, name: &str) -> io::Result<MixerPreset> {
        let preset = self
            .data
            .presets
            .get(name)
            .ok_or_else(|| invalid("Preset unavailable"))?
            .clone();
        if self.selected() != Some(name) {
            let mut next = self.data.clone();
            next.selected = Some(name.to_owned());
            self.commit(next)?;
        }
        Ok(preset)
    }

    pub fn save(
        &mut self,
        name: &str,
        previous: Option<&str>,
        preset: MixerPreset,
    ) -> io::Result<()> {
        self.check_name(name, previous)?;
        validate(&preset.channels, preset.mixer)?;
        if serde_json::to_vec_pretty(&preset)
            .map_err(io::Error::other)?
            .len() as u64
            > MAX_PRESET_BYTES
        {
            return Err(invalid("Preset exceeds 512 KiB"));
        }
        let mut next = self.data.clone();
        if let Some(previous) = previous {
            if self.selected() != Some(previous) {
                return Err(invalid("The selected preset changed"));
            }
            next.presets.remove(previous);
        }
        let name = name.trim().to_owned();
        next.presets.insert(name.clone(), preset);
        next.selected = Some(name);
        self.commit(next)
    }

    pub fn rename(&mut self, previous: &str, name: &str) -> io::Result<()> {
        self.check_name(name, Some(previous))?;
        let mut next = self.data.clone();
        let preset = next
            .presets
            .remove(previous)
            .ok_or_else(|| invalid("Preset unavailable"))?;
        let name = name.trim().to_owned();
        if self.selected() == Some(previous) {
            next.selected = Some(name.clone());
        }
        next.presets.insert(name, preset);
        self.commit(next)
    }

    pub fn delete(&mut self, name: &str) -> io::Result<()> {
        let mut next = self.data.clone();
        next.presets
            .remove(name)
            .ok_or_else(|| invalid("Preset unavailable"))?;
        if self.selected() == Some(name) {
            next.selected = None;
        }
        self.commit(next)
    }

    fn commit(&mut self, next: Collection) -> io::Result<()> {
        let directory = self
            .path
            .parent()
            .ok_or_else(|| invalid("Missing preset directory"))?;
        fs::create_dir_all(directory)?;
        // Lock a stable file while atomically replacing the JSON file.
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        if read_library(&self.path)? != self.original {
            return Err(io::Error::other(
                "Presets changed on disk. Reopen TantiWire before saving",
            ));
        }
        let mut bytes = serde_json::to_vec_pretty(&next).map_err(io::Error::other)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_LIBRARY_BYTES {
            return Err(invalid("Preset library exceeds 16 MiB"));
        }
        let mut temporary = NamedTempFile::new_in(directory)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&self.path).map_err(|error| error.error)?;
        self.data = next;
        self.original = Some(bytes);
        Ok(())
    }
}

fn validate_name(name: &str) -> io::Result<()> {
    if name.trim().is_empty() {
        return Err(invalid("Enter a preset name"));
    }
    if name.chars().count() > MAX_PRESET_NAME || name.chars().any(char::is_control) {
        return Err(invalid("Use up to 48 characters without line breaks"));
    }
    Ok(())
}

fn read_library(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_LIBRARY_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_LIBRARY_BYTES {
        return Err(invalid("Preset library exceeds 16 MiB"));
    }
    Ok(Some(bytes))
}
