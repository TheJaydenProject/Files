//! A file too big to edit, read line by line (DESIGN FR-14: larger files open read-only),
//! in the encoding the editor found for it, a line and a reply at most so big.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

use crate::encoding::detect;

/// Where some of a file's lines start: one mark every `STRIDE` lines, so a gigabyte of
/// short lines costs kilobytes, and a line is found by reading on from its mark.
#[derive(Debug, Clone)]
pub struct LineIndex {
    path: PathBuf,
    len: u64,
    lines: u64,
    marks: Vec<u64>,
    encoding: &'static Encoding,
    /// The byte order mark's length at the file's start; 0 without one.
    bom: u64,
    /// A line break's bytes: `\n`, or the UTF-16 code unit of one.
    newline: &'static [u8],
    /// A carriage return's bytes, dropped from the end of a CRLF line.
    carriage: &'static [u8],
}

/// Lines between two marks.
const STRIDE: u64 = 1024;
/// How much of the file one read takes while indexing.
const CHUNK: usize = 1 << 20;
/// How much of a file says which encoding it's in (as the editor reads it on open).
const HEAD: u64 = 64 << 10;
/// The most of one line a reply holds: a longer line comes cut, saying so (final review
/// I1: a 300 MB minified file is one line, which no window can draw).
const LINE_CAP: usize = 16 << 10;
/// About the most text one reply holds: the lines after it are asked for next.
const REPLY_CAP: usize = 4 << 20;

/// A line break's bytes and a carriage return's, in `encoding`: UTF-16's are code units,
/// so a byte 0x0A inside another character (U+300A) is no break.
fn breaks_of(encoding: &'static Encoding) -> (&'static [u8], &'static [u8]) {
    if encoding == UTF_16LE {
        (&[0x0A, 0x00], &[0x0D, 0x00])
    } else if encoding == UTF_16BE {
        (&[0x00, 0x0A], &[0x00, 0x0D])
    } else {
        // Every other encoding Files reads keeps 0x0A for the line feed alone.
        (b"\n", b"\r")
    }
}

/// Line breaks in a file read in pieces: a break is one unit (`newline`) at a unit's
/// place (in UTF-16, an even offset), however the pieces fall.
struct Breaks {
    newline: &'static [u8],
    /// A unit split between two pieces.
    part: Vec<u8>,
}

impl Breaks {
    fn new(newline: &'static [u8]) -> Self {
        Self {
            newline,
            part: Vec::with_capacity(2),
        }
    }

    /// Calls `found` with the offset just past each break in `piece`, which starts at
    /// `offset`.
    fn scan(&mut self, piece: &[u8], offset: u64, mut found: impl FnMut(u64)) {
        let unit = self.newline.len();
        let mut i = 0;
        while !self.part.is_empty() && i < piece.len() {
            self.part.push(piece[i]);
            i += 1;
            if self.part.len() == unit {
                if self.part == self.newline {
                    found(offset + i as u64);
                }
                self.part.clear();
            }
        }
        let rest = &piece[i..];
        if unit == 1 {
            for (at, _) in rest.iter().enumerate().filter(|(_, b)| **b == b'\n') {
                found(offset + (i + at) as u64 + 1);
            }
            return;
        }
        let whole = rest.len() / unit * unit;
        for (k, one) in rest[..whole].chunks_exact(unit).enumerate() {
            if one == self.newline {
                found(offset + (i + k * unit + unit) as u64);
            }
        }
        self.part.extend_from_slice(&rest[whole..]);
    }
}

/// Up to `cap` bytes of `bytes` more into `head`.
fn keep(head: &mut Vec<u8>, bytes: &[u8], cap: usize) {
    let room = cap.saturating_sub(head.len());
    head.extend_from_slice(&bytes[..bytes.len().min(room)]);
}

