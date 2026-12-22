use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_PLUGINS: usize = 8;
pub const MAX_CONTROLS: usize = 128;
pub const MAX_PATH: usize = 1023;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "format", content = "id", rename_all = "snake_case")]
pub enum PluginId {
    Ladspa(u64),
    Lv2(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSettings {
    pub id: PluginId,
    pub enabled: bool,
    #[serde(default)]
    pub controls: BTreeMap<String, f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

pub fn valid_chain(chain: &[PluginSettings]) -> bool {
    fn text_valid(text: &str, max: usize) -> bool {
        !text.is_empty() && text.len() <= max && !text.contains('\0')
    }
    chain.len() <= MAX_PLUGINS
        && chain.iter().all(|plugin| {
            let valid_id = match &plugin.id {
                PluginId::Ladspa(id) => *id > 0,
                PluginId::Lv2(uri) => text_valid(uri, MAX_PATH),
            };
            valid_id
                && plugin.controls.len() <= MAX_CONTROLS
                && plugin
                    .controls
                    .iter()
                    .all(|(key, value)| text_valid(key, 128) && value.is_finite())
                && plugin
                    .model
                    .as_deref()
                    .is_none_or(|path| text_valid(path, MAX_PATH))
        })
}

#[cfg(target_os = "linux")]
pub mod host;
