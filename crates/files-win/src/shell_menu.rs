//! The Windows menu for files and folders (IContextMenu), as Explorer shows it on a
//! right-click, and one of its entries run by name.

use std::cell::RefCell;
use std::ffi::{CString, c_void};
use std::io;
use std::path::PathBuf;
use std::sync::Once;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_CANRENAME, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
    GCS_VERBW, IContextMenu, IContextMenu2, IContextMenu3, ILFindLastID, IShellFolder,
    SHBindToParent, SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetMenuItemCount,
    GetMenuItemID, HMENU, PostMessageW, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DRAWITEM, WM_INITMENUPOPUP,
    WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR, w};

/// CMIC_MASK_UNICODE, which windows-rs doesn't name: lpVerbW and the other wide fields
/// are read.
const CMIC_MASK_UNICODE: u32 = 0x4000;

/// The command ids the shell's entries take in a menu Files builds.
const FIRST: u32 = 1;
const LAST: u32 = 0x7FFF;

/// What was picked in the Windows menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellChosen {
    Nothing,
    /// The menu ran an entry: its verb, when the entry names one ("" when not).
    Ran(String),
    /// Rename: Files renames in place; the shell's own verb has no window to do it in.
    Rename,
}

/// Item id lists, freed when dropped.
struct Lists(Vec<*mut ITEMIDLIST>);

impl Drop for Lists {
    fn drop(&mut self) {
        for list in self.0.drain(..) {
            // SAFETY: each came from SHParseDisplayName and is freed once.
            unsafe { CoTaskMemFree(Some(list.cast_const().cast())) };
        }
    }
}

/// A selection's context menu, with the item id lists it was made from.
struct Menu {
    menu: IContextMenu,
    _lists: Lists,
}

/// The shell's context menu for `paths`, which must share one folder: refused otherwise,
/// as the menu is made from the first one's folder.
fn context_menu(owner: HWND, paths: &[PathBuf]) -> io::Result<Menu> {
    let folder_of = |path: &PathBuf| {
        path.parent()
            .map(|parent| parent.as_os_str().to_string_lossy().to_lowercase())
    };
    if let Some(first) = paths.first().map(folder_of)
        && paths.iter().any(|path| folder_of(path) != first)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The Windows menu works on items in one folder.",
        ));
    }
    let mut lists = Lists(Vec::with_capacity(paths.len()));
    for path in paths {
        let mut list = std::ptr::null_mut();
        // SAFETY: parses a full path into an id list that `lists` frees.
        unsafe {
            SHParseDisplayName(
                &HSTRING::from(path.as_os_str()),
                None,
                &raw mut list,
                0,
                None,
            )
        }?;
        lists.0.push(list);
    }
    let first = *lists
        .0
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Nothing was picked."))?;
    // SAFETY: the parent folder of the first item; the others share it (checked above), so
    // their last ids are children of the same folder. The lists outlive the call.
    let menu = unsafe {
        let folder: IShellFolder = SHBindToParent(first, None)?;
        let children: Vec<*const ITEMIDLIST> = lists
            .0
            .iter()
            .map(|&list| ILFindLastID(list).cast_const())
            .collect();
        folder.GetUIObjectOf(owner, &children, None)?
    };
    Ok(Menu {
        menu,
        _lists: lists,
    })
}
/// The verbs of the Windows menu for `paths` ("open", "copy", "delete", "properties"...),
/// as "Add from the system's menu..." would list them. Call it inside a COM apartment.
pub fn shell_verbs(paths: &[PathBuf]) -> io::Result<Vec<String>> {
    let made = context_menu(HWND::default(), paths)?;
    // SAFETY: a popup menu this function makes, fills and destroys.
    unsafe {
        let popup = CreatePopupMenu()?;
        let filled = made
            .menu
            .QueryContextMenu(popup, 0, FIRST, LAST, CMF_NORMAL);
        let verbs = filled.map(|| {
            (0..GetMenuItemCount(Some(popup)))
                .filter_map(|i| {
                    let id = GetMenuItemID(popup, i);
                    (FIRST..=LAST)
                        .contains(&id)
                        .then(|| verb_of(&made.menu, id - FIRST))
                        .flatten()
                })
                .collect()
        });
        let _ = DestroyMenu(popup);
        Ok(verbs?)
    }
}

