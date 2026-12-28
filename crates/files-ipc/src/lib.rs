//! What Files' processes say to each other over named pipes (DESIGN §7.3, §7.4): frames,
//! pipe names, who may sit at the other end, and the elevated helper's requests.

#![forbid(unsafe_code)]

mod admin;
mod frame;
mod identity;
mod instance;
mod launch;
mod names;
mod peer;

pub use admin::{
    ADMIN_KINDS, AdminDone, AdminRequest, admin_path, checked_path, read_reply, reply_to,
    request_message,
};
pub use frame::{MAX_FRAME, Message, VERSION, read_frame, write_frame};
pub use identity::{
    IdentityError, check_peer, same_program, same_user_server, verify_client, verify_server,
};
pub use instance::{ForwardError, Instance, PrimaryGuard, SecondaryLink, acquire, listen_again};
pub use launch::{LaunchRequest, stale_notice};
pub use names::{is_admin_pipe, pipe_name, sid_hash};
pub use peer::Peer;
