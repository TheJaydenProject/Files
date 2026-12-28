//! The elevated helper's requests (DESIGN §7.4): nine file operations and nothing else,
//! never "run a program", each path re-checked by the helper before it acts.

use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError};
use serde::{Deserialize, Serialize};

use crate::frame::Message;

/// What the helper can be asked; paths are absolute `\\?\` ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "camelCase")]
pub enum AdminRequest {
    /// Through `<name>.files-partial`, then a rename, as every copy goes.
    Copy {
        from: String,
        to: String,
        replace: bool,
    },
    Move {
        from: String,
        to: String,
        replace: bool,
    },
    /// A new name in the same folder.
    Rename {
        from: String,
        to: String,
    },
    Recycle {
        path: String,
    },
    DeletePermanently {
        path: String,
    },
    MakeFolder {
        path: String,
    },
    /// Read-only (1), hidden (2), system (4) and archive (0x20) only.
    SetAttributes {
        path: String,
        attributes: u32,
    },
    /// An edited file saved into a protected folder.
    WriteFile {
        path: String,
        bytes: Vec<u8>,
    },
    ExtractTo {
        archive: String,
        folder: String,
    },
}

/// Every request's kind on the wire, in the enum's order.
pub const ADMIN_KINDS: [&str; 9] = [
    "copy",
    "move",
    "rename",
    "recycle",
    "deletePermanently",
    "makeFolder",
    "setAttributes",
    "writeFile",
    "extractTo",
];

/// What a request that worked reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminDone {
    /// Where a recycled item went in the bin, so the move can be undone.
    pub in_bin: Option<String>,
}

/// Read-only, hidden, system and archive: the attributes the helper sets.
const SETTABLE: u32 = 0x1 | 0x2 | 0x4 | 0x20;
/// FILE_ATTRIBUTE_NORMAL: none at all.
const NORMAL: u32 = 0x80;

fn invalid(message: impl Into<String>) -> IpcError {
    IpcError::new(ErrorCode::Invalid, message)
}

fn internal(message: impl Into<String>) -> IpcError {
    IpcError::new(ErrorCode::Internal, message)
}

impl AdminRequest {
    fn paths(&self) -> [Option<&str>; 2] {
        match self {
            Self::Copy { from, to, .. }
            | Self::Move { from, to, .. }
            | Self::Rename { from, to } => [Some(from), Some(to)],
            Self::ExtractTo { archive, folder } => [Some(archive), Some(folder)],
            Self::Recycle { path }
            | Self::DeletePermanently { path }
            | Self::MakeFolder { path }
            | Self::SetAttributes { path, .. }
            | Self::WriteFile { path, .. } => [Some(path), None],
        }
    }

    /// Refuses a request with a path outside the rules, attributes beyond the four, or a
    /// rename that leaves its folder.
    pub fn check(&self) -> Result<(), IpcError> {
        for path in self.paths().into_iter().flatten() {
            checked_path(path)?;
        }
        match self {
            Self::SetAttributes { attributes, .. }
                if *attributes != NORMAL && attributes & !SETTABLE != 0 =>
            {
                Err(invalid(format!(
                    "The administrator helper doesn't set attributes 0x{attributes:X}."
                )))
            }
            Self::Rename { from, to } if Path::new(from).parent() != Path::new(to).parent() => {
                Err(invalid("A rename stays in its folder."))
            }
            _ => Ok(()),
        }
    }
}

/// `path` as the helper takes it: `\\?\C:\…`, or `\\?\UNC\server\share\…`.
pub fn admin_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\?\") {
        return text.into_owned();
    }
    match text.strip_prefix(r"\\") {
        Some(share) => format!(r"\\?\UNC\{share}"),
        None => format!(r"\\?\{text}"),
    }
}

