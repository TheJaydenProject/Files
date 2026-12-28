//! The terminal a command line was typed in (DESIGN §7.1): Files is a windowed program, so
//! it joins its parent's console to print results and errors.

use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

/// Joins the console of the program that started Files; false when there's none (started
/// from Explorer) or Files has a console of its own already.
pub fn attach_parent_console() -> bool {
    // SAFETY: a plain call; when it fails, Files stays without a console, as before.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok()
}
