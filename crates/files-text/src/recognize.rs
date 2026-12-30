//! Format recognition by a file's first bytes (DESIGN Part II "Text editor"): infer's
//! table, which holds every format Part II lists.

/// The format `head` starts like, by its usual extension (`gz`, `dcm`, `nes`, `ole`).
pub fn recognize(head: &[u8]) -> Option<&'static str> {
    match infer::get(head)?.extension() {
        // infer's msi is the bare OLE signature, which every OLE file has (an Outlook
        // message, Thumbs.db); Word, Excel and PowerPoint files it names before that.
        "msi" => Some("ole"),
        extension => Some(extension),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bytes` at `at` in `len` zero bytes.
    fn at(at: usize, bytes: &[u8], len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len.max(at + bytes.len())];
        out[at..at + bytes.len()].copy_from_slice(bytes);
        out
    }

    #[test]
    fn recognizes_each_listed_format() {
        let mut eot = vec![0u8; 64];
        eot[8..11].copy_from_slice(&[0x02, 0x00, 0x01]);
        eot[34..36].copy_from_slice(b"LP");
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("tar", at(257, b"ustar\x0000", 512)),
            ("gz", vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0xff]),
            ("bz2", b"BZh91AY&SY".to_vec()),
            ("bz3", b"BZ3v1\x00\x00\x10\x00".to_vec()),
            ("xz", vec![0xfd, b'7', b'z', b'X', b'Z', 0x00, 0x00, 0x04]),
            ("zst", vec![0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x00]),
            ("lz4", vec![0x04, 0x22, 0x4d, 0x18, 0x64, 0x40]),
            ("lz", b"LZIP\x01\x0c".to_vec()),
            ("ar", b"!<arch>\nlib.o/          ".to_vec()),
            ("cpio", b"070701000000000000000000".to_vec()),
            ("cab", b"MSCF\x00\x00\x00\x00".to_vec()),
            // An RPM's lead is 96 bytes; a PAR2 packet header 64.
            ("rpm", at(0, &[0xed, 0xab, 0xee, 0xdb, 0x03, 0x00], 104)),
            ("deb", b"!<arch>\ndebian-binary   ".to_vec()),
            ("par2", at(0, b"PAR2\x00PKT", 64)),
            ("swf", b"CWS\x0a\x00\x00\x00\x00".to_vec()),
            ("eot", eot),
            ("ps", b"%!PS-Adobe-3.0\n".to_vec()),
            ("sqlite", at(0, b"SQLite format 3\x00", 100)),
            ("dcm", at(128, b"DICM", 132)),
            ("nes", b"NES\x1a\x02\x01".to_vec()),
            ("crx", b"Cr24\x03\x00\x00\x00".to_vec()),
            (
                "ole",
                at(0, &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1], 512),
            ),
            ("sh", b"#!/bin/sh\necho hi\n".to_vec()),
            ("xml", b"<?xml version=\"1.0\"?><a/>".to_vec()),
            // And infer's own set.
            ("png", vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
            ("pdf", b"%PDF-1.7\n".to_vec()),
            ("zip", vec![0x50, 0x4b, 0x03, 0x04, 0x14, 0x00]),
        ];
        let wrong: Vec<String> = cases
            .iter()
            .filter(|(want, head)| recognize(head) != Some(*want))
            .map(|(want, head)| format!("{want}: {:?}", recognize(head)))
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!(recognize(b"plain words"), None);
        assert_eq!(recognize(b""), None);
    }
}
