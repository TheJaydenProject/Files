//! Where Windows looks for the libraries Files loads by bare name (final review B-1).

use std::io;

use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    SetDefaultDllDirectories, SetDllDirectoryW,
};
use windows_core::w;

/// Keeps the libraries Files loads by bare name (portable-pty's conpty.dll among them)
/// to Files' own folder and Windows' folders: the folder Files was started in and the
/// PATH are no longer searched, so a library planted there never loads. Call it first
/// thing in main, before anything loads a library.
pub fn restrict_dll_search() -> io::Result<()> {
    // SAFETY: plain flags; only the loads this process makes from now on are affected.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) }?;
    // SAFETY: a static NUL-terminated empty string. It takes the working folder out of
    // the older search orders too (LoadLibraryEx with LOAD_WITH_ALTERED_SEARCH_PATH, as
    // COM uses for the libraries it loads).
    unsafe { SetDllDirectoryW(w!("")) }?;
    Ok(())
}

/// Loads Windows.Data.Pdf (the PDF thumbnails' renderer) now and keeps it loaded. As the
/// process ends it releases a Direct3D device it keeps; when the graphics driver was loaded
/// before it, that release meets a driver ExitProcess has already half stopped, and dxgi
/// raises exception 0x87A (DXGI_ERROR_INVALID_CALL): the exit crashes, after a recording, a
/// trim or a GIF made a device before a PDF thumbnail drew. Loaded first, it ends after the
/// driver, as when a thumbnail loads it before anything else, and the exit is clean. Call it
/// before anything can load the graphics driver: first thing in main, and before a Direct3D
/// device or Media Foundation starts. Later calls do nothing.
pub fn load_pdf_renderer_first() {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        // SAFETY: a static NUL-terminated name, looked for in System32 only. The module is
        // kept loaded on purpose, so its handle is never freed.
        let _ = unsafe {
            LoadLibraryExW(
                w!("Windows.Data.Pdf.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
    });
}

#[cfg(test)]
mod tests {
    use std::iter::once;
    use std::path::PathBuf;

    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    use windows_core::PCWSTR;

    use super::*;

    /// A copy of a harmless Windows library, under a name no other library has.
    const PLANTED: &str = "files-planted-probe.dll";
    /// Tells the probe below where the planted library is.
    const FOLDER: &str = "FILES_DLL_PROBE_FOLDER";

    /// Loads `name` as portable-pty loads conpty.dll, by bare name, then lets it go.
    fn loads(name: &str) -> io::Result<()> {
        let wide: Vec<u16> = name.encode_utf16().chain(once(0)).collect();
        // SAFETY: a NUL-terminated name that lives through the call.
        let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }?;
        // SAFETY: the module was loaded just above and is let go once, here.
        unsafe { FreeLibrary(module) }?;
        Ok(())
    }

    /// Run by the test below in a process of its own, as the working folder is the
    /// whole process's.
    #[test]
    #[ignore = "a_library_in_the_working_folder_is_not_loaded runs it in a process of its own"]
    fn planted_library_probe() {
        let Some(folder) = std::env::var_os(FOLDER) else {
            return;
        };
        std::env::set_current_dir(&folder).unwrap();
        loads(PLANTED).expect("before: Windows finds the library in the working folder");
        restrict_dll_search().unwrap();
        let refused = loads(PLANTED).expect_err("after: the working folder isn't searched");
        // ERROR_MOD_NOT_FOUND: not found anywhere Windows still looks.
        assert_eq!(refused.raw_os_error(), Some(126), "{refused}");
    }

    #[test]
    fn a_library_in_the_working_folder_is_not_loaded() {
        let place = tempfile::tempdir().unwrap();
        let windows = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        std::fs::copy(
            windows.join(r"System32\version.dll"),
            place.path().join(PLANTED),
        )
        .unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "dll::tests::planted_library_probe",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(FOLDER, place.path())
            .output()
            .unwrap();
        let said = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{said}");
        // The probe ran (a filter that matched nothing would pass too).
        assert!(said.contains("1 passed"), "{said}");
    }

    /// Tells the probe below what to start: "direct3d" or "media".
    const STARTS: &str = "FILES_PDF_FIRST_PROBE";

    /// Run by the test below in a process of its own, where nothing has loaded the PDF
    /// renderer yet.
    #[test]
    #[ignore = "the_pdf_renderer_is_loaded_before_the_graphics_driver_can_be runs it in a process of its own"]
    fn pdf_first_probe() {
        let Some(starts) = std::env::var_os(STARTS) else {
            return;
        };
        // SAFETY: a static NUL-terminated name; the module is only looked up.
        let loaded = || unsafe { GetModuleHandleW(w!("Windows.Data.Pdf.dll")) }.is_ok();
        assert!(!loaded(), "before: nothing has loaded it");
        let _started: Box<dyn std::any::Any> = match starts.to_str() {
            Some("direct3d") => Box::new(crate::d3d::D3d::new().unwrap()),
            Some("media") => Box::new(crate::media::Started::new().unwrap()),
            other => panic!("nothing to start for {other:?}"),
        };
        assert!(loaded(), "after: {starts:?} loaded it first");
    }

    #[test]
    fn the_pdf_renderer_is_loaded_before_the_graphics_driver_can_be() {
        for starts in ["direct3d", "media"] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "dll::tests::pdf_first_probe",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                ])
                .env(STARTS, starts)
                .output()
                .unwrap();
            let said = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(out.status.success(), "{starts}: {said}");
            assert!(said.contains("1 passed"), "{starts}: {said}");
        }
    }
}
