//! Passwords and passphrases, kept only in Windows Credential Manager (DESIGN 11
//! "Secrets") under `io.github.thejaydenproject.files:<kind>:<user>@<host>` (DESIGN 0).

use std::fmt;

use files_core::IpcError;
use zeroize::Zeroizing;

use crate::ConnKind;

/// A password or passphrase: wiped from memory when dropped, and never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(Zeroizing::new(text.into()))
    }

    /// The text itself, for the one call that sends it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// Every Credential Manager target a removed connection's password may be kept under:
/// its entry's own user, and (for SSH) the user it signs in as, from `~/.ssh/config` or
/// Windows, which is the one connecting saved it under.
pub fn secret_targets_to_forget(
    connection: &crate::Connection,
    config: &crate::SshConfig,
) -> Vec<String> {
    let mut targets = vec![secret_target(connection)];
    if connection.kind == ConnKind::Ssh {
        let signed_in = crate::Connection {
            user: crate::ssh::resolved_user(connection, config),
            ..connection.clone()
        };
        let target = secret_target(&signed_in);
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

/// The app id every target starts with (DESIGN 0).
pub(crate) const APP_ID: &str = "io.github.thejaydenproject.files";

/// The Credential Manager target for `user` on `host`. Host names don't care about case,
/// so the host is kept in lower case; a user name on a server may, so it stays as given.
pub fn credential_target(kind: ConnKind, user: &str, host: &str) -> String {
    credential_target_in(APP_ID, kind, user, host)
}

/// As `credential_target`, under another prefix (tests keep theirs apart from real ones).
pub(crate) fn credential_target_in(prefix: &str, kind: ConnKind, user: &str, host: &str) -> String {
    format!(
        "{prefix}:{}:{user}@{}",
        kind.as_str(),
        host.to_ascii_lowercase()
    )
}

/// Where `connection`'s password is kept: under its server (with a port that isn't the
/// usual one), not its whole address, so every folder on the server shares it.
pub fn secret_target(connection: &crate::Connection) -> String {
    secret_target_in(APP_ID, connection)
}

/// As `secret_target`, under another prefix.
pub(crate) fn secret_target_in(prefix: &str, connection: &crate::Connection) -> String {
    let host = connection.host.trim();
    let server = match connection.kind {
        ConnKind::Ssh | ConnKind::Link => match connection.port {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        },
        // The address's authority: https://dav.example.com:8443/files -> dav.example.com:8443.
        ConnKind::Webdav => {
            let (scheme, rest) = host.split_once("://").unwrap_or(("https", host));
            let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            // A user written into the address (https://me@host) isn't part of the server;
            // the scheme is, so a password kept for https:// never goes to http://.
            let server = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            format!("{}://{server}", scheme.to_ascii_lowercase())
        }
        // The server of \\server\share\path or smb://server/share.
        ConnKind::Smb => {
            let rest = host
                .strip_prefix("smb://")
                .or_else(|| host.strip_prefix("SMB://"))
                .unwrap_or(host);
            rest.trim_start_matches(['\\', '/'])
                .split(['\\', '/'])
                .next()
                .unwrap_or("")
                .to_owned()
        }
    };
    credential_target_in(prefix, connection.kind, &connection.user, &server)
}

/// What the Credential Manager calls the user: the part of the target before the `@`.
fn user_of(target: &str) -> &str {
    target
        .rsplit_once('@')
        .and_then(|(head, _)| head.rsplit(':').next())
        .unwrap_or("")
}

fn unreadable(e: std::io::Error) -> IpcError {
    IpcError::new(
        files_core::ErrorCode::Internal,
        "Windows Credential Manager didn't answer.",
    )
    .with_detail(e.to_string())
}

/// Keeps `secret` under `target`, replacing what was there.
pub fn save_secret(target: &str, secret: &Secret) -> Result<(), IpcError> {
    files_win::cred_write(target, user_of(target), secret.expose()).map_err(unreadable)
}

/// The secret kept under `target`, if any.
pub fn load_secret(target: &str) -> Result<Option<Secret>, IpcError> {
    Ok(files_win::cred_read(target)
        .map_err(unreadable)?
        .map(Secret::new))
}

/// Forgets `target`'s secret; nothing kept is no failure.
pub fn delete_secret(target: &str) -> Result<(), IpcError> {
    files_win::cred_delete(target)
        .map(|_| ())
        .map_err(unreadable)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn credential_target_format() {
        assert_eq!(
            credential_target(ConnKind::Ssh, "me", "server.example.com"),
            "io.github.thejaydenproject.files:ssh:me@server.example.com"
        );
        // Host names don't care about case; user names on a server do.
        assert_eq!(
            credential_target(ConnKind::Webdav, "Me", "DAV.Example.com:8443"),
            "io.github.thejaydenproject.files:webdav:Me@dav.example.com:8443"
        );
        assert_eq!(
            credential_target(ConnKind::Smb, "", "nas"),
            "io.github.thejaydenproject.files:smb:@nas"
        );
    }

    #[test]
    fn a_connections_secret_is_kept_under_its_server_not_its_whole_address() {
        let conn = |kind, host: &str, port| crate::Connection {
            id: "x".to_owned(),
            kind,
            name: "x".to_owned(),
            host: host.to_owned(),
            user: "me".to_owned(),
            port,
            path: None,
            options: std::collections::BTreeMap::new(),
        };
        let prefix = "io.github.thejaydenproject.files";
        assert_eq!(
            secret_target(&conn(ConnKind::Ssh, "server.example.com", None)),
            format!("{prefix}:ssh:me@server.example.com")
        );
        // Another port is another server.
        assert_eq!(
            secret_target(&conn(ConnKind::Ssh, "server.example.com", Some(2222))),
            format!("{prefix}:ssh:me@server.example.com:2222")
        );
        // The scheme is part of a WebDAV server: a password kept for https:// is never
        // the one for http:// on the same host.
        assert_eq!(
            secret_target(&conn(
                ConnKind::Webdav,
                "https://Dav.Example.com:8443/remote.php/files",
                None
            )),
            format!("{prefix}:webdav:me@https://dav.example.com:8443")
        );
        assert_eq!(
            secret_target(&conn(ConnKind::Webdav, "HTTP://dav.example.com/x", None)),
            format!("{prefix}:webdav:me@http://dav.example.com")
        );
        assert_eq!(
            secret_target(&conn(ConnKind::Smb, r"\\NAS\media\films", None)),
            format!("{prefix}:smb:me@nas")
        );
        assert_eq!(
            secret_target(&conn(ConnKind::Smb, "smb://nas/media", None)),
            format!("{prefix}:smb:me@nas")
        );
    }

    #[test]
    fn removing_a_connection_forgets_its_password_under_every_name_it_was_kept() {
        let config = crate::parse_ssh_config("Host box\n  HostName box.lan\n  User deploy\n");
        let entry = |user: &str| crate::Connection {
            id: "box".to_owned(),
            kind: ConnKind::Ssh,
            name: "box".to_owned(),
            host: "box".to_owned(),
            user: user.to_owned(),
            port: None,
            path: None,
            options: std::collections::BTreeMap::new(),
        };
        // No user in the entry: connecting signed in (and kept the password) as the
        // user ~/.ssh/config gives; the entry's own (empty) name is covered too.
        let targets = secret_targets_to_forget(&entry(""), &config);
        let prefix = "io.github.thejaydenproject.files";
        assert!(
            targets.contains(&format!("{prefix}:ssh:deploy@box")),
            "{targets:?}"
        );
        assert!(
            targets.contains(&format!("{prefix}:ssh:@box")),
            "{targets:?}"
        );
        // A named user is one target.
        assert_eq!(
            secret_targets_to_forget(&entry("me"), &config),
            [format!("{prefix}:ssh:me@box")]
        );
    }

    #[test]
    fn a_secret_never_prints() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(hidden)");
        assert_eq!(secret.expose(), "hunter2");
    }

    #[test]
    fn secrets_round_trip_through_credential_manager() {
        // A target no real entry can have (the app id, `.test.` and this run's own part),
        // so the owner's own entries are never read or touched.
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let target = format!(
            "io.github.thejaydenproject.files.test.{}.{nanos}:ssh:tester@127.0.0.1",
            std::process::id()
        );
        assert_eq!(load_secret(&target).unwrap(), None);
        save_secret(&target, &Secret::new("correct horse")).unwrap();
        assert_eq!(
            load_secret(&target).unwrap().as_ref().map(Secret::expose),
            Some("correct horse")
        );
        delete_secret(&target).unwrap();
        assert_eq!(load_secret(&target).unwrap(), None);
        // Forgetting what isn't kept is fine.
        delete_secret(&target).unwrap();
    }
}