/// The canonical verb of the entry at `offset`; None when its handler names none.
fn verb_of(menu: &IContextMenu, offset: u32) -> Option<String> {
    let mut buffer = [0u16; 256];
    // SAFETY: GCS_VERBW writes at most the buffer's length of UTF-16, NUL included.
    unsafe {
        menu.GetCommandString(
            offset as usize,
            GCS_VERBW,
            None,
            PSTR(buffer.as_mut_ptr().cast()),
            buffer.len() as u32,
        )
    }
    .ok()?;
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len])).filter(|verb| !verb.is_empty())
}

thread_local! {
    /// The menu being shown, for its owner window's submenu messages.
    static SHOWN: RefCell<(Option<IContextMenu3>, Option<IContextMenu2>)> =
        const { RefCell::new((None, None)) };
}

/// Hands the menu messages a shell submenu ("Send to", "Open with") needs to the menu.
unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(
        message,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        let handled = SHOWN.with(|shown| {
            let shown = shown.borrow();
            if let Some(three) = &shown.0 {
                let mut result = LRESULT(0);
                // SAFETY: forwards this window's own message to the live menu.
                if unsafe { three.HandleMenuMsg2(message, wparam, lparam, Some(&raw mut result)) }
                    .is_ok()
                {
                    return Some(result);
                }
            }
            if let Some(two) = &shown.1 {
                // SAFETY: as above.
                if unsafe { two.HandleMenuMsg(message, wparam, lparam) }.is_ok() {
                    return Some(LRESULT(0));
                }
            }
            None
        });
        if let Some(result) = handled {
            return result;
        }
    }
    // SAFETY: every other message gets the default handling.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A hidden window owned by `window`, to own the menu and take its messages.
struct Owner(HWND);

