#![forbid(unsafe_code)]
//! Link (DESIGN FR-17, 7.9): one PC sees and drives another after the host allows it,
//! over the LAN or a self-hosted relay, end-to-end encrypted with Noise.

mod blank;
mod codec;
mod error;
mod host;
mod identity;
mod input;
mod noise;
mod peers;
mod relay_client;
mod screen;
mod text;
mod transport;
mod video;
mod viewer;

pub use blank::{BlankPlan, blank_plan};
pub use codec::{InputEvent, MAX_MESSAGE, Message, MouseButton, Screen, Stats};
pub use error::LinkError;
pub use host::{
    ASKED_TOO_OFTEN, AskConsent, BUSY, ConsentAnswer, ConsentRequest, DENIED, ENDED, EncodedUnit,
    Host, HostConfig, HostContext, HostDesk, HostEvent, HostEvents, HostSettings, Pace, PeerBook,
    STOPPED_ANSWERING, ScreenSource, Sessions, TAKE_OVER, VIEW_ONLY, serve_session,
};
pub use identity::{
    Identity, decode_public_key, encode_public_key, fingerprint_of, id_of, is_link_id,
    noise_public_of, verify,
};
pub use input::{ComboGuard, InputSink, REFUSED, WindowsInput, to_virtual_desk};
pub use noise::{NoiseSession, handshake_initiator, handshake_responder};
pub use peers::{Allowed, Peer, Peers};
pub use relay_client::{RelayHost, RelayPace, RelayStatus, clean_online, dial_relay};
pub use screen::{WindowsDesk, WindowsScreen};
pub use text::{LONGEST_NAME, LONGEST_NOTICE, clean_name, clean_text};
pub use transport::{Frames, LAN_PORT, LanListener, TlsConfig, dial_lan, lan_url};
pub use video::{BitrateControl, ParameterSets, START_BPS, bgra_to_nv12, nal_kinds, stream_size};
pub use viewer::{
    CLOSED, HostCheck, KEY_CHANGED, NOT_TRUSTED_YET, QUIET_WITHIN, Target, ViewerCommand,
    ViewerEvent, ViewerSetup, WENT_QUIET, dial_target, explain_end, parse_target, run_viewer,
    view_target,
};
