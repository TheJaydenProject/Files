//! OLE drag and drop: a drop target on a window and on its webview's windows, the
//! shell's data object for dragging files out, and shortcuts for "Create shortcuts here".

use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::fs::OpenOptions;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use windows::Win32::Foundation::{DRAGDROP_E_INVALIDHWND, HWND, LPARAM, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, DVASPECT_CONTENT, FORMATETC,
    IDataObject, IPersistFile, STGM_READ, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, CLSID_DragDropHelper, DragQueryFileW, HDROP, IDropTargetHelper,
    IShellItemArray, IShellLinkW, SHCreateShellItemArrayFromDataObject,
    SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName, SIGDN_FILESYSPATH,
    ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, IsChild};
use windows::core::{BOOL, HSTRING, Interface, Ref, implement};

use crate::ComApartment;

/// What a drop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEffect {
    None,
    Copy,
    Move,
    /// Makes shortcuts.
    Link,
}

impl DropEffect {
    /// As OLE's DROPEFFECT bits.
    pub fn bits(self) -> u32 {
        match self {
            DropEffect::None => 0,
            DropEffect::Copy => 1,
            DropEffect::Move => 2,
            DropEffect::Link => 4,
        }
    }
}

/// The effects a drag's source allows, as DROPEFFECT bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effects(pub u32);

impl Effects {
    pub const COPY: Effects = Effects(1);
    pub const MOVE: Effects = Effects(2);
    pub const LINK: Effects = Effects(4);
    pub const ALL: Effects = Effects(7);

    pub fn allows(self, effect: DropEffect) -> bool {
        effect != DropEffect::None && self.0 & effect.bits() != 0
    }
}

/// The keys held during a drag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DragKeys {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What a window does with a drag over it. Called on the window's thread; a point is in
/// the window's client pixels.
pub trait DropHandler {
    /// A drag of files came over the window: the effect it would have at `at`.
    fn enter(
        &self,
        paths: &[PathBuf],
        at: (i32, i32),
        keys: DragKeys,
        allowed: Effects,
    ) -> DropEffect;
    fn over(&self, at: (i32, i32), keys: DragKeys, allowed: Effects) -> DropEffect;
    fn leave(&self);
    /// The drop: the effect to report to the source, which deletes the originals after a
    /// move it is told of.
    fn dropped(
        &self,
        paths: Vec<PathBuf>,
        at: (i32, i32),
        keys: DragKeys,
        allowed: Effects,
    ) -> DropEffect;
}

/// The drop targets on a window and the windows inside it, revoked when this is dropped.
pub struct DropRegistration {
    container: HWND,
    windows: Vec<HWND>,
    /// The only strong reference: a target OLE keeps after a failed revoke holds a weak
    /// one, so the handler and what it holds still go (wry learnt this).
    _handler: Rc<dyn DropHandler>,
}

/// Makes `handler` the drop target of window `container` and of every window inside it.
/// A webview's own windows take a drag before their parent does, so their targets (the
/// webview's) are replaced, as wry does for Tauri's handler. Call it on the window's
/// thread.
pub fn register_drop_target(container: isize, handler: Rc<dyn DropHandler>) -> DropRegistration {
    let container = HWND(container as *mut c_void);
    // SAFETY: OLE on this thread for drag and drop; already started is fine (S_FALSE).
    let _ = unsafe { OleInitialize(None) };
    let mut windows = vec![container];
    // SAFETY: the callback pushes onto `windows`, which outlives the enumeration.
    unsafe {
        let _ = EnumChildWindows(
            Some(container),
            Some(collect_window),
            LPARAM(&raw mut windows as isize),
        );
    }
    let mut registered = Vec::new();
    for hwnd in windows {
        let target: IDropTarget = Target::new(container, Rc::downgrade(&handler)).into();
        // SAFETY: `hwnd` is the container or a window inside it, which this thread or the
        // webview made; a window of the webview's browser process refuses, and is skipped.
        let is_ours = unsafe { RevokeDragDrop(hwnd) } != Err(DRAGDROP_E_INVALIDHWND.into())
            && unsafe { RegisterDragDrop(hwnd, &target) }.is_ok();
        if is_ours {
            registered.push(hwnd);
        }
    }
    DropRegistration {
        container,
        windows: registered,
        _handler: handler,
    }
}