impl Owner {
    fn new(window: HWND) -> io::Result<Owner> {
        static CLASS: Once = Once::new();
        let class = w!("FilesShellMenuOwner");
        // SAFETY: registers the class once with this module and a static name; creates a
        // hidden tool window, destroyed in Drop on this thread.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            CLASS.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(owner_proc),
                    hInstance: instance.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                RegisterClassW(&raw const wc);
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(window),
                None,
                Some(instance.into()),
                None,
            )?;
            Ok(Owner(hwnd))
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: this thread made the window.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Shows the Windows menu for `paths` (one folder's items) at the screen point `at`,
/// owned by window `window`, and runs the entry picked, unless it is Rename, which is
/// Files' to do. Call it on the window's thread.
pub fn shell_menu(window: isize, paths: &[PathBuf], at: (i32, i32)) -> io::Result<ShellChosen> {
    let window = HWND(window as *mut c_void);
    let owner = Owner::new(window)?;
    let made = context_menu(owner.0, paths)?;
    // SAFETY: a popup menu this function makes, shows and destroys; the menu interfaces
    // stay live in SHOWN only while it is up.
    unsafe {
        let popup = CreatePopupMenu()?;
        let shown = show(&made.menu, popup, owner.0, window, at);
        let _ = DestroyMenu(popup);
        shown
    }
}

/// # Safety
/// `popup` must be a live, empty popup menu; `owner` a window of this thread.
unsafe fn show(
    menu: &IContextMenu,
    popup: HMENU,
    owner: HWND,
    window: HWND,
    at: (i32, i32),
) -> io::Result<ShellChosen> {
    // SAFETY: as the function's contract says.
    unsafe {
        menu.QueryContextMenu(popup, 0, FIRST, LAST, CMF_NORMAL | CMF_CANRENAME)
            .ok()?;
        SHOWN.with(|shown| *shown.borrow_mut() = (menu.cast().ok(), menu.cast().ok()));
        // A menu dismisses on a click elsewhere only while its owner is in front.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenuEx(
            popup,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            at.0,
            at.1,
            owner,
            None,
        );
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        SHOWN.with(|shown| *shown.borrow_mut() = (None, None));
        let id = u32::try_from(picked.0).unwrap_or(0);
        if !(FIRST..=LAST).contains(&id) {
            return Ok(ShellChosen::Nothing);
        }
        let verb = verb_of(menu, id - FIRST).unwrap_or_default();
        if verb.eq_ignore_ascii_case("rename") {
            return Ok(ShellChosen::Rename);
        }
        invoke(menu, window, Verb::Offset(id - FIRST), Some(at))?;
        Ok(ShellChosen::Ran(verb))
    }
}

/// An entry to run: by its place in the menu Files built, or by its verb.
enum Verb<'a> {
    Offset(u32),
    Name(&'a str),
}

fn invoke(
    menu: &IContextMenu,
    window: HWND,
    verb: Verb<'_>,
    at: Option<(i32, i32)>,
) -> io::Result<()> {
    let (ansi, wide);
    let (verb_a, verb_w) = match verb {
        // MAKEINTRESOURCE: an offset in place of a pointer.
        Verb::Offset(n) => (
            PCSTR(n as usize as *const u8),
            PCWSTR(n as usize as *const u16),
        ),
        Verb::Name(name) => {
            ansi = CString::new(name).map_err(io::Error::other)?;
            wide = HSTRING::from(name);
            (PCSTR(ansi.as_ptr().cast()), PCWSTR(wide.as_ptr()))
        }
    };
    let mut mask = CMIC_MASK_UNICODE;
    if at.is_some() {
        mask |= CMIC_MASK_PTINVOKE;
    }
    let (x, y) = at.unwrap_or_default();
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: mask,
        hwnd: window,
        lpVerb: verb_a,
        lpVerbW: verb_w,
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: POINT { x, y },
        ..Default::default()
    };
    // SAFETY: an EX block with its own size, its strings alive for the call.
    unsafe { menu.InvokeCommand((&raw const info).cast::<CMINVOKECOMMANDINFO>()) }?;
    Ok(())
}

/// Runs the Windows menu entry named `verb` on `paths` (one folder's items), as a pinned
/// entry does. Call it on the window's thread.
pub fn shell_invoke(window: isize, paths: &[PathBuf], verb: &str) -> io::Result<()> {
    let window = HWND(window as *mut c_void);
    let made = context_menu(window, paths)?;
    // SAFETY: a popup menu this function makes, fills and destroys; some entries take
    // their verbs only once the menu has been built.
    unsafe {
        let popup = CreatePopupMenu()?;
        let ran = made
            .menu
            .QueryContextMenu(popup, 0, FIRST, LAST, CMF_NORMAL)
            .ok()
            .map_err(io::Error::from)
            .and_then(|_| invoke(&made.menu, window, Verb::Name(verb), None));
        let _ = DestroyMenu(popup);
        ran
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComApartment;

    #[test]
    fn the_windows_menu_has_the_shells_own_entries() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let verbs = shell_verbs(&[file]).unwrap();
        for wanted in ["copy", "delete", "properties"] {
            assert!(verbs.iter().any(|v| v == wanted), "{wanted} in {verbs:?}");
        }
    }

    #[test]
    fn a_menu_for_items_in_two_folders_is_refused() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        for folder in ["a", "b"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join("same.txt"), "x").unwrap();
        }
        // Search results can come from two folders; the menu acts on one folder's items.
        let refused = shell_verbs(&[
            dir.path().join("a").join("same.txt"),
            dir.path().join("b").join("same.txt"),
        ])
        .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }
}
