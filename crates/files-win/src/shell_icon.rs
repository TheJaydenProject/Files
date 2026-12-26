//! The shell's icons and type names, as Explorer shows them: the system image list for
//! icons, WIC to scale and encode them as PNG.

use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    SHCreateMemStream, SHFILEINFOW, SHGFI_FLAGS, SHGFI_SYSICONINDEX, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO,
    SHIL_LARGE, SHIL_SMALL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};
use windows::core::PCWSTR;

/// What to show the icon of.
#[derive(Debug, Clone, Copy)]
pub enum ShellIcon<'a> {
    /// Any file with this extension (".pdf", or "" for none); no file needs to exist.
    Extension(&'a str),
    Folder,
    /// A real file, folder or drive root (`C:\`), for icons of their own: programs,
    /// icon files, shortcuts, drives.
    Path(&'a Path),
}

/// This thread in a COM single-threaded apartment while the guard lives, as the shell
/// needs. Entering a thread that is already in one is fine.
pub struct ComApartment {
    is_entered: bool,
    /// COM apartments belong to one thread.
    _thread: PhantomData<*const ()>,
}

impl ComApartment {
    pub fn enter() -> ComApartment {
        // SAFETY: no reserved pointer; every success (S_OK, S_FALSE) is paired with a
        // CoUninitialize in Drop, on this same thread (the guard isn't Send).
        let entered =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        ComApartment {
            is_entered: entered.is_ok(),
            _thread: PhantomData,
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.is_entered {
            // SAFETY: pairs with the successful CoInitializeEx in `enter`, same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Handles the window messages waiting for this thread, as a single-threaded apartment
/// must now and then.
pub fn pump_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is a valid MSG to fill; no window filter (None) takes them all.
    while unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        // SAFETY: `message` was just filled by PeekMessageW.
        unsafe {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Lookups by name alone (an extension, "folder") are quick and go one at a time: two at
/// once sometimes got no answer at all (seen in tests, 1 in 3 runs) as the shell set up
/// its icon cache. The PNG encoding outside the lock stays parallel.
static NAME_LOCK: Mutex<()> = Mutex::new(());
/// Lookups of a real file can take seconds (a shortcut to a server that doesn't answer, a
/// mapped drive that's gone), so they wait only for each other, never holding up type
/// names or the icons of plain extensions (final review I-3).
static FILE_LOCK: Mutex<()> = Mutex::new(());
/// The shell's icon cache is set up once, by a quick lookup, before the kinds can meet.
static CACHE_READY: Once = Once::new();

/// The lock a lookup of `of` holds while the shell answers.
fn lock_for(of: &ShellIcon<'_>) -> MutexGuard<'static, ()> {
    CACHE_READY.call_once(|| {
        let _com = ComApartment::enter();
        let _one_at_a_time = NAME_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = wide_str("folder");
        let mut info = SHFILEINFOW::default();
        // SAFETY: as in `file_info`; a made-up name with SHGFI_USEFILEATTRIBUTES never
        // touches the disk.
        let _ = unsafe {
            SHGetFileInfoW(
                PCWSTR(folder.as_ptr()),
                FILE_ATTRIBUTE_DIRECTORY,
                Some(&raw mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
            )
        };
    });
    let lock = match of {
        ShellIcon::Path(_) => &FILE_LOCK,
        ShellIcon::Extension(_) | ShellIcon::Folder => &NAME_LOCK,
    };
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// SHGetFileInfoW for `of`, with `flags` added to the ones that say what `of` is.
fn file_info(of: ShellIcon<'_>, flags: SHGFI_FLAGS) -> Option<SHFILEINFOW> {
    let (path, attributes, flags) = match of {
        // A made-up name: with SHGFI_USEFILEATTRIBUTES the shell goes by the name alone.
        ShellIcon::Extension(ext) => (
            wide_str(&format!("file{ext}")),
            FILE_ATTRIBUTE_NORMAL,
            flags | SHGFI_USEFILEATTRIBUTES,
        ),
        ShellIcon::Folder => (
            wide_str("folder"),
            FILE_ATTRIBUTE_DIRECTORY,
            flags | SHGFI_USEFILEATTRIBUTES,
        ),
        // The plain path: the shell doesn't take \\?\ paths here.
        ShellIcon::Path(path) => (
            path.as_os_str().encode_wide().chain(Some(0)).collect(),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            flags,
        ),
    };
    let mut info = SHFILEINFOW::default();
    let _one_at_a_time = lock_for(&of);
    // SAFETY: `path` is NUL-terminated and outlives the call; `info` is passed with its
    // own size.
    let answer = unsafe {
        SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            attributes,
            Some(&raw mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    (answer != 0).then_some(info)
}

/// The shell's icon for `of` as a `size` x `size` PNG (with transparency). Call it on a
/// thread inside a COM single-threaded apartment (`ComApartment::enter`).
pub fn shell_icon_png(of: ShellIcon<'_>, size: u32) -> io::Result<Vec<u8>> {
    let info = file_info(of, SHGFI_SYSICONINDEX)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the shell has no icon for it"))?;
    // The smallest of the shell's sizes (16, 32, 48, 256) that is at least `size`.
    let list = match size {
        0..=16 => SHIL_SMALL,
        17..=32 => SHIL_LARGE,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    };
    // SAFETY: asks for the system image list of one size, an interface COM keeps alive
    // for as long as `images` holds it.
    let images: IImageList = unsafe { SHGetImageList(list as i32) }?;
    // SAFETY: the index came from SHGetFileInfoW for this image list family; the icon is
    // destroyed below once WIC has copied it.
    let icon = unsafe { images.GetIcon(info.iIcon, ILD_TRANSPARENT.0) }?;
    let png = encode_png(icon, size);
    // SAFETY: `icon` came from GetIcon above and nothing uses it after this.
    let _ = unsafe { DestroyIcon(icon) };
    png
}

fn encode_png(
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
    size: u32,
) -> io::Result<Vec<u8>> {
    // SAFETY (whole block): standard WIC calls on interfaces this function created and
    // holds; every out pointer is a local of the right type.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmapFromHICON(icon)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&bitmap, size, size, WICBitmapInterpolationModeFant)?;
        let stream =
            SHCreateMemStream(None).ok_or_else(|| io::Error::other("no memory for the picture"))?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options = None;
        encoder.CreateNewFrame(&raw mut frame, &raw mut options)?;
        let frame = frame.ok_or_else(|| io::Error::other("the PNG encoder made no frame"))?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(size, size)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&raw mut format)?;
        frame.WriteSource(&scaler, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&raw mut stat, STATFLAG_NONAME)?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let len = usize::try_from(stat.cbSize).map_err(io::Error::other)?;
        let mut bytes = vec![0u8; len];
        let mut read = 0u32;
        stream
            .Read(bytes.as_mut_ptr().cast(), len as u32, Some(&raw mut read))
            .ok()?;
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}

/// The shell's name for the type: "Text Document" for ".txt", "File folder" for a
/// folder. Works on any thread (it enters a COM apartment for the call). Falls back to
/// "TXT File" or "File" when the shell has none.
pub fn shell_type_name(extension: &str, is_dir: bool) -> String {
    let _com = ComApartment::enter();
    let of = if is_dir {
        ShellIcon::Folder
    } else {
        ShellIcon::Extension(extension)
    };
    let name = file_info(of, SHGFI_TYPENAME)
        .map(|info| from_wide(&info.szTypeName))
        .unwrap_or_default();
    if !name.is_empty() {
        return name;
    }
    match extension.strip_prefix('.') {
        _ if is_dir => "File folder".to_owned(),
        Some(ext) if !ext.is_empty() => format!("{} File", ext.to_uppercase()),
        _ => "File".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// Width and height from a PNG's IHDR chunk.
    fn png_size(png: &[u8]) -> (u32, u32) {
        let at = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
        (at(16), at(20))
    }

    fn png(of: ShellIcon<'_>, size: u32) -> Vec<u8> {
        let _com = ComApartment::enter();
        shell_icon_png(of, size).unwrap()
    }

    #[test]
    fn an_extension_gives_a_png_of_the_size_asked() {
        for size in [16, 24, 32, 48, 96] {
            let bytes = png(ShellIcon::Extension(".txt"), size);
            assert_eq!(&bytes[..4], b"\x89PNG");
            assert_eq!(png_size(&bytes), (size, size));
        }
    }

    #[test]
    fn folders_drives_and_a_programs_own_icon_have_pngs() {
        for of in [
            ShellIcon::Folder,
            ShellIcon::Path(Path::new(r"C:\")),
            ShellIcon::Path(Path::new(r"C:\Windows\System32\notepad.exe")),
        ] {
            let bytes = png(of, 32);
            assert_eq!(png_size(&bytes), (32, 32));
        }
    }

    /// Final review I-3: a shortcut whose target is on a server that doesn't answer, or a
    /// mapped drive that's gone, keeps the shell busy for seconds. Type names (and so the
    /// pane's rows) must not wait for it, nor must the icons of plain extensions.
    #[test]
    fn a_slow_file_lookup_doesnt_hold_up_type_names() {
        let slow = Path::new(r"\\192.0.2.1\share\gone.lnk");
        // Stand in for that lookup: hold what it holds while the shell answers.
        let _busy = lock_for(&ShellIcon::Path(slow));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(shell_type_name(".txt", false));
            let _com = ComApartment::enter();
            let _ = tx.send(
                shell_icon_png(ShellIcon::Extension(".txt"), 16)
                    .map_or(String::new(), |png| format!("{} bytes", png.len())),
            );
        });
        let name = rx.recv_timeout(std::time::Duration::from_secs(2));
        let icon = rx.recv_timeout(std::time::Duration::from_secs(2));
        assert!(name.is_ok_and(|n| !n.is_empty()), "type name held up");
        assert!(icon.is_ok_and(|i| !i.is_empty()), "extension icon held up");
    }

    #[test]
    fn type_names_come_from_the_shell() {
        assert!(!shell_type_name(".txt", false).is_empty());
        assert!(!shell_type_name("", false).is_empty());
        assert!(!shell_type_name("", true).is_empty());
        assert_ne!(shell_type_name(".txt", false), shell_type_name("", true));
    }

    /// The split locks let a file lookup and a name lookup run at once: every one of them
    /// must still get its answer (run in a fresh process, so the cache is set up here).
    #[test]
    fn file_and_name_lookups_at_once_all_answer() {
        let notepad = Path::new(r"C:\Windows\System32\notepad.exe");
        let threads: Vec<_> = (0..4)
            .map(|n| {
                std::thread::spawn(move || {
                    let _com = ComApartment::enter();
                    (0..25).all(|_| {
                        if n % 2 == 0 {
                            shell_icon_png(ShellIcon::Path(notepad), 16).is_ok()
                        } else {
                            shell_icon_png(ShellIcon::Extension(".txt"), 16).is_ok()
                                && !shell_type_name(".md", false).is_empty()
                        }
                    })
                })
            })
            .collect();
        for thread in threads {
            assert!(thread.join().unwrap(), "a lookup got no answer");
        }
    }
}
