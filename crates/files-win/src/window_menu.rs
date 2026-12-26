//! The window menu (Restore, Move, Size, Minimize, Maximize, Close) that a right-click
//! on a native titlebar opens. Files draws its own titlebar, so it opens the menu itself.

use std::io;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnableMenuItem, GetCursorPos, GetSystemMenu, IsZoomed, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED,
    PostMessageW, SC_MAXIMIZE, SC_MOVE, SC_RESTORE, SC_SIZE, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_SYSCOMMAND,
};

/// Which of the window menu's commands apply now, as Windows greys them on its own
/// titlebar: Restore only for a maximized window; Move, Size and Maximize only for one
/// that isn't. Minimize and Close always apply.
pub fn window_menu_states(is_maximized: bool) -> [(u32, bool); 4] {
    [
        (SC_RESTORE, is_maximized),
        (SC_MOVE, !is_maximized),
        (SC_SIZE, !is_maximized),
        (SC_MAXIMIZE, !is_maximized),
    ]
}

/// Opens window `hwnd`'s window menu under the mouse and runs the command picked, as a
/// right-click on a native titlebar does. It waits while the menu is open, so it must run
/// on the window's own thread.
pub fn show_window_menu(hwnd: isize) -> io::Result<()> {
    let hwnd = HWND(hwnd as _);
    // SAFETY: `hwnd` is a window of this process; `false` asks for the window's own menu.
    let menu = unsafe { GetSystemMenu(hwnd, false) };
    if menu.is_invalid() {
        return Err(io::Error::other("the window has no window menu"));
    }
    // SAFETY: `hwnd` is a valid window.
    let is_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    for (command, applies) in window_menu_states(is_maximized) {
        let state = if applies { MF_ENABLED } else { MF_GRAYED };
        // SAFETY: `menu` is the window's own menu; the result is only the item's old state.
        let _ = unsafe { EnableMenuItem(menu, command, MF_BYCOMMAND | state) };
    }
    let mut at = POINT::default();
    // SAFETY: `at` is a POINT this function owns, for Windows to write.
    unsafe { GetCursorPos(&raw mut at) }.map_err(io::Error::other)?;
    // SAFETY: `menu` and `hwnd` are valid; TPM_RETURNCMD returns the command picked (0 for
    // none) instead of sending it, so it can go to the window as its titlebar would.
    let picked = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        )
    };
    if picked.0 > 0 {
        let command = WPARAM(usize::try_from(picked.0).unwrap_or_default());
        // SAFETY: `hwnd` is valid; WM_SYSCOMMAND with the picked command is what the menu
        // sends from a native titlebar.
        unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, command, LPARAM(0)) }
            .map_err(io::Error::other)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Final review M-19: the menu greys what doesn't apply, as Windows' own does.
    #[test]
    fn the_window_menu_offers_what_applies_to_the_window_now() {
        assert_eq!(
            window_menu_states(false),
            [
                (SC_RESTORE, false),
                (SC_MOVE, true),
                (SC_SIZE, true),
                (SC_MAXIMIZE, true),
            ]
        );
        assert_eq!(
            window_menu_states(true),
            [
                (SC_RESTORE, true),
                (SC_MOVE, false),
                (SC_SIZE, false),
                (SC_MAXIMIZE, false),
            ]
        );
    }
}
