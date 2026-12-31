//! SMB shares (DESIGN 10 "SMB share", Part II "Remote folders"): shares listed and signed
//! in to through Windows' own networking (WNet, NetShareEnum), drives mapped to free
//! letters, and only the drives Files mapped are ever disconnected by Files. Folders on
//! a share list through the local place, as UNC paths.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use files_core::{ErrorCode, IpcError};

use crate::Secret;

/// Why a Windows networking call failed, in the cases Files words differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WnetError {
    /// Files are open on the connection (ERROR_OPEN_FILES, ERROR_DEVICE_IN_USE).
    OpenFiles,
    /// The server wants a sign-in, or refused the one given.
    SignIn,
    /// Windows holds a sign-in to that server under another user name
    /// (ERROR_SESSION_CREDENTIAL_CONFLICT): asking for a password again can't help.
    OtherUser,
    /// The letter is taken already.
    LetterTaken,
    /// Any other Win32 error, with Windows' words.
    Other(u32, String),
    /// Windows didn't answer within the time Files waits (DESIGN 10: 15 s).
    TimedOut,
}

/// How long Files waits for one of Windows' networking calls (DESIGN 10).
pub const SMB_TIMEOUT: Duration = Duration::from_secs(15);

/// Runs `call` on a thread of its own and stops waiting after `limit`: a switched-off
/// server can keep Windows' own calls waiting 20 to 45 s. The call goes on by itself and
/// whatever it ends with is dropped.
pub fn with_timeout<T: Send + 'static>(
    limit: Duration,
    call: impl FnOnce() -> Result<T, WnetError> + Send + 'static,
) -> Result<T, WnetError> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("files-smb".into())
        .spawn(move || {
            let _ = tx.send(call());
        });
    if spawned.is_err() {
        return Err(WnetError::Other(
            0,
            "Files couldn't start a thread.".to_owned(),
        ));
    }
    rx.recv_timeout(limit).unwrap_or(Err(WnetError::TimedOut))
}

/// Windows' networking calls, behind a seam so the rules can be tested without a share.
pub trait Wnet: Send + Sync {
    /// GetLogicalDrives: bit 0 is A:, bit 25 is Z:.
    fn used_letters(&self) -> u32;
    /// WNetAddConnection2W: `letter` maps a drive; None only signs in.
    fn add_connection(
        &self,
        unc: &str,
        letter: Option<char>,
        user: Option<&str>,
        password: Option<&Secret>,
    ) -> Result<(), WnetError>;
    /// WNetCancelConnection2W on `X:`.
    fn cancel_connection(&self, letter: char, force: bool) -> Result<(), WnetError>;
    /// NetShareEnum: the server's disk shares, special ones (C$, IPC$) left out.
    fn share_names(&self, server: &str) -> Result<Vec<String>, WnetError>;
}

/// Windows' own networking.
pub struct WindowsWnet;

impl Wnet for WindowsWnet {
    fn used_letters(&self) -> u32 {
        files_win::logical_drives()
    }

    fn add_connection(
        &self,
        unc: &str,
        letter: Option<char>,
        user: Option<&str>,
        password: Option<&Secret>,
    ) -> Result<(), WnetError> {
        // Each call on a thread of its own, waited for 15 s at most (DESIGN 10).
        let local = letter.map(|l| format!("{l}:"));
        let (unc, user) = (unc.to_owned(), user.map(str::to_owned));
        let password = password.cloned();
        with_timeout(SMB_TIMEOUT, move || {
            files_win::wnet_add_connection(
                &unc,
                local.as_deref(),
                user.as_deref(),
                password.as_ref().map(Secret::expose),
            )
            .map_err(wnet_error)
        })
    }

    fn cancel_connection(&self, letter: char, force: bool) -> Result<(), WnetError> {
        with_timeout(SMB_TIMEOUT, move || {
            files_win::wnet_cancel_connection(&format!("{letter}:"), force).map_err(wnet_error)
        })
    }

