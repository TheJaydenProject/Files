//! Remote places (DESIGN FR-10, 6.2): SSH/SFTP, SMB and WebDAV, the connections that
//! name them, their secrets in Windows Credential Manager, the offline cache and the
//! remote edit round trip. Nothing here connects on its own: every connection starts
//! from something the person asked for.
#![forbid(unsafe_code)]

mod connections;
mod credentials;

pub use connections::{
    ConnKind, ConnProblem, Connection, new_connection_id, unknown_kind_problem,
    validate_connections,
};
pub use credentials::{
    Secret, credential_target, delete_secret, load_secret, save_secret, secret_target,
};
