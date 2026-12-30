//! A JSON or JSONL file as a tree, read lazily (Part II "Text editor": JSON and JSONL
//! parse into a collapsible tree): a container's children are read when it opens, and a
//! JSONL file's records are found as far as they are shown (Review Focus 4).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

/// A node: the byte offset where its value starts; `ROOT` is a JSONL file's records.
pub type NodeId = u64;
pub const ROOT: NodeId = u64::MAX;

/// What a value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JsonKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

/// One child as the tree shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    #[specta(type = u32)]
    pub node: NodeId,
    /// A member's key, or `[26]` for an element or a record.
    pub key: String,
    pub kind: JsonKind,
    /// A value as written (cut short), or `{...}` and `[...]` for containers.
    pub preview: String,
    /// A container's keys or items, when counted.
    pub child_count: Option<u32>,
}

impl NodeView {
    /// The tree's line for it (Part II): `[26]: {...} 5 keys`, `name: "files"`.
    pub fn label(&self) -> String {
        let count = match (self.kind, self.child_count) {
            (JsonKind::Object, Some(n)) => format!(" {n} {}", if n == 1 { "key" } else { "keys" }),
            (JsonKind::Array, Some(n)) => {
                format!(" {n} {}", if n == 1 { "item" } else { "items" })
            }
            _ => String::new(),
        };
        format!("{}: {}{count}", self.key, self.preview)
    }
}

/// How much of a long value the preview shows, in bytes.
const PREVIEW_BYTES: usize = 160;
/// A container's children are counted up to this many; past it the count isn't shown.
const COUNT_CAP: u32 = 100_000;
/// How much one read takes walking records or a container, and reading a value's start.
const CHUNK: usize = 64 << 10;
const SMALL: usize = 1 << 10;
const MEDIUM: usize = 4 << 10;

/// How a node hangs from its parent: by key, or by its place.
#[derive(Debug, Clone)]
enum Step {
    Key(String),
    Index(u64),
}

/// A file reader that counts what it reads (Review Focus 4 is about how little that is).
struct Counted {
    file: File,
    read: Arc<AtomicU64>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// A byte-at-a-time cursor over the file from some offset.
struct Scan {
    reader: BufReader<Counted>,
    pos: u64,
}

impl Scan {
    /// A scan from `offset`, reading `capacity` bytes at a time: little for a value's
    /// start, more for a walk through a container.
    fn at(path: &Path, offset: u64, capacity: usize, read: &Arc<AtomicU64>) -> io::Result<Scan> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        let counted = Counted {
            file,
            read: Arc::clone(read),
        };
        Ok(Scan {
            reader: BufReader::with_capacity(capacity, counted),
            pos: offset,
        })
    }

    fn peek(&mut self) -> io::Result<Option<u8>> {
        Ok(self.reader.fill_buf()?.first().copied())
    }

    fn next(&mut self) -> io::Result<Option<u8>> {
        let byte = self.peek()?;
        if byte.is_some() {
            self.reader.consume(1);
            self.pos += 1;
        }
        Ok(byte)
    }

    fn skip_space(&mut self) -> io::Result<()> {
        while let Some(b) = self.peek()? {
            if !b.is_ascii_whitespace() {
                break;
            }
            self.next()?;
        }
        Ok(())
    }