impl Drop for DropRegistration {
    fn drop(&mut self) {
        for hwnd in self.windows.drain(..) {
            // A window the webview already destroyed can't be revoked, and its handle may
            // name another window by now.
            // SAFETY: only windows still the container or inside it are revoked.
            let is_live =
                hwnd == self.container || unsafe { IsChild(self.container, hwnd) }.as_bool();
            if is_live {
                let _ = unsafe { RevokeDragDrop(hwnd) };
            }
        }
    }
}

unsafe extern "system" fn collect_window(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the `Vec<HWND>` register_drop_target passes, alive for the call.
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

/// A drop target's state, touched only on the thread that registered it.
struct OnThread<T>(T);

// SAFETY: OLE calls a drop target registered with RegisterDragDrop only on the thread
// that registered it (a single-threaded apartment), and Files never hands one to another
// thread; windows-rs asks every object it implements to be Send and Sync regardless. The
// promise covers the drop target's state alone, never whatever else OnThread might wrap.
unsafe impl Send for OnThread<TargetState> {}
// SAFETY: as for Send: one thread only.
unsafe impl Sync for OnThread<TargetState> {}

#[implement(IDropTarget)]
struct Target(OnThread<TargetState>);

struct TargetState {
    /// The window whose client pixels a point is given in.
    window: HWND,
    handler: Weak<dyn DropHandler>,
    /// Shows the source's drag image over the window.
    helper: Option<IDropTargetHelper>,
    paths: RefCell<Vec<PathBuf>>,
}

impl Target {
    fn new(window: HWND, handler: Weak<dyn DropHandler>) -> Target {
        // SAFETY: creates the shell's drag image helper; without one, the image just
        // doesn't show over the window.
        let helper =
            unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
        Target(OnThread(TargetState {
            window,
            handler,
            helper,
            paths: RefCell::new(Vec::new()),
        }))
    }

    fn state(&self) -> &TargetState {
        &self.0.0
    }

    fn client(&self, at: &POINTL) -> (i32, i32) {
        let mut point = POINT { x: at.x, y: at.y };
        // SAFETY: converts a point for this window; on failure it stays in screen pixels.
        let _ = unsafe { ScreenToClient(self.state().window, &raw mut point) };
        (point.x, point.y)
    }
}

fn keys_of(state: MODIFIERKEYS_FLAGS) -> DragKeys {
    // MK_SHIFT, MK_CONTROL and MK_ALT (0x20, which windows-rs doesn't name).
    DragKeys {
        ctrl: state.0 & 0x8 != 0,
        shift: state.0 & 0x4 != 0,
        alt: state.0 & 0x20 != 0,
    }
}

/// Sets `effect` to `chosen`; OLE's out pointer may be null.
fn report(effect: *mut DROPEFFECT, chosen: DropEffect) {
    if !effect.is_null() {
        // SAFETY: OLE passes a valid DROPEFFECT to fill, checked non-null.
        unsafe { *effect = DROPEFFECT(chosen.bits()) };
    }
}

fn allowed(effect: *mut DROPEFFECT) -> Effects {
    if effect.is_null() {
        return Effects(0);
    }
    // SAFETY: OLE passes the source's allowed effects here, checked non-null.
    Effects(unsafe { (*effect).0 })
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let paths = data.as_ref().map(paths_in).unwrap_or_default();
        let chosen = match self.state().handler.upgrade() {
            Some(handler) if !paths.is_empty() => {
                handler.enter(&paths, self.client(at), keys_of(keys), allowed(effect))
            }
            _ => DropEffect::None,
        };
        *self.state().paths.borrow_mut() = paths;
        report(effect, chosen);
        if let (Some(helper), Some(data)) = (&self.state().helper, data.as_ref()) {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: forwards the drag to the shell's helper with OLE's own arguments.
            let _ = unsafe {
                helper.DragEnter(
                    self.state().window,
                    data,
                    &raw const point,
                    DROPEFFECT(chosen.bits()),
                )
            };
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let chosen = match self.state().handler.upgrade() {
            Some(handler) if !self.state().paths.borrow().is_empty() => {
                handler.over(self.client(at), keys_of(keys), allowed(effect))
            }
            _ => DropEffect::None,
        };
        report(effect, chosen);
        if let Some(helper) = &self.state().helper {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: as in DragEnter.
            let _ = unsafe { helper.DragOver(&raw const point, DROPEFFECT(chosen.bits())) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        let had_files = !self.state().paths.take().is_empty();
        if had_files && let Some(handler) = self.state().handler.upgrade() {
            handler.leave();
        }
        if let Some(helper) = &self.state().helper {
            // SAFETY: as in DragEnter.
            let _ = unsafe { helper.DragLeave() };
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let paths = self.state().paths.take();
        let chosen = match self.state().handler.upgrade() {
            Some(handler) if !paths.is_empty() => {
                handler.dropped(paths, self.client(at), keys_of(keys), allowed(effect))
            }
            _ => DropEffect::None,
        };
        report(effect, chosen);
        if let (Some(helper), Some(data)) = (&self.state().helper, data.as_ref()) {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: as in DragEnter.
            let _ = unsafe { helper.Drop(data, &raw const point, DROPEFFECT(chosen.bits())) };
        }
        Ok(())
    }
}

/// The file-system paths a drag carries; none for virtual items (an email's
/// attachment) or anything else that isn't files.
pub(crate) fn paths_in(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: GetData fills a medium this function owns and releases; the HDROP in it
    // is read only before the release.
    unsafe {
        if let Ok(mut medium) = data.GetData(&raw const format) {
            let paths = hdrop_paths(&medium);
            ReleaseStgMedium(&raw mut medium);
            if !paths.is_empty() {
                return paths;
            }
        }
        // Explorer can't build CF_HDROP for a path of 260 characters or more; the shell
        // item array has no such limit.
        let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else {
            return Vec::new();
        };
        let count = items.GetCount().unwrap_or(0);
        let mut paths = Vec::new();
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else {
                continue;
            };
            if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                paths.push(PathBuf::from(OsString::from_wide(name.as_wide())));
                CoTaskMemFree(Some(name.0.cast()));
            }
        }
        paths
    }
}

/// The paths in a CF_HDROP medium; none when the source answered with another kind of
/// medium, whose union then holds something else entirely.
///
/// # Safety
/// `medium` must be one GetData filled and not yet released.
unsafe fn hdrop_paths(medium: &STGMEDIUM) -> Vec<PathBuf> {
    if medium.tymed != TYMED_HGLOBAL.0 as u32 {
        return Vec::new();
    }
    // SAFETY: as the function's contract says; an HGLOBAL medium holds `hGlobal`.
    unsafe {
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut name = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut name));
            paths.push(PathBuf::from(OsString::from_wide(&name[..len])));
        }
        paths
    }
}

