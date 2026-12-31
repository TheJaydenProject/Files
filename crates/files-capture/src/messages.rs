//! The bodies of the capture pipe's messages (DESIGN §7.3) that carry more than a word:
//! the settings main pushes (`settings.push {captures, link}`) and the keys the helper
//! holds (`capture.keys`).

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
    /// `captures.hdr_tonemap` (13A fix X32): an HDR screen is tone-mapped; off, Windows'
    /// own conversion takes it, as 1.0 did.
    pub hdr_tonemap: bool,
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
            hdr_tonemap: true,
        }
    }
}

/// What the tray shows of Link (`settings.push {link}`): main's server mode and session,
/// the PCs to connect to, and the settings the tray's Link choices go by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkTray {
    /// `link.serve`.
    pub serve: bool,
    /// The PC viewing this one now, if any: Disconnect ends its session.
    pub viewer: Option<String>,
    /// The Link PCs saved in Connect… (`[[connection]]` of kind link).
    pub remotes: Vec<RemotePc>,
    /// The ids of the other PCs waiting at the relay now.
    pub online: Vec<String>,
    /// `blank.while_viewing`.
    pub blank: bool,
    /// `awake.hours`: how long the tray's Keep awake lasts; 0 until turned off.
    pub awake_hours: u32,
    /// `awake.with_server`: kept awake while server mode runs.
    pub awake_with_server: bool,
}

/// A Link PC saved in Connect…: its name, and the id it is reached by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePc {
    pub name: String,
    pub id: String,
}

/// What a capture takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureKind {
    /// The monitor under the pointer.
    Screen,
    /// The window in front.
    Window,
    /// A region: picked over the frozen screens, or given (the last region again).
    Region,
    /// An MP4 recording of a region or a followed window.
    Mp4,
    /// A GIF recording of a region or a followed window.
    Gif,
}

impl CaptureKind {
    /// A recording, rather than a still.
    pub fn is_recording(self) -> bool {
        matches!(self, CaptureKind::Mp4 | CaptureKind::Gif)
    }
}

/// Main asks the helper for a capture (`capture.start {kind, region?}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRequest {
    pub kind: CaptureKind,
    /// The region to take without asking: x, y, width and height in physical pixels of
    /// the virtual desktop ("Capture the last region again").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<[i32; 4]>,
    /// Milliseconds to wait first, so the palette that asked has closed.
    #[serde(default)]
    pub delay_ms: u32,
    /// "Record 1280x720 here": a region this big around the pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[i32; 2]>,
}

/// A capture saved and on the clipboard (`capture.done {path, kind, bytes}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureDone {
    pub path: PathBuf,
    pub kind: CaptureKind,
    pub bytes: u64,
    /// The region taken, which main keeps as `[captures] last`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<[i32; 4]>,
    /// The monitors when it was taken (`[x, y, width, height]` each), which main keeps
    /// with the region (13A fix X25); main may hear of the capture much later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<[i32; 4]>,
    /// What the note says besides where it went ("scaled down to fit 4096 pixels").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Whether a recording runs, and is paused (`recording.state`): main asks before it
/// exits during one (`exit.ask`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordingState {
    pub running: bool,
    pub paused: bool,
}

/// How a capture ended; a region picking cancelled with Esc ends with no message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    Done(CaptureDone),
    /// `capture.failed {reason}`.
    Failed(String),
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
