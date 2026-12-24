use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

/// Whether Windows' app mode is light (Settings > Personalization > Colors). Light when
/// the value is missing, as on a fresh install.
pub fn apps_use_light_theme() -> bool {
    let mut data: u32 = 1;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: the key and value names are NUL-terminated wide literals; `data` and `size`
    // live until the call returns, and `size` is the byte size of `data`, which is what
    // RRF_RT_REG_DWORD writes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&raw mut size),
        )
    };
    status != ERROR_SUCCESS || data != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_same_app_mode_as_reg_exe() {
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output()
            .unwrap();
        // "    AppsUseLightTheme    REG_DWORD    0x0"; no such line means light.
        let text = String::from_utf8_lossy(&out.stdout);
        let expected = text
            .lines()
            .find(|l| l.contains("AppsUseLightTheme"))
            .and_then(|l| l.split_whitespace().last())
            .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
            .is_none_or(|v| v != 0);
        assert_eq!(apps_use_light_theme(), expected);
    }
}
