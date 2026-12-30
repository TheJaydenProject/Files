//! Where Windows looks for the libraries Files loads by bare name (final review B-1).

use std::io;

use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, SetDefaultDllDirectories, SetDllDirectoryW,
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

#[cfg(test)]
mod tests {
    use std::iter::once;
    use std::path::PathBuf;

    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::LoadLibraryW;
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
}
