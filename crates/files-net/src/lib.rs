//! Remote places (DESIGN FR-10, 6.2): SSH/SFTP, SMB and WebDAV, the connections that
//! name them, their secrets in Windows Credential Manager, the offline cache and the
//! remote edit round trip. Nothing here connects on its own: every connection starts
//! from something the person asked for.
#![forbid(unsafe_code)]

mod cache;
mod connections;
mod credentials;
mod dav;
mod dav_xml;
mod host_keys;
mod link_ops;
mod questions;
mod remote;
mod remote_edit;
mod remote_find;
mod sftp;
mod smb;
mod ssh;
mod ssh_config;

pub use cache::{CachePolicy, CachedFile, CachedListing, CleanupReport, NetCache};
pub use connections::{
    ConnKind, ConnProblem, Connection, new_connection_id, unknown_kind_problem,
    validate_connections,
};
pub use credentials::{
    Secret, credential_target, delete_secret, load_secret, save_secret, secret_target,
    secret_targets_to_forget,
};
pub use dav::{DAV_CAPS, DavClient};
pub use dav_xml::{DavError, DavProps, parse_propfind};
pub use host_keys::{Fingerprint, HostKeyCheck, HostKeys, fingerprint};
pub use questions::{Answer, ClashChoice, Prompt, Question, QuestionQueue, Questions, Tell};
pub use remote::{
    ListingRules, LiveDav, LiveServer, RemoteEvent, RemoteLink, Remotes, dav_key, server_key,
};
pub use remote_edit::{
    Associations, EditState, EditStore, RemoteEdit, RemoteFiles, WindowsAssociations, copy_stamp,
    discard_edit, edit_copy_path, has_program_to_open, has_unsent_change, host_url, is_program,
    is_program_with, mark_of_the_web, start_edit, upload_edit,
};
pub use remote_find::{
    EntryRecord, Fallback, LIST_COMMAND, PROBE_ANSWER, PROBE_COMMAND, parse_listing, probe_find,
    probe_passes, raw_entry, remote_find,
};
pub use sftp::{RemoteCaps, RemoteStat, SFTP_CAPS, SftpClient, is_one_name};
pub use smb::{
    DriveMaps, WindowsWnet, Wnet, WnetError, disconnect_drive, free_letters, list_shares,
    map_drive, server_and_share, sign_in, wnet_error,
};
pub use ssh::{
    AgentSource, CONNECT_TIMEOUT, CredentialStore, IDLE_TIMEOUT, KeepPins, SecretStore, SshContext,
    SshSession, agent_order, connect,
};
pub use ssh_config::{HostSettings, JumpHop, SshConfig, parse_proxy_jump, parse_ssh_config};