/// The shell's data object for `paths`, as Explorer drags them: other programs take
/// files, shortcuts or a copy from it as they would from Explorer.
pub(crate) fn data_object(paths: &[PathBuf]) -> io::Result<IDataObject> {
    let mut lists: Vec<*mut ITEMIDLIST> = Vec::with_capacity(paths.len());
    let made = (|| -> io::Result<IDataObject> {
        for path in paths {
            let mut list = std::ptr::null_mut();
            // SAFETY: parses a full path into an item id list this function frees below.
            unsafe {
                SHParseDisplayName(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    &raw mut list,
                    0,
                    None,
                )
            }?;
            lists.push(list);
        }
        let constant: Vec<*const ITEMIDLIST> = lists.iter().map(|l| l.cast_const()).collect();
        // SAFETY: the lists are valid while `lists` holds them; the array copies them.
        unsafe {
            let items = SHCreateShellItemArrayFromIDLists(&constant)?;
            Ok(items.BindToHandler(None, &BHID_DataObject)?)
        }
    })();
    for list in lists {
        // SAFETY: each came from SHParseDisplayName and is freed once.
        unsafe { CoTaskMemFree(Some(list.cast_const().cast())) };
    }
    made
}

/// Drags `paths`, which share one folder, out of window `hwnd` with the shell's drag
/// image; the effect the drop target reported. Call it on the window's thread while the
/// mouse button is still down: it returns when the drag ends, at once when no button is
/// down any more.
pub fn drag_out(hwnd: isize, paths: &[PathBuf]) -> io::Result<DropEffect> {
    drag_out_while(hwnd, paths, is_a_button_down)
}

