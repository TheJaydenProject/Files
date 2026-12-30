//! Keeping the PC awake while it records (DESIGN Part II, Captures: "Keep awake for": no
//! sleep, screen saver or idle lock), through a power request Windows shows with its
//! reason ("Files is recording") in `powercfg /requests`.

use std::io;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired,
    PowerSetRequest,
};
use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};
use windows::core::PWSTR;

/// A power request held until dropped: no sleep, and the screen stays on.
pub struct KeepAwake {
    request: HANDLE,
}

// SAFETY: the handle is only used to clear and close the request, which Windows allows
// from any thread.
unsafe impl Send for KeepAwake {}

impl KeepAwake {
    pub fn new(reason: &str) -> io::Result<KeepAwake> {
        let mut text: Vec<u16> = reason.encode_utf16().chain(std::iter::once(0)).collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: PWSTR(text.as_mut_ptr()),
            },
        };
        // SAFETY: the context points at `text`, alive for the call (Windows copies the
        // string); the handle is closed in Drop.
        unsafe {
            let request = PowerCreateRequest(&raw const context)?;
            let held = KeepAwake { request };
            PowerSetRequest(request, PowerRequestSystemRequired)?;
            PowerSetRequest(request, PowerRequestDisplayRequired)?;
            Ok(held)
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // SAFETY: the request made in `new`, cleared and closed once here; clearing one
        // that was never set fails harmlessly.
        unsafe {
            let _ = PowerClearRequest(self.request, PowerRequestSystemRequired);
            let _ = PowerClearRequest(self.request, PowerRequestDisplayRequired);
            let _ = CloseHandle(self.request);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_request_is_held_and_let_go() {
        // Held for a moment only: the PC's sleep timers aren't changed.
        let held = KeepAwake::new("Files is recording (a test)").unwrap();
        drop(held);
        let again = KeepAwake::new("Files is recording (a test)").unwrap();
        drop(again);
    }
}
