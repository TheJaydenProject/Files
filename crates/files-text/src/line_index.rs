//! A file too big to edit, read line by line (DESIGN FR-14: larger files open read-only).

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Where some of a file's lines start: one mark every `STRIDE` lines, so a gigabyte of
/// short lines costs kilobytes, and a line is found by reading on from its mark.
#[derive(Debug, Clone)]
pub struct LineIndex {
    path: PathBuf,
    len: u64,
    lines: u64,
    marks: Vec<u64>,
}

/// Lines between two marks.
const STRIDE: u64 = 1024;
/// How much of the file one read takes while indexing.
const CHUNK: usize = 1 << 20;

impl LineIndex {
    /// Reads the whole file once, noting where every `STRIDE`th line starts. Lines are
    /// counted as an editor counts them: a file ending in a line break has an empty last
    /// line, and an empty file has one line.
    pub fn build(path: &Path) -> io::Result<LineIndex> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut marks = vec![0u64];
        let mut line = 0u64;
        let mut offset = 0u64;
        let mut buffer = vec![0u8; CHUNK];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            for (at, _) in buffer[..read]
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b'\n')
            {
                line += 1;
                if line.is_multiple_of(STRIDE) {
                    marks.push(offset + at as u64 + 1);
                }
            }
            offset += read as u64;
        }
        Ok(LineIndex {
            path: path.to_path_buf(),
            len,
            lines: line + 1,
            marks,
        })
    }

    pub fn line_count(&self) -> u64 {
        self.lines
    }

    /// The file's length when it was indexed.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Up to `count` lines from line `first` (counted from 0), each without its line
    /// break, bytes that aren't UTF-8 shown as U+FFFD.
    pub fn lines(&self, first: u64, count: u32) -> io::Result<Vec<String>> {
        if first >= self.lines {
            return Ok(Vec::new());
        }
        let mut reader = self.reader_at_line(first)?;
        let mut lines = Vec::new();
        let mut bytes = Vec::new();
        // The empty line after a final break reads as nothing, which is right.
        for _ in first..(first + u64::from(count)).min(self.lines) {
            bytes.clear();
            reader.read_until(b'\n', &mut bytes)?;
            let text = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
            let text = text.strip_suffix(b"\r").unwrap_or(text);
            lines.push(String::from_utf8_lossy(text).into_owned());
        }
        Ok(lines)
    }

    /// The line byte `offset` is on; past the end, the last line.
    pub fn line_at_byte(&self, offset: u64) -> io::Result<u64> {
        if offset >= self.len {
            return Ok(self.lines - 1);
        }
        let mark = self.marks.partition_point(|&m| m <= offset) - 1;
        let mut reader = BufReader::new(File::open(&self.path)?);
        reader.seek(SeekFrom::Start(self.marks[mark]))?;
        let mut line = mark as u64 * STRIDE;
        let mut left = offset - self.marks[mark];
        let mut buffer = vec![0u8; CHUNK.min(usize::try_from(left).unwrap_or(CHUNK)).max(1)];
        while left > 0 {
            let want = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let read = reader.read(&mut buffer[..want])?;
            if read == 0 {
                break;
            }
            line += buffer[..read].iter().filter(|b| **b == b'\n').count() as u64;
            left -= read as u64;
        }
        Ok(line)
    }

    /// A reader at the start of line `line`, found from the mark before it.
    fn reader_at_line(&self, line: u64) -> io::Result<BufReader<File>> {
        let mark = usize::try_from(line / STRIDE).unwrap_or(usize::MAX);
        let mut reader = BufReader::new(File::open(&self.path)?);
        reader.seek(SeekFrom::Start(self.marks[mark]))?;
        let mut skip = Vec::new();
        for _ in (mark as u64 * STRIDE)..line {
            skip.clear();
            reader.read_until(b'\n', &mut skip)?;
        }
        Ok(reader)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use super::*;

    fn numbered(dir: &Path, count: u32, crlf: bool) -> PathBuf {
        let path = dir.join("lines.log");
        let mut file = io::BufWriter::new(fs::File::create(&path).unwrap());
        for n in 0..count {
            let end = if crlf { "\r\n" } else { "\n" };
            write!(file, "line {n}{end}").unwrap();
        }
        // The last line has no ending.
        write!(file, "the end").unwrap();
        drop(file);
        path
    }

    #[test]
    fn reads_any_line_from_a_sparse_index() {
        let d = tempfile::tempdir().unwrap();
        let path = numbered(d.path(), 5000, false);
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(index.line_count(), 5001);
        assert_eq!(index.lines(0, 2).unwrap(), ["line 0", "line 1"]);
        assert_eq!(
            index.lines(2047, 3).unwrap(),
            ["line 2047", "line 2048", "line 2049"]
        );
        // Past the end, only what there is.
        assert_eq!(index.lines(4999, 5).unwrap(), ["line 4999", "the end"]);
        assert!(index.lines(6000, 5).unwrap().is_empty());
    }

    #[test]
    fn crlf_ends_are_dropped_and_bytes_map_to_lines() {
        let d = tempfile::tempdir().unwrap();
        let path = numbered(d.path(), 3000, true);
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(index.lines(1500, 1).unwrap(), ["line 1500"]);
        // "line 0\r\n" is 8 bytes: byte 8 starts line 1, byte 7 is still line 0.
        assert_eq!(index.line_at_byte(7).unwrap(), 0);
        assert_eq!(index.line_at_byte(8).unwrap(), 1);
        assert_eq!(index.line_at_byte(index.len()).unwrap(), 3000);
    }
}