/// One line from `reader`: its first `cap` bytes and its whole length, both without the
/// line break (`newline`, one unit). None at the end of the file. A long line is read
/// through, never held.
fn read_line(
    reader: &mut impl BufRead,
    newline: &[u8],
    cap: usize,
) -> io::Result<Option<(Vec<u8>, u64)>> {
    let unit = newline.len();
    let mut head = Vec::new();
    let mut len = 0u64;
    let mut part: Vec<u8> = Vec::with_capacity(unit);
    let mut any = false;
    loop {
        let piece = reader.fill_buf()?;
        if piece.is_empty() {
            if !any {
                return Ok(None);
            }
            keep(&mut head, &part, cap);
            len += part.len() as u64;
            return Ok(Some((head, len)));
        }
        any = true;
        let mut used = 0;
        let mut ended = false;
        while !part.is_empty() && used < piece.len() {
            part.push(piece[used]);
            used += 1;
            if part.len() == unit {
                if part.as_slice() == newline {
                    ended = true;
                } else {
                    keep(&mut head, &part, cap);
                    len += unit as u64;
                }
                part.clear();
                break;
            }
        }
        if !ended {
            let rest = &piece[used..];
            let whole = rest.len() / unit * unit;
            let found = if unit == 1 {
                rest.iter().position(|b| *b == b'\n')
            } else {
                rest[..whole]
                    .chunks_exact(unit)
                    .position(|one| one == newline)
            };
            match found {
                Some(k) => {
                    keep(&mut head, &rest[..k * unit], cap);
                    len += (k * unit) as u64;
                    used += k * unit + unit;
                    ended = true;
                }
                None => {
                    keep(&mut head, &rest[..whole], cap);
                    len += whole as u64;
                    part.extend_from_slice(&rest[whole..]);
                    used += rest.len();
                }
            }
        }
        reader.consume(used);
        if ended {
            return Ok(Some((head, len)));
        }
    }
}

/// A size as the cut-line note says it: `70.0 MB`, `40 KB`.
fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / f64::from(1u32 << 20))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

