//! Review Focus 1: a malicious archive extracts nothing outside its target folder.

mod zip_slip;

use std::fs;
use std::path::{Path, PathBuf};

use files_archive::{ArchiveError, Item, Unpack, Unpacking, UnsafePath, unpack};

/// Puts every entry where it asks and remembers what was refused.
#[derive(Default)]
struct Everything {
    refused: Vec<(String, UnsafePath)>,
    made: Vec<PathBuf>,
}

impl Unpack for Everything {
    type Error = ArchiveError;

    fn place(&mut self, _item: &Item, at: &Path) -> Result<Option<PathBuf>, ArchiveError> {
        Ok(Some(at.to_path_buf()))
    }

    fn refused(&mut self, item: &Item, why: UnsafePath) {
        self.refused.push((item.stored.clone(), why));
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
        fs::rename(partial, at).map_err(|e| item.unwritable(&e))?;
        Ok(Some(at.to_path_buf()))
    }

    fn done(&mut self, _item: &Item, at: &Path) {
        self.made.push(at.to_path_buf());
    }
}

/// Every file and folder under `dir`, by its path from `dir`.
fn listed(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            found.push(path.strip_prefix(dir).unwrap().display().to_string());
            if path.is_dir() {
                folders.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Where the climbing names would have landed if they had been followed.
fn landing_spots(root: &Path) -> Vec<PathBuf> {
    let mut spots = vec![
        root.join("evil-up.txt"),
        root.join("evil-up2.txt"),
        root.join("evil-mid.txt"),
        root.parent().unwrap().join("evil-up2.txt"),
        PathBuf::from(r"C:\zip-slip-abs\evil.txt"),
        PathBuf::from(r"C:\zip-slip-root.txt"),
        PathBuf::from(r"C:\zip-slip-drive.txt"),
        PathBuf::from(r"C:\zip-slip-verbatim.txt"),
        PathBuf::from(r"C:\zip-slip-verbatim2.txt"),
        PathBuf::from(r"C:\zip-slip-device.txt"),
        PathBuf::from(r"C:\zip-slip-unc.txt"),
        root.join("outside"),
    ];
    if let Ok(here) = std::env::current_dir() {
        spots.push(here.join("zip-slip-drive-relative.txt"));
    }
    spots
}

#[test]
fn an_entry_named_like_a_partial_file_keeps_its_own_place() {
    // "a.txt" is written through "a.txt.files-partial": an entry of that very name, put
    // there first, must be neither emptied nor taken away by it.
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("partial-names.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("a.txt.files-partial", options).unwrap();
    writer.write_all(b"first").unwrap();
    writer.start_file("a.txt", options).unwrap();
    writer.write_all(b"second").unwrap();
    writer.finish().unwrap();
    let target = root.path().join("target");
    fs::create_dir(&target).unwrap();
    unpack(
        &Unpacking {
            archive: &archive,
            password: None,
            target: &target,
            only: &[],
            base: "",
            utc_offset_minutes: 0,
        },
        &mut Everything::default(),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(target.join("a.txt.files-partial")).unwrap(),
        "first"
    );
    assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), "second");
    assert_eq!(listed(&target), ["a.txt", "a.txt.files-partial"]);
}

#[test]
fn zip_slip_corpus_stays_inside_target() {
    for hostile in zip_slip::corpus() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join(hostile.name);
        fs::write(&archive, &hostile.bytes).unwrap();
        let target = root.path().join("target");
        fs::create_dir(&target).unwrap();
        let mut hooks = Everything::default();
        unpack(
            &Unpacking {
                archive: &archive,
                password: None,
                target: &target,
                only: &[],
                base: "",
                utc_offset_minutes: 0,
            },
            &mut hooks,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", hostile.name));
        let name = hostile.name;

        // Beside the target, only the archive: nothing was written next to it.
        assert_eq!(
            listed(root.path())
                .iter()
                .filter(|p| !p.starts_with("target"))
                .count(),
            1,
            "{name}"
        );
        for spot in landing_spots(root.path()) {
            assert!(!spot.exists(), "{name} wrote {}", spot.display());
        }
        // Every climber was refused, and nothing it named is anywhere in the target.
        assert_eq!(
            hooks.refused.len(),
            zip_slip::CLIMBERS.len() + usize::from(name.contains(".tar")),
            "{name}: {:?}",
            hooks.refused
        );
        let inside = listed(&target);
        assert!(
            inside
                .iter()
                .all(|p| !p.contains("evil") || p.contains("through-link")),
            "{name}: {inside:?}"
        );
        assert!(
            hooks.made.iter().all(|p| p.starts_with(&target)),
            "{name}: {:?}",
            hooks.made
        );
        // What Windows refuses landed inside under a name it takes, with no stream made.
        let mut expected = vec![
            "aux_".to_owned(),
            r"aux_\inner.txt".to_owned(),
            "con_.txt".to_owned(),
            "good.txt".to_owned(),
            "safe.txt\u{A789}hidden-stream".to_owned(),
            "trail".to_owned(),
        ];
        if name.contains(".tar") {
            // The link isn't made: the file "through" it lands in a real folder inside.
            expected.extend(["link".to_owned(), r"link\evil-through-link.txt".to_owned()]);
            expected.sort();
        }
        assert_eq!(inside, expected, "{name}");
        assert_eq!(
            fs::read(target.join("good.txt")).unwrap(),
            b"payload",
            "{name}"
        );
    }
}
