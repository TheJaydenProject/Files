use serde::{Deserialize, Serialize};

/// `state.toml`: session state Files writes itself; never a preference (DESIGN 8.3, B-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub flags: Flags,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            flags: Flags::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Flags {
    pub tray_told: bool,
}
