//! A zip kept open, to read one file after another (a book's chapters, pictures and
//! fonts) without opening it and reading its directory again for each.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::Path;

use crate::ArchiveError;
use crate::index::{normalize, zip_error};

/// An open zip, and where each file is in it.
pub struct OpenZip {
    archive: zip::ZipArchive<BufReader<File>>,
    /// Each file's place, by its path inside (parts joined by `\`, as an index names it).
    places: HashMap<String, usize>,
}

impl OpenZip {
    /// Opens the zip at `path` and reads its directory once.
    pub fn open(path: &Path) -> Result<OpenZip, ArchiveError> {
        let mut archive =
            zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
        let mut places = HashMap::with_capacity(archive.len());
        for i in 0..archive.len() {
            let file = archive.by_index_raw(i).map_err(zip_error)?;
            if !file.is_dir() {
                places
                    .entry(normalize(&file.name().map_err(zip_error)?))
                    .or_insert(i);
            }
        }
        Ok(OpenZip { archive, places })
    }

    /// Writes the file `inner` (a path inside) to `out`; the bytes written.
    pub fn extract(&mut self, inner: &str, out: &mut dyn Write) -> Result<u64, ArchiveError> {
        let at = *self.places.get(inner).ok_or(ArchiveError::NotFound)?;
        let mut file = self.archive.by_index(at).map_err(zip_error)?;
        std::io::copy(&mut file, out).map_err(|e| ArchiveError::Corrupt(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_open_zip_reads_file_after_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("book.epub");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        for (inner, data) in [
            ("OEBPS/one.xhtml", b"<p>One</p>".as_slice()),
            ("OEBPS\\two.xhtml", b"<p>Two</p>".as_slice()),
        ] {
            writer
                .start_file(inner, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        let mut zip = OpenZip::open(&path).unwrap();
        for (inner, data) in [
            (r"OEBPS\one.xhtml", b"<p>One</p>".as_slice()),
            (r"OEBPS\two.xhtml", b"<p>Two</p>".as_slice()),
            (r"OEBPS\one.xhtml", b"<p>One</p>".as_slice()),
        ] {
            let mut out = Vec::new();
            assert_eq!(zip.extract(inner, &mut out).unwrap(), data.len() as u64);
            assert_eq!(out, data, "{inner}");
        }
        assert!(matches!(
            zip.extract(r"OEBPS\three.xhtml", &mut Vec::new()),
            Err(ArchiveError::NotFound)
        ));
    }
}