/// A path the helper may act on: absolute `\\?\` on a drive letter or a share, with no
/// device namespace and no `.` or `..` part.
pub fn checked_path(text: &str) -> Result<PathBuf, IpcError> {
    let refuse = || invalid(format!("The administrator helper doesn't take “{text}”."));
    if text.contains('\0') {
        return Err(refuse());
    }
    let rest = text.strip_prefix(r"\\?\").ok_or_else(refuse)?;
    let inside = match rest.strip_prefix(r"UNC\") {
        Some(share) => {
            let mut names = share.splitn(3, '\\');
            let (server, share_name) = (names.next().unwrap_or(""), names.next().unwrap_or(""));
            // `.` and `?` name no computer: they're the device namespaces again.
            if server.is_empty()
                || share_name.is_empty()
                || server == "."
                || server.contains(['?', '*'])
            {
                return Err(refuse());
            }
            share
        }
        None => {
            let drive = rest.as_bytes();
            if drive.len() < 3
                || !drive[0].is_ascii_alphabetic()
                || drive[1] != b':'
                || drive[2] != b'\\'
            {
                return Err(refuse());
            }
            &rest[3..]
        }
    };
    // `\\?\` paths reach the file system as written: `..` would be a real step up.
    if inside.split('\\').any(|part| part == "." || part == "..") {
        return Err(refuse());
    }
    Ok(PathBuf::from(text))
}

/// The message main sends for `request`.
pub fn request_message(id: u64, request: &AdminRequest) -> Message {
    let mut tagged = serde_json::to_value(request).expect("a request is plain data");
    let kind = tagged["kind"].as_str().unwrap_or_default().to_owned();
    let body = tagged
        .get_mut("body")
        .map(serde_json::Value::take)
        .unwrap_or_default();
    Message {
        v: crate::frame::VERSION,
        id,
        kind,
        body,
    }
}

/// The request `message` carries, checked.
fn request_of(message: &Message) -> Result<AdminRequest, IpcError> {
    if message.v != crate::frame::VERSION {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "Files was updated. Restart to finish.",
        ));
    }
    if !ADMIN_KINDS.contains(&message.kind.as_str()) {
        return Err(invalid(format!(
            "The administrator helper has no request “{}”.",
            message.kind
        )));
    }
    let tagged = serde_json::json!({ "kind": message.kind, "body": message.body });
    let request: AdminRequest = serde_json::from_value(tagged).map_err(|_| {
        invalid(format!(
            "The request “{}” to the administrator helper isn't well formed.",
            message.kind
        ))
    })?;
    request.check()?;
    Ok(request)
}

/// The helper's answer to `message`: a version mismatch, an unknown kind or a path outside
/// the rules is refused; anything else goes to `run`.
pub fn reply_to(
    message: &Message,
    run: impl FnOnce(AdminRequest) -> Result<AdminDone, IpcError>,
) -> Message {
    let (kind, body) = match request_of(message).and_then(run) {
        Ok(done) => ("done", serde_json::to_value(done)),
        Err(error) => ("error", serde_json::to_value(error)),
    };
    Message {
        v: crate::frame::VERSION,
        id: message.id,
        kind: kind.to_owned(),
        body: body.unwrap_or_default(),
    }
}

