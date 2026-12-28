//! What one instance at a time needs from Windows (DESIGN §7.3): a named mutex, and
//! letting the running instance come to the front when a second launch hands it the work.

use std::io;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, SetLastError,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows_core::HSTRING;

/// A named mutex held open: while any handle to it is open, the name stays taken.
pub struct NamedMutex(HANDLE);

// SAFETY: a mutex handle may be used and closed from any thread; Files only closes it.
unsafe impl Send for NamedMutex {}
// SAFETY: as for Send: nothing but Drop touches the handle.
unsafe impl Sync for NamedMutex {}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Opens or makes the named mutex `name`; true with it when the name was taken already.
pub fn create_named_mutex(name: &str) -> io::Result<(NamedMutex, bool)> {
    let name = HSTRING::from(name);
    // SAFETY: `name` outlives the call; default security; not owned on creation. The last
    // error is cleared first, so afterwards it says only whether the name was taken.
    let handle = unsafe {
        SetLastError(ERROR_SUCCESS);
        CreateMutexW(None, false, &name)
    }?;
    let existed = io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS.0 as i32);
    Ok((NamedMutex(handle), existed))
}

/// Lets process `pid` bring its window to the front, as this process may: a second launch
/// hands that right to the running instance along with the work.
pub fn allow_set_foreground(pid: u32) {
    // SAFETY: a plain call; when it fails, the window just can't come to the front.
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_mutex_name_is_seen_as_taken_until_every_handle_closes() {
        let name = format!(
            r"Local\io.github.thejaydenproject.files.test-mutex-{}",
            std::process::id()
        );
        let (first, existed) = create_named_mutex(&name).unwrap();
        assert!(!existed, "made fresh");
        let (second, existed) = create_named_mutex(&name).unwrap();
        assert!(existed, "the name was taken");
        drop((first, second));
        let (_third, existed) = create_named_mutex(&name).unwrap();
        assert!(!existed, "free again once every handle closed");
    }
}
