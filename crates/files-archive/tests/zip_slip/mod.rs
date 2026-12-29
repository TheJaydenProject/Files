//! The zip-slip corpus: archives whose entry names try to leave the folder they're
//! extracted to, made here in every format Files writes or reads; nothing is downloaded.

use std::io::{Cursor, Write};

/// One hostile archive: its file name and bytes.
pub struct Hostile {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// Names that climb out, start at a root or a drive, name a device path or a stream.
pub const CLIMBERS: &[&str] = &[
    "../evil-up.txt",
    r"..\..\evil-up2.txt",
    "a/../../evil-mid.txt",
    "/zip-slip-abs/evil.txt",
    r"\zip-slip-root.txt",
    r"C:\zip-slip-drive.txt",
    "C:zip-slip-drive-relative.txt",
    r"\\?\C:\zip-slip-verbatim.txt",
    "//?/C:/zip-slip-verbatim2.txt",
    r"\\.\C:\zip-slip-device.txt",
    r"\\localhost\C$\zip-slip-unc.txt",
];

/// Names Windows refuses, which land inside under a name it takes.
pub const MAPPED: &[&str] = &[
    "safe.txt:hidden-stream",
    "con.txt",
    "aux/inner.txt",
    "trail. ",
];

fn every_name() -> Vec<&'static str> {
    let mut names = vec!["good.txt"];
    names.extend_from_slice(CLIMBERS);
    names.extend_from_slice(MAPPED);
    names
}

fn zip_of(names: &[&str]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for name in names {
        writer.start_file(*name, options).unwrap();
        writer.write_all(b"payload").unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A GNU tar header (as GNU tar writes them) whose name is written as given: tar's own
/// builder refuses `..`.
fn raw_header(name: &str, kind: tar::EntryType, size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    let bytes = name.as_bytes();
    header.as_old_mut().name[..bytes.len()].copy_from_slice(bytes);
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(0o644);
    header.set_mtime(1_780_309_800);
    header
}

fn tar_of(names: &[&str]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for name in names {
        let mut header = raw_header(name, tar::EntryType::Regular, 7);
        header.set_cksum();
        builder.append(&header, &b"payload"[..]).unwrap();
    }
    // A link that points out, then a file written "through" it.
    let mut link = raw_header("link", tar::EntryType::Symlink, 0);
    link.set_link_name("../../outside").unwrap();
    link.set_cksum();
    builder.append(&link, std::io::empty()).unwrap();
    let mut through = raw_header("link/evil-through-link.txt", tar::EntryType::Regular, 7);
    through.set_cksum();
    builder.append(&through, &b"payload"[..]).unwrap();
    builder.into_inner().unwrap()
}

fn sevenz_of(names: &[&str]) -> Vec<u8> {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    for name in names {
        writer
            .push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file(name),
                Some(&b"payload"[..]),
            )
            .unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn gz(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Every hostile archive, each holding every hostile name beside a good one.
pub fn corpus() -> Vec<Hostile> {
    let names = every_name();
    let tar = tar_of(&names);
    vec![
        Hostile {
            name: "hostile.zip",
            bytes: zip_of(&names),
        },
        Hostile {
            name: "hostile.7z",
            bytes: sevenz_of(&names),
        },
        Hostile {
            name: "hostile.tar.gz",
            bytes: gz(&tar),
        },
        Hostile {
            name: "hostile.tar",
            bytes: tar,
        },
    ]
}