    /// A string's raw bytes, quotes and escapes as written; the opening quote is next.
    fn raw_string(&mut self, keep: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut escaped = false;
        let mut first = true;
        while let Some(b) = self.next()? {
            if out.len() < keep {
                out.push(b);
            }
            if first {
                first = false;
                continue;
            }
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                break;
            }
        }
        Ok(out)
    }

    /// A value's end, whatever it is; the scan stops just after it.
    fn skip_value(&mut self) -> io::Result<()> {
        match self.peek()? {
            Some(b'"') => {
                self.raw_string(0)?;
            }
            Some(b'{' | b'[') => {
                let mut depth = 0u32;
                while let Some(b) = self.peek()? {
                    match b {
                        b'"' => {
                            self.raw_string(0)?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                self.next()?;
                                return Ok(());
                            }
                        }
                        _ => {}
                    }
                    self.next()?;
                }
            }
            Some(_) => {
                while let Some(b) = self.peek()? {
                    if matches!(b, b',' | b'}' | b']') || b.is_ascii_whitespace() {
                        break;
                    }
                    self.next()?;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// A value's kind and preview, read from its start.
    fn head(&mut self) -> io::Result<(JsonKind, String)> {
        let first = self.peek()?.unwrap_or(b'n');
        let kind = match first {
            b'{' => return Ok((JsonKind::Object, "{...}".to_owned())),
            b'[' => return Ok((JsonKind::Array, "[...]".to_owned())),
            b'"' => JsonKind::String,
            b't' | b'f' => JsonKind::Bool,
            b'n' => JsonKind::Null,
            _ => JsonKind::Number,
        };
        let bytes = if kind == JsonKind::String {
            self.raw_string(PREVIEW_BYTES)?
        } else {
            let mut out = Vec::new();
            while let Some(b) = self.peek()? {
                if matches!(b, b',' | b'}' | b']') || b.is_ascii_whitespace() {
                    break;
                }
                if out.len() < PREVIEW_BYTES {
                    out.push(b);
                }
                self.next()?;
            }
            out
        };
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if kind == JsonKind::String && !text.ends_with('"') {
            text.push('…');
        }
        Ok((kind, text))
    }
}

/// A JSON or JSONL file read as a tree, as much as has been looked at.
pub struct JsonIndex {
    path: PathBuf,
    is_lines: bool,
    root: NodeId,
    /// JSONL: each record found so far (where its value starts), and where finding resumes.
    records: Vec<u64>,
    scanned_to: u64,
    len: u64,
    parents: HashMap<NodeId, (NodeId, Step)>,
    read: Arc<AtomicU64>,
}

impl JsonIndex {
    /// Opens `path`: `.jsonl` and `.ndjson` are records, one a line; anything else is one
    /// JSON value. Only the start of the file is read now.
    pub fn open(path: &Path) -> io::Result<JsonIndex> {
        let len = std::fs::metadata(path)?.len();
        let is_lines = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jsonl") || e.eq_ignore_ascii_case("ndjson"));
        let read = Arc::new(AtomicU64::new(0));
        let mut index = JsonIndex {
            path: path.to_path_buf(),
            is_lines,
            root: ROOT,
            records: Vec::new(),
            scanned_to: 0,
            len,
            parents: HashMap::new(),
            read,
        };
        if !is_lines {
            let mut scan = Scan::at(path, 0, SMALL, &index.read)?;
            // A byte order mark first is no part of the value.
            if scan.peek()? == Some(0xEF) {
                for _ in 0..3 {
                    scan.next()?;
                }
            }
            scan.skip_space()?;
            index.root = scan.pos;
        }
        Ok(index)
    }

    /// The node whose children are the file's top level.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Bytes read from the file so far.
    pub fn bytes_read(&self) -> u64 {
        self.read.load(Ordering::Relaxed)
    }

    /// Finds JSONL records until `wanted` are known or the file ends.
    fn find_records(&mut self, wanted: usize) -> io::Result<()> {
        if self.records.len() >= wanted || self.scanned_to >= self.len {
            return Ok(());
        }
        let mut scan = Scan::at(&self.path, self.scanned_to, CHUNK, &self.read)?;
        let mut line = Vec::new();
        while self.records.len() < wanted {
            line.clear();
            let n = scan.reader.read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            let start =
                usize::from(self.scanned_to == 0 && line.starts_with(&[0xEF, 0xBB, 0xBF])) * 3;
            if let Some(at) = line[start..].iter().position(|b| !b.is_ascii_whitespace()) {
                self.records.push(self.scanned_to + (start + at) as u64);
            }
            self.scanned_to += n as u64;
        }
        Ok(())
    }

    /// A container's children counted, up to the cap; None past it.
    fn count_children(&self, node: NodeId) -> io::Result<Option<u32>> {
        let mut scan = Scan::at(&self.path, node, MEDIUM, &self.read)?;
        let mut count = 0;
        let open = scan.next()?;
        loop {
            scan.skip_space()?;
            match scan.peek()? {
                None | Some(b'}' | b']') => return Ok(Some(count)),
                Some(b',') => {
                    scan.next()?;
                    continue;
                }
                _ => {}
            }
            if open == Some(b'{') {
                scan.raw_string(0)?;
                scan.skip_space()?;
                scan.next()?; // the colon
                scan.skip_space()?;
            }
            scan.skip_value()?;
            count += 1;
            if count > COUNT_CAP {
                return Ok(None);
            }
        }
    }

    /// What the tree shows of the value at `node`, hanging from `parent` by `step`.
    fn view(&mut self, node: NodeId, parent: NodeId, step: Step) -> io::Result<NodeView> {
        let (kind, preview) = Scan::at(&self.path, node, SMALL, &self.read)?.head()?;
        let child_count = match kind {
            JsonKind::Object | JsonKind::Array => self.count_children(node)?,
            _ => None,
        };
        let key = match &step {
            Step::Key(k) => k.clone(),
            Step::Index(i) => format!("[{i}]"),
        };
        self.parents.insert(node, (parent, step));
        Ok(NodeView {
            node,
            key,
            kind,
            preview,
            child_count,
        })
    }

    /// How many children `node` has: for the top level of a JSONL file, its records
    /// (every line is read for it); for a container, its keys or items.
    pub fn child_total(&mut self, node: NodeId) -> io::Result<Option<u32>> {
        if node == ROOT && self.is_lines {
            self.find_records(usize::MAX)?;
            return Ok(Some(u32::try_from(self.records.len()).unwrap_or(u32::MAX)));
        }
        let first = Scan::at(&self.path, node, SMALL, &self.read)?.peek()?;
        if !matches!(first, Some(b'{' | b'[')) {
            return Ok(None);
        }
        self.count_children(node)
    }

    /// Up to `count` children of `node` from the `first`; only that far is read.
    pub fn children(&mut self, node: NodeId, first: u32, count: u32) -> io::Result<Vec<NodeView>> {
        let (first, count) = (first as usize, count as usize);
        if node == ROOT && self.is_lines {
            self.find_records(first + count)?;
            let found: Vec<(usize, u64)> = self
                .records
                .iter()
                .copied()
                .enumerate()
                .skip(first)
                .take(count)
                .collect();
            return found
                .into_iter()
                .map(|(i, at)| self.view(at, ROOT, Step::Index(i as u64)))
                .collect();
        }
        let mut scan = Scan::at(&self.path, node, CHUNK, &self.read)?;
        let open = scan.next()?;
        if !matches!(open, Some(b'{' | b'[')) {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        let mut index = 0usize;
        loop {
            scan.skip_space()?;
            match scan.peek()? {
                None | Some(b'}' | b']') => break,
                Some(b',') => {
                    scan.next()?;
                    continue;
                }
                _ => {}
            }
            let step = if open == Some(b'{') {
                let raw = scan.raw_string(usize::MAX)?;
                scan.skip_space()?;
                scan.next()?; // the colon
                scan.skip_space()?;
                Step::Key(decode_key(&raw))
            } else {
                Step::Index(index as u64)
            };
            if index >= first {
                found.push((scan.pos, step));
            }
            index += 1;
            if found.len() >= count {
                break;
            }
            scan.skip_value()?;
        }
        found
            .into_iter()
            .map(|(at, step)| self.view(at, node, step))
            .collect()
    }

    /// A node's path as Part II writes it: keys and places joined by dots,
    /// `26.data.object.0.image.data`.
    pub fn path_of(&self, node: NodeId) -> String {
        let mut steps = Vec::new();
        let mut at = node;
        while let Some((parent, step)) = self.parents.get(&at) {
            steps.push(match step {
                Step::Key(k) => k.clone(),
                Step::Index(i) => i.to_string(),
            });
            at = *parent;
        }
        steps.reverse();
        steps.join(".")
    }

    /// A value's whole text as written, up to `limit` bytes (for the side pane and a
    /// picture).
    pub fn value_text(&self, node: NodeId, limit: usize) -> io::Result<String> {
        let mut scan = Scan::at(&self.path, node, CHUNK, &self.read)?;
        let start = scan.pos;
        scan.skip_value()?;
        let len = usize::try_from(scan.pos - start)
            .unwrap_or(usize::MAX)
            .min(limit);
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; len];
        file.read_exact(&mut bytes)?;
        self.read.fetch_add(len as u64, Ordering::Relaxed);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// A key as written (with its quotes and escapes) as text.
fn decode_key(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    serde_json::from_str::<String>(&text).unwrap_or_else(|_| text.trim_matches('"').to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use super::*;

    #[test]
    fn element_shows_key_count() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("events.jsonl");
        let mut text = String::new();
        for n in 0..29 {
            if n == 26 {
                text.push_str("{\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"e\":5}\n");
            } else {
                text.push_str(&format!("{{\"n\":{n}}}\n"));
            }
        }
        fs::write(&path, text).unwrap();
        let mut index = JsonIndex::open(&path).unwrap();
        let root = index.root();
        let record = &index.children(root, 26, 1).unwrap()[0];
        assert_eq!(record.label(), "[26]: {...} 5 keys");
    }

    #[test]
    fn jsonl_tree_is_lazy() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("huge.jsonl");
        let mut file = io::BufWriter::new(fs::File::create(&path).unwrap());
        for n in 0..2_000_000u32 {
            writeln!(file, "{{\"id\":{n},\"ok\":true}}").unwrap();
        }
        drop(file);
        let mut index = JsonIndex::open(&path).unwrap();
        let root = index.root();
        let first = index.children(root, 0, 100).unwrap();
        assert_eq!(first.len(), 100);
        assert_eq!(first[99].key, "[99]");
        assert!(
            index.bytes_read() < 1 << 20,
            "read {} bytes before showing the first records",
            index.bytes_read()
        );
    }

    #[test]
    fn a_json_files_children_open_level_by_level_with_paths() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.json");
        fs::write(
            &path,
            "{\n \"name\": \"files\",\n \"items\": [1, {\"k\": true}],\n \"nested\": {\"deep\": null, \"s\": \"a\\\"b\"}\n}\n",
        )
        .unwrap();
        let mut index = JsonIndex::open(&path).unwrap();
        let root = index.root();
        let top = index.children(root, 0, 10).unwrap();
        let labels: Vec<String> = top.iter().map(NodeView::label).collect();
        assert_eq!(
            labels,
            [
                "name: \"files\"",
                "items: [...] 2 items",
                "nested: {...} 2 keys"
            ]
        );
        let items = index.children(top[1].node, 0, 10).unwrap();
        assert_eq!(items[0].label(), "[0]: 1");
        assert_eq!(items[1].kind, JsonKind::Object);
        let inner = index.children(items[1].node, 0, 10).unwrap();
        assert_eq!(inner[0].label(), "k: true");
        assert_eq!(index.path_of(inner[0].node), "items.1.k");
        let nested = index.children(top[2].node, 0, 10).unwrap();
        assert_eq!(nested[1].preview, "\"a\\\"b\"");
        assert_eq!(index.path_of(nested[0].node), "nested.deep");
        // A page past the end is empty.
        assert!(index.children(top[2].node, 5, 10).unwrap().is_empty());
    }

    #[test]
    fn a_jsonl_records_path_starts_with_its_number() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("e.jsonl");
        fs::write(&path, "{\"a\":1}\n\n{\"data\":{\"x\":[5]}}\n").unwrap();
        let mut index = JsonIndex::open(&path).unwrap();
        let root = index.root();
        let records = index.children(root, 0, 10).unwrap();
        // The empty line is no record.
        assert_eq!(records.len(), 2);
        let data = index.children(records[1].node, 0, 1).unwrap();
        let x = index.children(data[0].node, 0, 1).unwrap();
        let five = index.children(x[0].node, 0, 1).unwrap();
        assert_eq!(index.path_of(five[0].node), "1.data.x.0");
    }

    #[test]
    fn the_top_level_says_how_many_children_it_has() {
        let d = tempfile::tempdir().unwrap();
        let lines = d.path().join("e.jsonl");
        fs::write(&lines, "{\"a\":1}\n\n{\"b\":2}\n{\"c\":3}\n").unwrap();
        let mut index = JsonIndex::open(&lines).unwrap();
        let root = index.root();
        assert_eq!(index.child_total(root).unwrap(), Some(3));
        let doc = d.path().join("data.json");
        fs::write(&doc, "{\"name\": \"files\", \"items\": [1, 2]}").unwrap();
        let mut index = JsonIndex::open(&doc).unwrap();
        let root = index.root();
        assert_eq!(index.child_total(root).unwrap(), Some(2));
    }
}