impl LineIndex {
    /// Reads the whole file once, noting where every `STRIDE`th line starts. Lines are
    /// counted as an editor counts them: a file ending in a line break has an empty last
    /// line, and an empty file has one line. The encoding is found as the editor finds
    /// it when the file opens.
    pub fn build(path: &Path) -> io::Result<LineIndex> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = Vec::new();
        (&mut file).take(HEAD).read_to_end(&mut head)?;
        let d = detect(&head);
        let bom = match (d.bom, d.encoding == UTF_8) {
            (false, _) => 0,
            (true, true) => 3,
            (true, false) => 2,
        };
        let (newline, carriage) = breaks_of(d.encoding);
        file.seek(SeekFrom::Start(0))?;
        let mut marks = vec![0u64];
        let mut line = 0u64;
        let mut offset = 0u64;
        let mut breaks = Breaks::new(newline);
        let mut buffer = vec![0u8; CHUNK];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            breaks.scan(&buffer[..read], offset, |after| {
                line += 1;
                if line.is_multiple_of(STRIDE) {
                    marks.push(after);
                }
            });
            offset += read as u64;
        }
        Ok(LineIndex {
            path: path.to_path_buf(),
            len,
            lines: line + 1,
            marks,
            encoding: d.encoding,
            bom,
            newline,
            carriage,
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
    /// break, decoded in the file's encoding (bytes it doesn't take shown as U+FFFD). A
    /// line over LINE_CAP comes cut, saying how long it is; the reply stops once it holds
    /// REPLY_CAP of text (one line at least), and the rest is asked for next.
    pub fn lines(&self, first: u64, count: u32) -> io::Result<Vec<String>> {
        if first >= self.lines {
            return Ok(Vec::new());
        }
        let mut reader = self.reader_at_line(first)?;
        let mut lines = Vec::new();
        let mut held = 0usize;
        for number in first..(first + u64::from(count)).min(self.lines) {
            // The empty line after a final break reads as nothing, which is right.
            let (mut head, mut len) =
                read_line(&mut reader, self.newline, LINE_CAP)?.unwrap_or_default();
            if number == 0 && self.bom > 0 {
                let mark = usize::try_from(self.bom).unwrap_or(0).min(head.len());
                head.drain(..mark);
                len = len.saturating_sub(self.bom);
            }
            let is_whole = head.len() as u64 == len;
            if is_whole && head.ends_with(self.carriage) {
                head.truncate(head.len() - self.carriage.len());
                len -= self.carriage.len() as u64;
            }
            let text = self.encoding.decode_without_bom_handling(&head).0;
            let line = if is_whole {
                text.into_owned()
            } else {
                format!("{text} … (line cut: {})", size_text(len))
            };
            held += line.len();
            lines.push(line);
            if held >= REPLY_CAP {
                break;
            }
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
        let mut at = self.marks[mark];
        let mut breaks = Breaks::new(self.newline);
        let mut buffer = vec![0u8; CHUNK.min(usize::try_from(left).unwrap_or(CHUNK)).max(1)];
        while left > 0 {
            let want = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let read = reader.read(&mut buffer[..want])?;
            if read == 0 {
                break;
            }
            breaks.scan(&buffer[..read], at, |_| line += 1);
            at += read as u64;
            left -= read as u64;
        }
        Ok(line)
    }

    /// A reader at the start of line `line`, found from the mark before it.
    fn reader_at_line(&self, line: u64) -> io::Result<BufReader<File>> {
        let mark = usize::try_from(line / STRIDE).unwrap_or(usize::MAX);
        let mut reader = BufReader::new(File::open(&self.path)?);
        reader.seek(SeekFrom::Start(self.marks[mark]))?;
        for _ in (mark as u64 * STRIDE)..line {
            read_line(&mut reader, self.newline, 0)?;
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
    fn a_line_of_70_mb_comes_back_cut_and_a_reply_stays_small() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("export.json");
        let mut file = io::BufWriter::new(fs::File::create(&path).unwrap());
        let piece = vec![b'x'; 1 << 20];
        for _ in 0..70 {
            file.write_all(&piece).unwrap();
        }
        file.write_all(b"\nshort\n").unwrap();
        drop(file);
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(index.line_count(), 3);
        let lines = index.lines(0, 500).unwrap();
        // The long line arrives cut, saying so; the lines after it still come.
        assert!(lines[0].len() < 64 << 10, "{} bytes", lines[0].len());
        assert!(lines[0].starts_with("xxxx"));
        assert!(
            lines[0].ends_with("(line cut: 70.0 MB)"),
            "{}",
            &lines[0][lines[0].len() - 40..]
        );
        assert_eq!(&lines[1..], ["short", ""]);
        // Many long lines: one reply holds a few megabytes at most, and the rest is
        // asked for next.
        let many = d.path().join("many.log");
        let mut file = io::BufWriter::new(fs::File::create(&many).unwrap());
        let long = vec![b'y'; 40 << 10];
        for _ in 0..400 {
            file.write_all(&long).unwrap();
            file.write_all(b"\n").unwrap();
        }
        drop(file);
        let index = LineIndex::build(&many).unwrap();
        let reply = index.lines(0, 500).unwrap();
        let bytes: usize = reply.iter().map(String::len).sum();
        assert!(
            !reply.is_empty() && reply.len() < 400,
            "{} lines",
            reply.len()
        );
        assert!(bytes <= 8 << 20, "{bytes} bytes");
    }

    #[test]
    fn lines_are_read_in_the_files_encoding() {
        let d = tempfile::tempdir().unwrap();
        // UTF-16 LE with a mark: 《 is U+300A, whose low byte is the line feed's.
        let path = d.path().join("reg-export.txt");
        let text = "line one\r\n《 two\r\nthree";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(&path, &bytes).unwrap();
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.lines(0, 5).unwrap(), ["line one", "《 two", "three"]);
        // "line one\r\n" is 10 units, 20 bytes after the 2-byte mark.
        assert_eq!(index.line_at_byte(21).unwrap(), 0);
        assert_eq!(index.line_at_byte(22).unwrap(), 1);
        // Windows-1252 and Shift_JIS read as their letters, not U+FFFD.
        let path = d.path().join("cafe.txt");
        let french = "Le café est très chaud, déjà prêt à boire. Où est la crème brûlée?\nfin\n";
        fs::write(&path, encoding_rs::WINDOWS_1252.encode(french).0).unwrap();
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(
            index.lines(0, 2).unwrap(),
            [
                "Le café est très chaud, déjà prêt à boire. Où est la crème brûlée?",
                "fin"
            ]
        );
        let path = d.path().join("japanese.txt");
        let japanese = "日本語のテキストです。これは文字コードの判定を試すための文章です。\nこんにちは、世界。\n";
        fs::write(&path, encoding_rs::SHIFT_JIS.encode(japanese).0).unwrap();
        let index = LineIndex::build(&path).unwrap();
        assert_eq!(index.lines(1, 1).unwrap(), ["こんにちは、世界。"]);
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