    fn share_names(&self, server: &str) -> Result<Vec<String>, WnetError> {
        let server = server.to_owned();
        with_timeout(SMB_TIMEOUT, move || {
            files_win::net_share_names(&server).map_err(wnet_error)
        })
    }
}

/// A Win32 error from a networking call, in the cases Files words differently.
pub fn wnet_error(code: u32) -> WnetError {
    match code {
        // ERROR_OPEN_FILES, ERROR_DEVICE_IN_USE.
        2401 | 2404 => WnetError::OpenFiles,
        // ERROR_ACCESS_DENIED, ERROR_INVALID_PASSWORD, ERROR_NOT_AUTHENTICATED,
        // ERROR_LOGON_FAILURE.
        5 | 86 | 1244 | 1326 => WnetError::SignIn,
        // ERROR_SESSION_CREDENTIAL_CONFLICT.
        1219 => WnetError::OtherUser,
        // ERROR_ALREADY_ASSIGNED.
        85 => WnetError::LetterTaken,
        other => WnetError::Other(
            other,
            std::io::Error::from_raw_os_error(i32::try_from(other).unwrap_or(i32::MAX)).to_string(),
        ),
    }
}

/// The letters a drive could be mapped to, Z: first as Windows' own Map Network Drive
/// offers them, skipping every letter in use; A: to C: are never offered.
pub fn free_letters(used: u32) -> Vec<char> {
    ('D'..='Z')
        .rev()
        .filter(|&l| used & (1 << (l as u32 - 'A' as u32)) == 0)
        .collect()
}

/// The drives Files mapped while it ran: the only ones it disconnects.
//
// SIMPLIFICATION: kept for the run only, so after a restart Files leaves its own earlier
// mappings connected too, as it does anyone else's. Upgrade: keep the letters in
// state.toml beside the share each one maps.
#[derive(Default)]
pub struct DriveMaps {
    /// Each letter Files mapped, and the share it reaches (for the words).
    mapped: Mutex<HashMap<char, String>>,
}

