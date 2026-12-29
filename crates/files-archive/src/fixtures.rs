//! Archives the tests make for themselves, in every format, from one small tree; nothing
//! is downloaded.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

/// The tree every fixture holds. Zips name "docs/" but not "docs/deep/", which the index
/// adds itself.
pub(crate) const FILES: &[(&str, &[u8])] = &[
    ("readme.txt", b"hello archive"),
    ("docs/guide.md", b"# Guide\n"),
    ("docs/deep/data.bin", &[0, 1, 2, 3, 4]),
];

/// 1 June 2026, 10:30:00, as a zip stores it (local time, no zone).
pub(crate) fn zip_time() -> zip::DateTime {
    zip::DateTime::from_date_and_time(2026, 6, 1, 10, 30, 0).unwrap()
}

/// A zip of `FILES`; with a password, each file is WinZip AES-256 encrypted.
pub(crate) fn zip_bytes(password: Option<&str>) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let plain = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip_time());
    writer.add_directory("docs/", plain).unwrap();
    for (name, data) in FILES {
        match password {
            Some(password) => writer
                .start_file(
                    *name,
                    plain.with_aes_encryption(zip::AesMode::Aes256, password),
                )
                .unwrap(),
            None => writer.start_file(*name, plain).unwrap(),
        }
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A zip of `count` tiny files, for the entry limit.
pub(crate) fn zip_of(count: usize) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..count {
        writer.start_file(format!("f{i}.txt"), options).unwrap();
        writer.write_all(b"x").unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A 7z of `FILES` (LZMA2); with a password, AES-256 over the contents, and over the
/// list of names too when `hide_names`.
pub(crate) fn sevenz_bytes(password: Option<&str>, hide_names: bool) -> Vec<u8> {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    if let Some(password) = password {
        writer.set_content_methods(vec![
            sevenz_rust2::encoder_options::AesEncoderOptions::new(password.into()).into(),
            sevenz_rust2::EncoderMethod::LZMA2.into(),
        ]);
        writer.set_encrypt_header(hide_names);
    }
    writer
        .push_archive_entry::<&[u8]>(sevenz_rust2::ArchiveEntry::new_directory("docs"), None)
        .unwrap();
    for (name, data) in FILES {
        let mut entry = sevenz_rust2::ArchiveEntry::new_file(name);
        entry.has_last_modified_date = true;
        // 1 June 2026, 10:30:00 UTC, in FILETIME ticks.
        entry.last_modified_date = sevenz_rust2::NtTime::from(utc_ticks());
        writer.push_archive_entry(entry, Some(*data)).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// 1 June 2026, 10:30:00 UTC, as FILETIME ticks (100 ns since 1601).
pub(crate) fn utc_ticks() -> u64 {
    // Unix seconds 1780309800, plus the 1601-to-1970 gap.
    (1_780_309_800 + 11_644_473_600) * 10_000_000
}

/// A tar of `FILES`, with the folders named.
pub(crate) fn tar_bytes() -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut folder = tar::Header::new_ustar();
    folder.set_entry_type(tar::EntryType::Directory);
    folder.set_mode(0o755);
    folder.set_size(0);
    folder.set_mtime(1_780_309_800);
    folder.set_cksum();
    builder
        .append_data(&mut folder, "docs/", std::io::empty())
        .unwrap();
    for (name, data) in FILES {
        let mut header = tar::Header::new_ustar();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(1_780_309_800);
        header.set_cksum();
        builder.append_data(&mut header, name, *data).unwrap();
    }
    builder.into_inner().unwrap()
}

pub(crate) fn gz(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

pub(crate) fn xz(data: &[u8]) -> Vec<u8> {
    let mut writer =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    writer.write_all(data).unwrap();
    writer.finish().unwrap()
}

pub(crate) fn zst(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

pub(crate) fn bz2(data: &[u8]) -> Vec<u8> {
    let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Writes `bytes` to `dir\name`.
pub(crate) fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}
