use std::io::ErrorKind;

use serde::{Deserialize, Serialize};

/// What kind of failure crossed the IPC boundary (DESIGN 7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    AccessDenied,
    InUse,
    Busy,
    Cancelled,
    Invalid,
    TooBig,
    RemoteDown,
    NeedsAnswer,
    /// An encrypted archive: the password dialog asks for it (`archive.password`).
    NeedsPassword,
    Unsupported,
    Internal,
}

/// The one shape every failure takes when it reaches the UI (DESIGN 7.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct IpcError {
    pub code: ErrorCode,
    /// Plain words, shown to the user as-is.
    pub message: String,
    /// For the log and "Copy diagnostics".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub detail: Option<String>,
    pub retryable: bool,
    /// Shows "Retry as admin".
    pub admin_would_help: bool,
}

impl IpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
            retryable: false,
            admin_would_help: false,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    pub fn admin_would_help(mut self) -> Self {
        self.admin_would_help = true;
        self
    }
}

/// Win32 ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION: another program holds the file.
const IN_USE_OS_ERRORS: [i32; 2] = [32, 33];

impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error()
            .is_some_and(|c| IN_USE_OS_ERRORS.contains(&c))
        {
            return Self::new(ErrorCode::InUse, "It's in use by another program.").retryable();
        }
        match e.kind() {
            ErrorKind::NotFound => {
                Self::new(ErrorCode::NotFound, "That file or folder doesn't exist.")
            }
            ErrorKind::PermissionDenied => {
                Self::new(ErrorCode::AccessDenied, "Windows refused access.").admin_would_help()
            }
            ErrorKind::Interrupted => Self::new(ErrorCode::Cancelled, "Cancelled."),
            _ => Self::new(ErrorCode::Internal, "Something unexpected went wrong.")
                .with_detail(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_codes_snake_case() {
        assert_eq!(
            serde_json::to_string(&ErrorCode::AccessDenied).unwrap(),
            "\"access_denied\""
        );
    }

    #[test]
    fn serializes_fields_camel_case() {
        let v =
            serde_json::to_value(IpcError::new(ErrorCode::InUse, "x").admin_would_help()).unwrap();
        assert_eq!(v["code"], "in_use");
        assert_eq!(v["adminWouldHelp"], true);
    }

    #[test]
    fn maps_not_found() {
        let e: IpcError = std::io::Error::from(std::io::ErrorKind::NotFound).into();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(!e.retryable);
    }

    #[test]
    fn maps_sharing_violation_to_in_use_retryable() {
        let e: IpcError = std::io::Error::from_raw_os_error(32).into(); // ERROR_SHARING_VIOLATION
        assert_eq!(e.code, ErrorCode::InUse);
        assert!(e.retryable);
    }

    #[test]
    fn maps_permission_denied_with_admin_hint() {
        let e: IpcError = std::io::Error::from(std::io::ErrorKind::PermissionDenied).into();
        assert_eq!(e.code, ErrorCode::AccessDenied);
        assert!(e.admin_would_help);
    }
}
