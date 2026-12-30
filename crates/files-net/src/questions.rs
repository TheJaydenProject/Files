//! What a remote place asks the person (Part II net.dialog, which doubles as the question
//! queue): a new host key, a key's passphrase, a password, a server's own prompts, and a
//! clash on upload.

use std::future::Future;
use std::pin::Pin;

use crate::Secret;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// A server whose key Files has never seen: accept and remember it, or not.
    HostKey {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
    },
    /// The passphrase of an encrypted key file; `wrong` after a refused one.
    Passphrase { key_file: String, wrong: bool },
    /// The password for `user` on `host`; `wrong` after a refused one.
    Password {
        user: String,
        host: String,
        wrong: bool,
    },
    /// A server's own sign-in prompts (keyboard-interactive).
    Prompts {
        host: String,
        name: String,
        instructions: String,
        prompts: Vec<Prompt>,
    },
    /// The server's copy changed while you edited yours (DESIGN 9.4).
    UploadClash { name: String },
}

/// One of a server's prompts; `echo` false hides what is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

/// The person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A password or passphrase; `save` keeps it in Credential Manager once it works.
    Text {
        text: Secret,
        save: bool,
    },
    /// One answer per prompt, in order.
    Texts(Vec<Secret>),
    /// One of a clash's choices.
    Choice(ClashChoice),
    Cancel,
}

/// The upload clash's choices (DESIGN 9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClashChoice {
    OverwriteTheirs,
    KeepBoth,
    DownloadTheirsAndCompare,
}

/// Who answers: the Connect dialog's queue in the app, a script in tests.
pub trait Questions: Send + Sync {
    fn ask(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>>;
}