/// Whether a mouse button is down now. The physical buttons: either, as a left-handed
/// mouse swaps them.
fn is_a_button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON].into_iter().any(|key| {
        // SAFETY: reads the state of one virtual key.
        let state = unsafe { GetAsyncKeyState(i32::from(key.0)) };
        // The high bit: down now.
        state < 0
    })
}

/// `drag_out`, asking `is_down` first. Started with no button down, the drag would wait
/// for the mouse to move and then drop wherever the pointer was: the button was let go
/// before the drag got here.
fn drag_out_while(
    hwnd: isize,
    paths: &[PathBuf],
    is_down: impl Fn() -> bool,
) -> io::Result<DropEffect> {
    if !is_down() {
        return Ok(DropEffect::None);
    }
    let data = data_object(paths)?;
    // SAFETY: a modal drag loop on this thread with the shell's own drop source; the data
    // object lives for the call.
    let effect = unsafe {
        SHDoDragDrop(
            Some(HWND(hwnd as *mut c_void)),
            &data,
            None,
            DROPEFFECT(Effects::ALL.0),
        )
    }?;
    Ok(match effect.0 {
        e if e & 2 != 0 => DropEffect::Move,
        e if e & 1 != 0 => DropEffect::Copy,
        e if e & 4 != 0 => DropEffect::Link,
        _ => DropEffect::None,
    })
}

/// Makes a shortcut file `lnk` leading to `target`; refuses to replace a file already
/// there. Works on any thread.
pub fn make_shortcut(target: &Path, lnk: &Path) -> io::Result<()> {
    // Claimed first, so a file of that name that appeared meanwhile is never replaced.
    OpenOptions::new().write(true).create_new(true).open(lnk)?;
    let saved = (|| -> windows::core::Result<()> {
        let _com = ComApartment::enter();
        // SAFETY: standard shell link calls on objects made here.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true)
        }
    })();
    if let Err(e) = saved {
        let _ = std::fs::remove_file(lnk);
        return Err(e.into());
    }
    Ok(())
}