impl DriveMaps {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<char, String>> {
        self.mapped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether Files mapped `letter`.
    pub fn is_files(&self, letter: char) -> bool {
        self.lock().contains_key(&letter.to_ascii_uppercase())
    }
}

/// `\\server\share\…` (or `smb://server/share/…`) -> (`server`, `share`).
pub fn server_and_share(unc: &str) -> Option<(String, String)> {
    let rest = unc
        .strip_prefix(r"\\")
        .map(|r| r.replace('/', "\\"))
        .or_else(|| {
            let lower = unc.to_ascii_lowercase();
            lower
                .strip_prefix("smb://")
                .map(|_| unc[6..].replace('/', "\\"))
        })?;
    let mut parts = rest.split('\\').filter(|p| !p.is_empty());
    let server = parts.next()?.to_owned();
    let share = parts.next()?.to_owned();
    Some((server, share))
}

/// A Windows networking failure as Files words it.
fn error_of(e: WnetError, place: &str) -> IpcError {
    match e {
        WnetError::SignIn => {
            IpcError::new(ErrorCode::NeedsAnswer, format!("{place} wants a sign-in"))
        }
        WnetError::OtherUser => IpcError::new(
            ErrorCode::Invalid,
            format!(
                "Windows is signed in to {place} under another user name already, and allows \
                 one sign-in per server. Disconnect that connection, a mapped drive perhaps, \
                 and try again."
            ),
        ),
        WnetError::OpenFiles => IpcError::new(
            ErrorCode::NeedsAnswer,
            format!("{place} has files open, so it was not disconnected."),
        ),
        WnetError::LetterTaken => IpcError::new(
            ErrorCode::Invalid,
            "That drive letter is in use.".to_owned(),
        ),
        WnetError::Other(code, words) => IpcError::new(
            ErrorCode::RemoteDown,
            format!("Windows couldn't reach {place}."),
        )
        .with_detail(format!("error {code}: {words}"))
        .retryable(),
        WnetError::TimedOut => IpcError::new(
            ErrorCode::RemoteDown,
            format!(
                "{place} didn't answer within {} seconds.",
                SMB_TIMEOUT.as_secs()
            ),
        )
        .retryable(),
    }
}

/// The share names on `server`, sorted; a server that wants a sign-in says so.
pub fn list_shares(wnet: &dyn Wnet, server: &str) -> Result<Vec<String>, IpcError> {
    match wnet.share_names(server) {
        Ok(mut names) => {
            names.sort_by_key(|n| n.to_lowercase());
            Ok(names)
        }
        Err(WnetError::SignIn) => Err(IpcError::new(
            ErrorCode::NeedsAnswer,
            format!("{server} wants a sign-in to list its shares, and none was given."),
        )),
        Err(e) => Err(error_of(e, server)),
    }
}

/// Signs in to `unc` (a share, or `\\server\IPC$` for the server) without a letter.
pub fn sign_in(wnet: &dyn Wnet, unc: &str, user: &str, password: &Secret) -> Result<(), IpcError> {
    let user = (!user.trim().is_empty()).then(|| user.trim());
    wnet.add_connection(unc, None, user, Some(password))
        .map_err(|e| error_of(e, unc))
}

/// Maps `unc` to `letter`, signing in with `user` and `password` when given.
pub fn map_drive(
    wnet: &dyn Wnet,
    maps: &DriveMaps,
    unc: &str,
    letter: char,
    user: Option<&str>,
    password: Option<&Secret>,
) -> Result<(), IpcError> {
    let letter = letter.to_ascii_uppercase();
    let free = free_letters(wnet.used_letters());
    if free.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Every drive letter is in use.",
        ));
    }
    if !free.contains(&letter) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("{letter}: is in use: pick another letter."),
        ));
    }
    wnet.add_connection(unc, Some(letter), user, password)
        .map_err(|e| error_of(e, unc))?;
    let share = server_and_share(unc).map_or_else(|| unc.to_owned(), |(_, share)| share);
    maps.lock().insert(letter, share);
    Ok(())
}

