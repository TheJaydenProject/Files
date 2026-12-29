//! Compressing to zip or 7z, then extracting, gives back the very tree that went in.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use files_archive::{
    ArchiveError, Item, NewArchive, Pack, Unpack, Unpacking, UnsafePath, pack, plan_pack, unpack,
};

#[derive(Default)]
struct Packed {
    bytes: u64,
    added: Vec<String>,
}

impl Pack for Packed {
    type Error = ArchiveError;
    fn adding(&mut self, label: &str) -> Result<(), ArchiveError> {
        self.added.push(label.to_owned());
        Ok(())
    }
    fn wrote(&mut self, bytes: u64) -> Result<(), ArchiveError> {
        self.bytes += bytes;
        Ok(())
    }
}

struct Taker;

impl Unpack for Taker {
    type Error = ArchiveError;
    fn place(&mut self, _item: &Item, at: &Path) -> Result<Option<PathBuf>, ArchiveError> {
        Ok(Some(at.to_path_buf()))
    }
    fn refused(&mut self, item: &Item, why: UnsafePath) {
        panic!("{} was refused: {why}", item.stored);
    }
    fn wrote(&mut self, _bytes: u64) -> Result<(), ArchiveError> {
        Ok(())
    }
    fn put(
        &mut self,
        item: &Item,
        partial: &Path,
        at: &Path,
    ) -> Result<Option<PathBuf>, ArchiveError> {
        std::fs::rename(partial, at).map_err(|e| item.unwritable(&e))?;
        Ok(Some(at.to_path_buf()))
    }
    fn done(&mut self, _item: &Item, _at: &Path) {}
}

/// Everything under `dir` by its path from it: folders end in `\`, files carry bytes.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(dir).unwrap().display().to_string();
            if path.is_dir() {
                found.push((format!("{rel}\\"), Vec::new()));
                folders.push(path);
            } else {
                found.push((rel, fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

fn modified_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn round_trip_zip_and_7z() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    let photos = src.join("photos");
    fs::create_dir_all(photos.join("2024")).unwrap();
    fs::create_dir_all(photos.join("empty")).unwrap();
    fs::write(photos.join("a.jpg"), vec![b'A'; 3000]).unwrap();
    fs::write(photos.join("2024").join("b.jpg"), b"bee").unwrap();
    fs::write(
        photos.join("\u{00FC}n\u{00EF}c\u{00F6}d\u{00E9} \u{2713}.txt"),
        b"unicode",
    )
    .unwrap();
    fs::write(src.join("notes.txt"), b"notes").unwrap();
    // Past one read's worth, so the data crosses chunks.
    let big: Vec<u8> = (0..(1 << 20) + 17).map(|i: u32| (i % 251) as u8).collect();
    fs::write(src.join("big.bin"), &big).unwrap();
    let sources = [photos.clone(), src.join("notes.txt"), src.join("big.bin")];
    let total_bytes = 3000 + 3 + 7 + 5 + big.len() as u64;

    let planned = plan_pack(&sources).unwrap();
    assert_eq!(planned.links_left_out, 0);
    for kind in [NewArchive::Zip, NewArchive::SevenZ] {
        let out = d.path().join(format!("pack{}", kind.extension()));
        let mut packed = Packed::default();
        pack(&planned.entries, &out, kind, 0, &mut packed).unwrap();
        assert_eq!(packed.bytes, total_bytes, "{kind:?}");
        assert_eq!(
            packed.added.first().map(String::as_str),
            Some("photos"),
            "{kind:?}"
        );
        assert!(
            packed.added.contains(&r"photos\2024\b.jpg".to_owned()),
            "{kind:?}"
        );

        let back = d.path().join(format!("back{}", kind.extension()));
        unpack(
            &Unpacking {
                archive: &out,
                password: None,
                target: &back,
                only: &[],
                base: "",
                utc_offset_minutes: 0,
            },
            &mut Taker,
        )
        .unwrap();
        let mut expected = tree(&src);
        // Everything under src went in but these three were chosen: all of it.
        expected.retain(|(p, _)| !p.is_empty());
        assert_eq!(tree(&back), expected, "{kind:?}");
        // Times come back too, to the two seconds a zip keeps.
        let (was, now) = (
            modified_secs(&src.join("notes.txt")),
            modified_secs(&back.join("notes.txt")),
        );
        assert!(was.abs_diff(now) <= 2, "{kind:?}: {was} became {now}");
    }
}
