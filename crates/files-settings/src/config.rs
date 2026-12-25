use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// `config.toml`: your preferences (DESIGN 8.2). Every field has a default, so a
/// missing key or section never fails; later slices add their sections here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub look: LookConfig,
    pub tree: TreeConfig,
    /// In file order: when two lines claim one key, the first wins (DESIGN 7.6).
    pub keys: IndexMap<String, KeyBinding>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            look: LookConfig::default(),
            tree: TreeConfig::default(),
            keys: IndexMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct TreeConfig {
    /// The folder tree opens to the active pane's folder as it changes.
    pub follow: bool,
}

impl Default for TreeConfig {
    fn default() -> Self {
        Self { follow: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct LookConfig {
    pub theme: Theme,
    pub scale: f64,
    pub material: Material,
}

impl Default for LookConfig {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            scale: 1.0,
            material: Material::Mica,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Blur,
    None,
}

/// A `[keys]` line (DESIGN 7.6): a string adds beside the command's default keys,
/// an array replaces them, and `[]` unbinds the command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(untagged)]
pub enum KeyBinding {
    Add(String),
    Replace(Vec<String>),
}