/// Disconnects `letter`: only a drive Files mapped, and with open files only when
/// `force` (the person said Disconnect anyway).
pub fn disconnect_drive(
    wnet: &dyn Wnet,
    maps: &DriveMaps,
    letter: char,
    force: bool,
) -> Result<(), IpcError> {
    let letter = letter.to_ascii_uppercase();
    if !maps.is_files(letter) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("{letter}: was not connected by Files, so Files leaves it connected."),
        ));
    }
    match wnet.cancel_connection(letter, force) {
        Ok(()) => {
            maps.lock().remove(&letter);
            Ok(())
        }
        Err(WnetError::OpenFiles) => {
            let share = maps
                .lock()
                .get(&letter)
                .cloned()
                .unwrap_or_else(|| format!("{letter}:"));
            Err(error_of(WnetError::OpenFiles, &share))
        }
        Err(e) => Err(error_of(e, &format!("{letter}:"))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Each connection added: the share, the letter, the user.
    type Added = Mutex<Vec<(String, Option<char>, Option<String>)>>;

    /// A pretend network: which letters are used, which calls fail and how.
    #[derive(Default)]
    struct Fake {
        used: Mutex<u32>,
        open_files_on: Mutex<HashSet<char>>,
        wants_sign_in: bool,
        added: Added,
        cancelled: Mutex<Vec<(char, bool)>>,
    }

    impl Wnet for Fake {
        fn used_letters(&self) -> u32 {
            *self.used.lock().unwrap()
        }
        fn add_connection(
            &self,
            unc: &str,
            letter: Option<char>,
            user: Option<&str>,
            password: Option<&Secret>,
        ) -> Result<(), WnetError> {
            if self.wants_sign_in && password.is_none() {
                return Err(WnetError::SignIn);
            }
            if let Some(l) = letter {
                *self.used.lock().unwrap() |= 1 << (l as u32 - 'A' as u32);
            }
            self.added
                .lock()
                .unwrap()
                .push((unc.to_owned(), letter, user.map(str::to_owned)));
            Ok(())
        }
        fn cancel_connection(&self, letter: char, force: bool) -> Result<(), WnetError> {
            if !force && self.open_files_on.lock().unwrap().contains(&letter) {
                return Err(WnetError::OpenFiles);
            }
            self.cancelled.lock().unwrap().push((letter, force));
            Ok(())
        }
        fn share_names(&self, _server: &str) -> Result<Vec<String>, WnetError> {
            if self.wants_sign_in {
                Err(WnetError::SignIn)
            } else {
                Ok(vec!["media".to_owned(), "backup".to_owned()])
            }
        }
    }

    const fn bit(letter: char) -> u32 {
        1 << (letter as u32 - 'A' as u32)
    }

    #[test]
    fn free_letters_skip_used_ones() {
        let used = bit('C') | bit('D') | bit('Z') | bit('X');
        let free = free_letters(used);
        assert_eq!(free.first(), Some(&'Y'));
        assert!(!free.contains(&'Z') && !free.contains(&'X') && !free.contains(&'D'));
        assert_eq!(free.last(), Some(&'E'));
        assert!(!free.contains(&'A') && !free.contains(&'B') && !free.contains(&'C'));
        // 26 letters, less A: to C: (never offered) and D:, X:, Z: (in use).
        assert_eq!(free.len(), 26 - 3 - 3);
        // Every letter used: none to offer.
        assert!(free_letters(u32::MAX).is_empty());
    }

    #[test]
    fn mapping_takes_the_chosen_letter_and_says_when_none_is_free() {
        let fake = Fake::default();
        let maps = DriveMaps::default();
        map_drive(
            &fake,
            &maps,
            r"\\nas\media",
            'M',
            Some("me"),
            Some(&Secret::new("pw")),
        )
        .unwrap();
        assert_eq!(
            fake.added.lock().unwrap()[0],
            (r"\\nas\media".to_owned(), Some('M'), Some("me".to_owned()))
        );
        // A letter in use isn't taken over.
        let taken = map_drive(&fake, &maps, r"\\nas\backup", 'M', None, None).unwrap_err();
        assert_eq!(taken.code, ErrorCode::Invalid);
        *fake.used.lock().unwrap() = u32::MAX;
        let none = map_drive(&fake, &maps, r"\\nas\backup", 'Q', None, None).unwrap_err();
        assert_eq!(none.message, "Every drive letter is in use.");
    }

    #[test]
    fn foreign_mapping_is_left_alone() {
        let fake = Fake::default();
        let maps = DriveMaps::default();
        let refused = disconnect_drive(&fake, &maps, 'S', false).unwrap_err();
        assert_eq!(
            refused.message,
            "S: was not connected by Files, so Files leaves it connected."
        );
        assert!(fake.cancelled.lock().unwrap().is_empty());
        // One Files mapped goes.
        map_drive(&fake, &maps, r"\\nas\media", 'M', None, None).unwrap();
        disconnect_drive(&fake, &maps, 'M', false).unwrap();
        assert_eq!(fake.cancelled.lock().unwrap()[0], ('M', false));
        // And is Files' no longer.
        assert!(disconnect_drive(&fake, &maps, 'M', false).is_err());
    }

    #[test]
    fn open_files_block_disconnect_without_force() {
        let fake = Fake::default();
        let maps = DriveMaps::default();
        map_drive(&fake, &maps, r"\\nas\media", 'M', None, None).unwrap();
        fake.open_files_on.lock().unwrap().insert('M');
        let blocked = disconnect_drive(&fake, &maps, 'M', false).unwrap_err();
        // The window asks "Disconnect M: anyway?" on this code.
        assert_eq!(blocked.code, ErrorCode::NeedsAnswer);
        assert_eq!(
            blocked.message,
            "media has files open, so it was not disconnected."
        );
        assert!(fake.cancelled.lock().unwrap().is_empty());
        disconnect_drive(&fake, &maps, 'M', true).unwrap();
        assert_eq!(fake.cancelled.lock().unwrap()[0], ('M', true));
    }

    #[test]
    fn a_server_that_wants_a_sign_in_says_so() {
        let open = Fake::default();
        assert_eq!(list_shares(&open, "nas").unwrap(), ["backup", "media"]);
        let locked = Fake {
            wants_sign_in: true,
            ..Fake::default()
        };
        let asked = list_shares(&locked, "nas").unwrap_err();
        assert_eq!(asked.code, ErrorCode::NeedsAnswer);
        assert_eq!(
            asked.message,
            "nas wants a sign-in to list its shares, and none was given."
        );
        sign_in(&locked, r"\\nas\IPC$", "me", &Secret::new("pw")).unwrap();
        assert_eq!(
            locked.added.lock().unwrap()[0].1,
            None,
            "a sign-in maps no letter"
        );
    }

    #[test]
    fn a_call_that_hangs_stops_being_waited_for() {
        let started = std::time::Instant::now();
        let slow = with_timeout(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_millis(600));
            Ok(())
        });
        assert_eq!(slow, Err(WnetError::TimedOut));
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(with_timeout(Duration::from_secs(5), || Ok(7)), Ok(7));
        let words = error_of(WnetError::TimedOut, r"\\nas\media");
        assert_eq!(words.code, ErrorCode::RemoteDown);
        assert_eq!(
            words.message,
            r"\\nas\media didn't answer within 15 seconds."
        );
        assert!(words.retryable);
    }

    #[test]
    fn windows_errors_word_as_files_does() {
        assert_eq!(wnet_error(2401), WnetError::OpenFiles);
        assert_eq!(wnet_error(2404), WnetError::OpenFiles);
        assert_eq!(wnet_error(1326), WnetError::SignIn);
        assert_eq!(wnet_error(5), WnetError::SignIn);
        assert_eq!(wnet_error(85), WnetError::LetterTaken);
        assert!(matches!(wnet_error(67), WnetError::Other(67, _)));
    }

    #[test]
    fn a_sign_in_under_another_user_name_is_said_plainly_not_asked_again() {
        // ERROR_SESSION_CREDENTIAL_CONFLICT: Windows holds one sign-in per server, so a
        // password typed for another name meets the same refusal.
        assert_eq!(wnet_error(1219), WnetError::OtherUser);
        let words = error_of(WnetError::OtherUser, r"\\nas\media");
        assert_eq!(words.code, ErrorCode::Invalid);
        assert_eq!(
            words.message,
            r"Windows is signed in to \\nas\media under another user name already, and allows one sign-in per server. Disconnect that connection, a mapped drive perhaps, and try again."
        );
    }

    #[test]
    #[ignore = "needs a share on this PC, and this slice may not create one (no net use, no \
                new shares); run by hand against a test share"]
    fn a_real_share_lists_maps_and_disconnects() {
        let wnet = WindowsWnet;
        let maps = DriveMaps::default();
        let shares = list_shares(&wnet, "localhost").unwrap();
        let share = shares.first().expect("a share on this PC");
        let letter = *free_letters(wnet.used_letters()).first().unwrap();
        map_drive(
            &wnet,
            &maps,
            &format!(r"\\localhost\{share}"),
            letter,
            None,
            None,
        )
        .unwrap();
        disconnect_drive(&wnet, &maps, letter, false).unwrap();
    }

    #[test]
    fn a_unc_path_names_its_server_and_share() {
        assert_eq!(
            server_and_share(r"\\nas\media\films\a.mkv"),
            Some(("nas".to_owned(), "media".to_owned()))
        );
        assert_eq!(
            server_and_share("smb://nas/media"),
            Some(("nas".to_owned(), "media".to_owned()))
        );
        assert_eq!(server_and_share(r"\\nas"), None);
        assert_eq!(server_and_share(r"C:\x"), None);
    }
}