/// Where the shortcut file `lnk` leads. Works on any thread.
pub fn shortcut_target(lnk: &Path) -> io::Result<PathBuf> {
    let _com = ComApartment::enter();
    // SAFETY: standard shell link calls on objects made here; GetPath writes at most the
    // buffer's length, NUL included.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)?;
        let mut buffer = vec![0u16; 32_768];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0)?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Ok(PathBuf::from(OsString::from_wide(&buffer[..len])))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Records what the target tells it, and answers with a copy.
    #[derive(Default)]
    struct Recorder {
        seen: RefCell<Vec<String>>,
    }

    impl DropHandler for Recorder {
        fn enter(
            &self,
            paths: &[PathBuf],
            _: (i32, i32),
            keys: DragKeys,
            allowed: Effects,
        ) -> DropEffect {
            self.seen.borrow_mut().push(format!(
                "enter {} ctrl={} allowed={}",
                paths.len(),
                keys.ctrl,
                allowed.0
            ));
            DropEffect::Copy
        }

        fn over(&self, _: (i32, i32), _: DragKeys, _: Effects) -> DropEffect {
            self.seen.borrow_mut().push("over".to_owned());
            DropEffect::Copy
        }

        fn leave(&self) {
            self.seen.borrow_mut().push("leave".to_owned());
        }

        fn dropped(
            &self,
            paths: Vec<PathBuf>,
            _: (i32, i32),
            _: DragKeys,
            _: Effects,
        ) -> DropEffect {
            let names: Vec<String> = paths
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            self.seen
                .borrow_mut()
                .push(format!("drop {}", names.join(",")));
            DropEffect::Copy
        }
    }

    #[test]
    fn a_drag_with_no_mouse_button_down_never_starts() {
        // Seen in the app: a drag started after the button was let go waited for the
        // mouse to move, then dropped wherever the pointer was.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let effect = drag_out_while(0, &[file], || false).unwrap();
        assert_eq!(effect, DropEffect::None);
    }
    /// Compiles only while `T` isn't Send: with Send both impls apply and the call is
    /// ambiguous (how a missing auto trait is asserted without a crate).
    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

    #[test]
    fn a_drop_medium_that_isnt_an_hglobal_gives_no_paths() {
        use windows::Win32::Foundation::GlobalFree;
        use windows::Win32::System::Com::{STGMEDIUM_0, TYMED, TYMED_NULL};

        // DROPFILES: where the names start, a point, whether that's in the non-client
        // area, and wide names; then one name, and the empty one ending the list.
        let mut list = Vec::new();
        for field in [20u32, 0, 0, 0, 1] {
            list.extend_from_slice(&field.to_le_bytes());
        }
        list.extend(
            r"C:\a.txt"
                .encode_utf16()
                .chain([0, 0])
                .flat_map(u16::to_le_bytes),
        );
        let memory = crate::clipboard::global_copy(&list).unwrap();
        let medium = |tymed: TYMED| STGMEDIUM {
            tymed: tymed.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        // SAFETY: both media hold the live block above, freed once after both reads.
        let (as_hglobal, mislabelled) = unsafe {
            (
                hdrop_paths(&medium(TYMED_HGLOBAL)),
                hdrop_paths(&medium(TYMED_NULL)),
            )
        };
        // SAFETY: the block was allocated above and is freed once, here.
        let _ = unsafe { GlobalFree(Some(memory)) };
        assert_eq!(as_hglobal, [PathBuf::from(r"C:\a.txt")]);
        // A confused source answers CF_HDROP with another kind of medium; the union then
        // holds whatever that kind holds, so it's never read as a list of files.
        assert_eq!(mislabelled, Vec::<PathBuf>::new());
    }

    #[test]
    fn on_thread_promises_send_only_for_the_drop_targets_state() {
        // OnThread's unsafe Send and Sync hold for the drop target's state alone.
        <OnThread<Rc<()>> as AmbiguousIfSend<_>>::check();
    }

    #[test]
    fn a_drag_of_files_reaches_the_handler_with_its_paths() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = ["a.txt", "b.txt"]
            .iter()
            .map(|n| dir.path().join(n))
            .collect();
        for file in &files {
            std::fs::write(file, "x").unwrap();
        }
        let data = data_object(&files).unwrap();
        // Compare the files, not their spellings: the shell gives back the long form of a
        // path reached by its short 8.3 name (CI's temp folder is `C:\Users\RUNNER~1\…`).
        let canonical = |paths: &[PathBuf]| -> Vec<PathBuf> {
            paths
                .iter()
                .map(|p| std::fs::canonicalize(p).unwrap())
                .collect()
        };
        assert_eq!(canonical(&paths_in(&data)), canonical(&files));
        let recorder = Rc::new(Recorder::default());
        let handler: Rc<dyn DropHandler> = recorder.clone();
        let target: IDropTarget = Target::new(HWND::default(), Rc::downgrade(&handler)).into();
        let at = POINTL { x: 10, y: 20 };
        let mut effect = DROPEFFECT(Effects::ALL.0);
        // SAFETY: calls the target as OLE would, with live arguments.
        unsafe {
            target
                .DragEnter(&data, MODIFIERKEYS_FLAGS(0x8), at, &raw mut effect)
                .unwrap();
            assert_eq!(effect.0, DropEffect::Copy.bits());
            effect = DROPEFFECT(Effects::ALL.0);
            target
                .DragOver(MODIFIERKEYS_FLAGS(0), at, &raw mut effect)
                .unwrap();
            effect = DROPEFFECT(Effects::ALL.0);
            target
                .Drop(&data, MODIFIERKEYS_FLAGS(0), at, &raw mut effect)
                .unwrap();
        }
        assert_eq!(effect.0, DropEffect::Copy.bits());
        assert_eq!(
            *recorder.seen.borrow(),
            ["enter 2 ctrl=true allowed=7", "over", "drop a.txt,b.txt"]
        );
    }
}
