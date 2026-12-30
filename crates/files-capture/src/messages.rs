//! The bodies of the capture pipe's messages (DESIGN §7.3) that carry more than a word:
//! the settings main pushes (`settings.push`) and the keys the helper holds
//! (`capture.keys`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::conflicts::Conflict;
use crate::hotkeys::CaptureKey;

/// The capture settings the helper works by (`settings.push {captures}`): config.toml's
/// `[captures]`, with the folder already resolved by main.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureSettings {
    pub keys: bool,
    pub snip: bool,
    pub copy_recordings: bool,
    pub gif_fps: u32,
    pub gif_offer_mb: u32,
    pub max_fps: u32,
    pub follow_window: bool,
    /// "Record 1280x720 here": `<width>x<height>`.
    pub size: String,
    pub audio_two_tracks: bool,
    pub keep_awake: u32,
    /// Where captures go: `captures.folder`, or Captures in the Pictures folder.
    pub folder: PathBuf,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            keys: true,
            snip: false,
            copy_recordings: true,
            gif_fps: 15,
            gif_offer_mb: 8,
            max_fps: 60,
            follow_window: false,
            size: "1280x720".into(),
            audio_two_tracks: false,
            keep_awake: 0,
            folder: PathBuf::new(),
        }
    }
}

/// The capture keys the helper holds, those it couldn't take with who holds them, and
/// the conflicts on this PC (`capture.keys`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeysReport {
    pub held: Vec<CaptureKey>,
    pub failed: Vec<(CaptureKey, Option<String>)>,
    pub conflicts: Vec<Conflict>,
}

#[derive(Serialize, Deserialize)]
struct WireReport {
    held: Vec<String>,
    failed: Vec<WireFailed>,
    conflicts: Vec<WireConflict>,
}

#[derive(Serialize, Deserialize)]
struct WireFailed {
    key: String,
    holder: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct WireConflict {
    kind: String,
    holder: String,
}

impl KeysReport {
    pub fn to_json(&self) -> serde_json::Value {
        let wire = WireReport {
            held: self.held.iter().map(|key| key.name().to_owned()).collect(),
            failed: self
                .failed
                .iter()
                .map(|(key, holder)| WireFailed {
                    key: key.name().to_owned(),
                    holder: holder.clone(),
                })
                .collect(),
            conflicts: self
                .conflicts
                .iter()
                .map(|conflict| WireConflict {
                    kind: conflict.kind().to_owned(),
                    holder: conflict.holder(),
                })
                .collect(),
        };
        serde_json::to_value(wire).unwrap_or_default()
    }

    /// The report a message body holds; keys and conflicts it doesn't know are left out
    /// (a newer helper may name more).
    pub fn from_json(body: &serde_json::Value) -> Option<KeysReport> {
        let wire: WireReport = serde_json::from_value(body.clone()).ok()?;
        Some(KeysReport {
            held: wire
                .held
                .iter()
                .filter_map(|name| CaptureKey::named(name))
                .collect(),
            failed: wire
                .failed
                .into_iter()
                .filter_map(|f| Some((CaptureKey::named(&f.key)?, f.holder)))
                .collect(),
            conflicts: wire
                .conflicts
                .into_iter()
                .filter_map(|c| match c.kind.as_str() {
                    "snipping-tool" => Some(Conflict::SnippingToolPrintScreen),
                    "sharex" => Some(Conflict::ShareXRunning),
                    "other" => Some(Conflict::OtherHolder(c.holder)),
                    _ => None,
                })
                .collect(),
        })
    }
}
