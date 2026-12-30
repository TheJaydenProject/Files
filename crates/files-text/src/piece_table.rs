//! The byte view's file (Part II "Text editor window": byte view with insert, fill and
//! save): edits kept as pieces over the file, so a gigabyte opens at once and only the
//! changed bytes live in memory.

use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::Path;

/// Why an edit was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditRefused {
    /// Inserting moves every byte after it: past `[editor] bytes_copy` it's refused.
    TooBigToInsert { limit_gib: u32 },
    /// Past the end of the file.
    OutOfRange,
}

/// Where a piece's bytes are: the file as opened, or the bytes added since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    File,
    Added,
}

#[derive(Debug, Clone, Copy)]
struct Piece {
    source: Source,
    start: u64,
    len: u64,
}

/// A file with edits over it, read through its pieces in order.
pub struct PieceTable {
    file: File,
    file_len: u64,
    added: Vec<u8>,
    pieces: Vec<Piece>,
    insert_limit: u64,
    changed: bool,
}

/// How much one read of the file takes while writing the result out.
const CHUNK: u64 = 1 << 20;

impl PieceTable {
    /// Opens `path`; inserting is refused once the file is bigger than `insert_limit`.
    pub fn open(path: &Path, insert_limit: u64) -> io::Result<PieceTable> {
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let pieces = if file_len == 0 {
            Vec::new()
        } else {
            vec![Piece {
                source: Source::File,
                start: 0,
                len: file_len,
            }]
        };
        Ok(PieceTable {
            file,
            file_len,
            added: Vec::new(),
            pieces,
            insert_limit,
            changed: false,
        })
    }

    pub fn len(&self) -> u64 {
        self.pieces.iter().map(|p| p.len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// Copies a piece's bytes from `from` (within it) into `out`.
    fn piece_bytes(&self, piece: &Piece, from: u64, out: &mut [u8]) -> io::Result<()> {
        match piece.source {
            Source::Added => {
                let start = usize::try_from(piece.start + from).unwrap_or(usize::MAX);
                out.copy_from_slice(&self.added[start..start + out.len()]);
            }
            Source::File => {
                let mut done = 0;
                while done < out.len() {
                    let n = self
                        .file
                        .seek_read(&mut out[done..], piece.start + from + done as u64)?;
                    if n == 0 {
                        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                    }
                    done += n;
                }
            }
        }
        Ok(())
    }

    /// Up to `len` bytes from `offset`.
    pub fn read(&self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let end = offset.saturating_add(len as u64).min(self.len());
        let mut out = vec![0u8; usize::try_from(end.saturating_sub(offset)).unwrap_or(0)];
        let mut at = 0u64;
        for piece in &self.pieces {
            let (piece_start, piece_end) = (at, at + piece.len);
            at = piece_end;
            if piece_end <= offset || piece_start >= end {
                continue;
            }
            let from = offset.max(piece_start);
            let to = end.min(piece_end);
            let into = usize::try_from(from - offset).unwrap_or(0);
            let count = usize::try_from(to - from).unwrap_or(0);
            self.piece_bytes(piece, from - piece_start, &mut out[into..into + count])?;
        }
        Ok(out)
    }

    /// Splits the pieces so one starts at `offset`; the index of that piece.
    fn split_at(&mut self, offset: u64) -> usize {
        let mut at = 0u64;
        for (i, piece) in self.pieces.iter().enumerate() {
            if at == offset {
                return i;
            }
            if offset < at + piece.len {
                let head = offset - at;
                let tail = Piece {
                    source: piece.source,
                    start: piece.start + head,
                    len: piece.len - head,
                };
                self.pieces[i].len = head;
                self.pieces.insert(i + 1, tail);
                return i + 1;
            }
            at += piece.len;
        }
        self.pieces.len()
    }

    fn add_piece(&mut self, at: usize, bytes: &[u8]) {
        let piece = Piece {
            source: Source::Added,
            start: self.added.len() as u64,
            len: bytes.len() as u64,
        };
        self.added.extend_from_slice(bytes);
        self.pieces.insert(at, piece);
        self.changed = true;
    }

    /// Writes `bytes` over the ones at `offset`; past the end it adds them.
    pub fn overwrite(&mut self, offset: u64, bytes: &[u8]) -> Result<(), EditRefused> {
        let len = self.len();
        if offset > len {
            return Err(EditRefused::OutOfRange);
        }
        let end = (offset + bytes.len() as u64).min(len);
        let first = self.split_at(offset);
        let last = self.split_at(end);
        self.pieces.drain(first..last);
        self.add_piece(first, bytes);
        Ok(())
    }

    /// Puts `bytes` in at `offset`, moving every byte after it along.
    pub fn insert(&mut self, offset: u64, bytes: &[u8]) -> Result<(), EditRefused> {
        if self.file_len > self.insert_limit {
            return Err(EditRefused::TooBigToInsert {
                limit_gib: u32::try_from(self.insert_limit >> 30).unwrap_or(u32::MAX),
            });
        }
        if offset > self.len() {
            return Err(EditRefused::OutOfRange);
        }
        let at = self.split_at(offset);
        self.add_piece(at, bytes);
        Ok(())
    }

    /// Writes `len` bytes from `offset`, as edited, to `out` (Save, Save range as…).
    pub fn write_to(&self, out: &mut dyn io::Write, offset: u64, len: u64) -> io::Result<()> {
        let end = offset.saturating_add(len).min(self.len());
        let mut at = offset;
        while at < end {
            let take = usize::try_from((end - at).min(CHUNK)).unwrap_or(0);
            out.write_all(&self.read(at, take)?)?;
            at += take as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn overwrite_and_insert_then_save() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.bin");
        fs::write(&path, b"0123456789").unwrap();
        let mut table = PieceTable::open(&path, 1 << 30).unwrap();
        assert_eq!(table.len(), 10);
        table.overwrite(2, b"ab").unwrap();
        table.insert(5, b"XYZ").unwrap();
        table.overwrite(0, b"_").unwrap();
        assert_eq!(table.read(0, 100).unwrap(), b"_1ab4XYZ56789");
        assert_eq!(table.read(4, 4).unwrap(), b"4XYZ");
        assert_eq!(table.len(), 13);
        assert!(table.is_changed());
        // Overwriting at the end grows the file, as typing past it does.
        table.overwrite(13, b"!").unwrap();
        assert_eq!(table.overwrite(20, b"?"), Err(EditRefused::OutOfRange));
        let mut out = Vec::new();
        table.write_to(&mut out, 0, table.len()).unwrap();
        assert_eq!(out, b"_1ab4XYZ56789!");
        let mut part = Vec::new();
        table.write_to(&mut part, 3, 5).unwrap();
        assert_eq!(part, b"b4XYZ");
    }

    #[test]
    fn inserting_into_a_file_over_the_limit_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("big.bin");
        fs::write(&path, vec![0u8; 100]).unwrap();
        let mut table = PieceTable::open(&path, 50).unwrap();
        assert!(matches!(
            table.insert(10, b"x"),
            Err(EditRefused::TooBigToInsert { .. })
        ));
        // Overwriting moves nothing, so it still works.
        table.overwrite(10, b"x").unwrap();
        assert_eq!(table.read(10, 1).unwrap(), b"x");
    }
}
