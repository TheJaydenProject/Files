//! Sort keys that order names the way Explorer does (DESIGN D-14): case-insensitive,
//! with digit runs compared as numbers, in the user's locale.

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::{
    LCMAP_SORTKEY, LCMapStringEx, LINGUISTIC_IGNORECASE, SORT_DIGITSASNUMBERS,
};
use windows::core::PCWSTR;

/// Comparing two keys byte by byte gives Explorer's order for the two names. An empty
/// name gets an empty key.
pub fn sort_key(name: &[u16]) -> Vec<u8> {
    if name.is_empty() {
        return Vec::new();
    }
    let flags = LCMAP_SORTKEY | LINGUISTIC_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0;
    // A null locale name means the user's default locale (LOCALE_NAME_USER_DEFAULT).
    // SAFETY: `name` is a valid slice; with no destination this only measures, and
    // returns the key's length in bytes.
    let bytes = unsafe { LCMapStringEx(PCWSTR::null(), flags, name, None, None, None, LPARAM(0)) };
    let Ok(len) = usize::try_from(bytes) else {
        return Vec::new();
    };
    // With LCMAP_SORTKEY the destination length counts bytes, though the API types it as
    // UTF-16: `len` u16s hold twice what Windows will write.
    let mut out = vec![0u16; len];
    // SAFETY: `out` is writable for `len` elements, more than the `len` bytes written.
    let written = unsafe {
        LCMapStringEx(
            PCWSTR::null(),
            flags,
            name,
            Some(&mut out),
            None,
            None,
            LPARAM(0),
        )
    };
    let written = usize::try_from(written).unwrap_or(0).min(len);
    out.iter()
        .flat_map(|u| u.to_le_bytes())
        .take(written)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn natural_case_insensitive_order() {
        let mut v: Vec<&str> = vec!["file10.txt", "file2.txt", "File1.txt", "b.txt", "A.txt"];
        v.sort_by_key(|n| sort_key(&w(n)));
        assert_eq!(
            v,
            ["A.txt", "b.txt", "File1.txt", "file2.txt", "file10.txt"]
        );
    }

    #[test]
    fn same_name_same_key() {
        assert_eq!(sort_key(&w("Readme")), sort_key(&w("Readme")));
    }
}