/// What main makes of the helper's reply.
pub fn read_reply(message: Message) -> Result<AdminDone, IpcError> {
    let unreadable = || internal("The administrator helper's answer couldn't be read.");
    match message.kind.as_str() {
        "done" => serde_json::from_value(message.body).map_err(|_| unreadable()),
        "error" => Err(serde_json::from_value(message.body).unwrap_or_else(|_| unreadable())),
        other => Err(internal(format!(
            "The administrator helper answered “{other}”."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::VERSION;

    #[test]
    fn helper_rejects_shares_whose_server_names_no_computer() {
        // `.` and `?` are the device namespaces `\\.\` and `\\?\`; a wildcard is no name.
        for refused in [
            r"\\?\UNC\.\C:\a.txt",
            r"\\?\UNC\?\C:\a.txt",
            r"\\?\UNC\?\GLOBALROOT\Device\HarddiskVolume1",
            r"\\?\UNC\*\share\a.txt",
        ] {
            let refusal = checked_path(refused).expect_err(refused);
            assert_eq!(refusal.code, ErrorCode::Invalid, "{refused}");
        }
    }

    #[test]
    fn helper_rejects_relative_and_device_paths() {
        for refused in [
            "a.txt",
            r"C:a.txt",
            r"C:\a.txt",
            r"\\server\share\a.txt",
            r"\\.\C:\a.txt",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\a.txt",
            r"\\?\Volume{0b0c3e2a-0000-0000-0000-100000000000}\a.txt",
            r"\\?\C:\a\..\b.txt",
            r"\\?\C:\a\.\b.txt",
            r"\\?\C:a.txt",
            "\\\\?\\C:\\a\0b.txt",
        ] {
            let refusal = checked_path(refused).expect_err(refused);
            assert_eq!(refusal.code, ErrorCode::Invalid, "{refused}");
        }
        for taken in [r"\\?\C:\a.txt", r"\\?\D:\", r"\\?\UNC\server\share\a.txt"] {
            assert!(checked_path(taken).is_ok(), "{taken}");
        }
    }

    /// One request of each kind; a tenth kind fails to compile in `kind_of`.
    fn one_of_each() -> [AdminRequest; 9] {
        let p = || r"\\?\C:\a".to_owned();
        [
            AdminRequest::Copy {
                from: p(),
                to: p(),
                replace: false,
            },
            AdminRequest::Move {
                from: p(),
                to: p(),
                replace: false,
            },
            AdminRequest::Rename { from: p(), to: p() },
            AdminRequest::Recycle { path: p() },
            AdminRequest::DeletePermanently { path: p() },
            AdminRequest::MakeFolder { path: p() },
            AdminRequest::SetAttributes {
                path: p(),
                attributes: 1,
            },
            AdminRequest::WriteFile {
                path: p(),
                bytes: vec![1],
            },
            AdminRequest::ExtractTo {
                archive: p(),
                folder: p(),
            },
        ]
    }

    fn kind_of(request: &AdminRequest) -> &'static str {
        match request {
            AdminRequest::Copy { .. } => "copy",
            AdminRequest::Move { .. } => "move",
            AdminRequest::Rename { .. } => "rename",
            AdminRequest::Recycle { .. } => "recycle",
            AdminRequest::DeletePermanently { .. } => "deletePermanently",
            AdminRequest::MakeFolder { .. } => "makeFolder",
            AdminRequest::SetAttributes { .. } => "setAttributes",
            AdminRequest::WriteFile { .. } => "writeFile",
            AdminRequest::ExtractTo { .. } => "extractTo",
        }
    }

    #[test]
    fn no_run_program_request_exists() {
        let all = one_of_each();
        assert_eq!(all.each_ref().map(kind_of), ADMIN_KINDS);
        for request in &all {
            assert_eq!(request_message(1, request).kind, kind_of(request));
        }
        let run = Message {
            v: VERSION,
            id: 1,
            kind: "runProgram".into(),
            body: serde_json::json!({ "path": r"\\?\C:\Windows\System32\cmd.exe" }),
        };
        let reply = reply_to(&run, |_| panic!("a program was run"));
        assert_eq!(reply.kind, "error");
    }

    #[test]
    fn unknown_kind_gets_an_error_reply() {
        let asked = Message {
            v: VERSION,
            id: 7,
            kind: "explode".into(),
            body: serde_json::json!({}),
        };
        let reply = reply_to(&asked, |_| panic!("an unknown request ran"));
        assert_eq!((reply.id, reply.kind.as_str()), (7, "error"));
        let refusal = read_reply(reply).unwrap_err();
        assert_eq!(refusal.code, ErrorCode::Invalid);
    }

    #[test]
    fn a_newer_message_format_is_refused() {
        let mut asked = request_message(3, &one_of_each()[5].clone());
        asked.v = VERSION + 1;
        let refusal = read_reply(reply_to(&asked, |_| panic!("ran"))).unwrap_err();
        assert_eq!(refusal.message, "Files was updated. Restart to finish.");
    }

    #[test]
    fn a_request_reaches_the_helper_and_its_answer_comes_back() {
        let request = AdminRequest::Recycle {
            path: r"\\?\C:\a.txt".into(),
        };
        let done = AdminDone {
            in_bin: Some(r"C:\$Recycle.Bin\S-1\$R1.txt".into()),
        };
        let reply = reply_to(&request_message(9, &request), |got| {
            assert_eq!(got, request);
            Ok(done.clone())
        });
        assert_eq!(reply.id, 9);
        assert_eq!(read_reply(reply).unwrap(), done);

        // A path outside the rules never reaches it.
        let outside = AdminRequest::Recycle {
            path: r"C:\a.txt".into(),
        };
        let refusal = read_reply(reply_to(&request_message(10, &outside), |_| panic!("ran")));
        assert_eq!(refusal.unwrap_err().code, ErrorCode::Invalid);
    }

    #[test]
    fn attributes_beyond_the_four_are_refused() {
        let ok = AdminRequest::SetAttributes {
            path: r"\\?\C:\a".into(),
            attributes: 0x27,
        };
        assert!(ok.check().is_ok());
        let encrypted = AdminRequest::SetAttributes {
            path: r"\\?\C:\a".into(),
            attributes: 0x4000,
        };
        assert!(encrypted.check().is_err());
    }

    #[test]
    fn admin_paths_take_the_long_form() {
        assert_eq!(admin_path(Path::new(r"C:\a\b.txt")), r"\\?\C:\a\b.txt");
        assert_eq!(
            admin_path(Path::new(r"\\server\share\a")),
            r"\\?\UNC\server\share\a"
        );
        assert_eq!(admin_path(Path::new(r"\\?\C:\a")), r"\\?\C:\a");
    }
}
