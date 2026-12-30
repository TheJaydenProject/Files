//! A book's title, author and cover, read from the book itself (DESIGN FR-13, the Books
//! shelf's columns): an EPUB's package document, an FB2's description, a MOBI's header,
//! a comic's name.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use crate::MediaError;

/// What the shelf shows of a book. Its cover isn't read: nothing shows one yet (final
/// review M4), and a view that does reads it when it shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookMeta {
    pub title: String,
    /// Its authors, joined by ", "; empty when it names none.
    pub author: String,
}

/// The most read of a book's description: an FB2 gives it first, a MOBI in its first
/// record, an EPUB in its package document.
const HEAD_MAX: u64 = 1 << 20;
/// The most of a tag's text read for its name: names are short.
const NAME_MAX: usize = 128;
/// The most elements of one name looked at (titles, creators): a book names a few.
const ELEMENTS_MAX: usize = 64;

fn unreadable(why: impl std::fmt::Display) -> MediaError {
    MediaError::BookUnreadable(why.to_string())
}

/// The title, authors and cover of the book at `path`, by its kind.
pub fn book_metadata(path: &Path) -> Result<BookMeta, MediaError> {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "epub" => epub_meta(path),
        "fb2" => fb2_meta(path),
        "mobi" | "azw3" | "azw" | "prc" => mobi_meta(path),
        // A comic names nothing inside: its file's name is its title.
        "cbz" => Ok(BookMeta {
            title: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            author: String::new(),
        }),
        _ => Err(unreadable("Files doesn't read it as a book.")),
    }
}

/// An EPUB's: the package document container.xml names, its titles and creators.
fn epub_meta(path: &Path) -> Result<BookMeta, MediaError> {
    let file = File::open(path).map_err(unreadable)?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|e| unreadable(format!("it isn't the zip an EPUB is ({e}).")))?;
    let container = text_entry(&mut zip, "META-INF/container.xml")?;
    let opf_path = start_tags(&container, "rootfile")
        .find_map(|tag| attribute(tag, "full-path"))
        .ok_or_else(|| unreadable("its container names no package document."))?;
    let opf = text_entry(&mut zip, &opf_path)?;
    let title = element_texts(&opf, "title")
        .into_iter()
        .next()
        .unwrap_or_default();
    let author = element_texts(&opf, "creator").join(", ");
    Ok(BookMeta { title, author })
}

fn entry_bytes<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
    most: u64,
) -> Result<Vec<u8>, MediaError> {
    // Windows' own zip tools have written `\` between folders, and some books name a
    // file in another case than they hold it.
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|stored| stored.into_owned())
        .collect();
    let stored = names
        .iter()
        .find(|stored| *stored == name)
        .or_else(|| {
            names
                .iter()
                .find(|stored| stored.replace('\\', "/").eq_ignore_ascii_case(name))
        })
        .cloned()
        .ok_or_else(|| unreadable(format!("it has no {name}.")))?;
    let entry = zip
        .by_name(&stored)
        .map_err(|_| unreadable(format!("it has no {name}.")))?;
    let mut bytes = Vec::new();
    entry
        .take(most)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    Ok(bytes)
}

fn text_entry<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<String, MediaError> {
    Ok(String::from_utf8_lossy(&entry_bytes(zip, name, HEAD_MAX)?).into_owned())
}

/// An FB2's: the title-info's book-title and authors.
// SIMPLIFICATION: read as UTF-8, which most FB2 files are; one in windows-1251 shows its
// Cyrillic garbled. Upgrade: decode by the XML declaration's encoding.
fn fb2_meta(path: &Path) -> Result<BookMeta, MediaError> {
    let mut head = Vec::new();
    File::open(path)
        .map_err(unreadable)?
        .take(HEAD_MAX)
        .read_to_end(&mut head)
        .map_err(unreadable)?;
    let text = String::from_utf8_lossy(&head);
    let info =
        section_of(&text, "title-info").ok_or_else(|| unreadable("it has no title-info."))?;
    let title = element_texts(info, "book-title")
        .into_iter()
        .next()
        .unwrap_or_default();
    let mut authors = Vec::new();
    let mut rest = info;
    while authors.len() < ELEMENTS_MAX
        && let Some((start, end)) = section_bounds(rest, "author")
    {
        let author = &rest[start..end];
        let names: Vec<String> = ["first-name", "middle-name", "last-name"]
            .iter()
            .filter_map(|part| element_texts(author, part).into_iter().next())
            .collect();
        let name = if names.is_empty() {
            element_texts(author, "nickname")
                .into_iter()
                .next()
                .unwrap_or_default()
        } else {
            names.join(" ")
        };
        if !name.is_empty() {
            authors.push(name);
        }
        // Past this author's close tag, so even an empty one moves on.
        rest = &rest[end + 2..];
    }
    Ok(BookMeta {
        title,
        author: authors.join(", "),
    })
}

/// The text between `<name ...>` and its `</name>` (or `</prefix:name>`), the first one.
fn section_of<'a>(xml: &'a str, local: &str) -> Option<&'a str> {
    section_bounds(xml, local).map(|(start, end)| &xml[start..end])
}

/// Where the first `name` element's text starts and ends in `xml`; `end` is where its
/// close tag starts.
fn section_bounds(xml: &str, local: &str) -> Option<(usize, usize)> {
    let (start, tag) = start_tag_positions(xml, local).next()?;
    let body = start + tag.len() + 2;
    let close = find_close(&xml[body..], local)?;
    Some((body, body + close))
}

/// A MOBI's (and AZW3's): the title and creators its EXTH block names, else the full
/// name its MOBI header points at.
fn mobi_meta(path: &Path) -> Result<BookMeta, MediaError> {
    let mut head = Vec::new();
    File::open(path)
        .map_err(unreadable)?
        .take(HEAD_MAX)
        .read_to_end(&mut head)
        .map_err(unreadable)?;
    let bad = || unreadable("its MOBI header doesn't read.");
    if head.get(60..68) != Some(b"BOOKMOBI".as_slice()) {
        return Err(bad());
    }
    let record = be_u32(&head, 78).ok_or_else(bad)? as usize;
    if head.get(record + 16..record + 20) != Some(b"MOBI".as_slice()) {
        return Err(bad());
    }
    let header_len = be_u32(&head, record + 20).ok_or_else(bad)? as usize;
    let encoding = be_u32(&head, record + 28).ok_or_else(bad)?;
    let decode = |bytes: &[u8]| -> String {
        if encoding == 65001 {
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            // SIMPLIFICATION: windows-1252 read as Latin-1; its curly quotes and dashes
            // (0x80 to 0x9F) come out as control characters. Upgrade: a 1252 table.
            bytes.iter().map(|&b| char::from(b)).collect()
        }
    };
    let mut title = String::new();
    let mut authors = Vec::new();
    let has_exth = be_u32(&head, record + 128).is_some_and(|flags| flags & 0x40 != 0);
    let exth = record + 16 + header_len;
    if has_exth && head.get(exth..exth + 4) == Some(b"EXTH".as_slice()) {
        let count = be_u32(&head, exth + 8).unwrap_or(0);
        let mut at = exth + 12;
        for _ in 0..count {
            let (Some(kind), Some(len)) = (be_u32(&head, at), be_u32(&head, at + 4)) else {
                break;
            };
            let len = len as usize;
            let Some(data) = head.get(at + 8..at + len.max(8)) else {
                break;
            };
            match kind {
                100 => authors.push(decode(data).trim().to_owned()),
                503 => title = decode(data).trim().to_owned(),
                _ => {}
            }
            at += len.max(8);
        }
    }
    if title.is_empty() {
        let offset = be_u32(&head, record + 84).unwrap_or(0) as usize;
        let len = be_u32(&head, record + 88).unwrap_or(0) as usize;
        if let Some(name) = head.get(record + offset..record + offset + len) {
            title = decode(name).trim().to_owned();
        }
    }
    if title.is_empty() {
        // The database's own name, 32 bytes ending at the first zero.
        let name = &head[..32];
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        title = decode(&name[..end]).trim().to_owned();
    }
    authors.retain(|a| !a.is_empty());
    Ok(BookMeta {
        title,
        author: authors.join(", "),
    })
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(four))
}

/// Each tag opening with `opener` ("<" or "</") in `xml`: where it starts and where its
/// `>` is. Linear (final review M4): the next `>` is found once and reused by every tag
/// before it, where searching again from each `<` made a page of `<` with no `>` take
/// minutes.
fn tag_spans<'a>(xml: &'a str, opener: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
    let mut next_gt: Option<usize> = None;
    let mut is_done = false;
    xml.match_indices(opener).filter_map(move |(at, _)| {
        if is_done {
            return None;
        }
        if next_gt.is_none_or(|gt| gt <= at) {
            match xml[at..].find('>') {
                Some(offset) => next_gt = Some(at + offset),
                None => {
                    is_done = true;
                    return None;
                }
            }
        }
        next_gt.map(|gt| (at, gt))
    })
}

/// A tag's local name (its first word, any prefix dropped), read from its first
/// `NAME_MAX` bytes only.
fn tag_name(tag: &str) -> &str {
    let mut cut = tag.len().min(NAME_MAX);
    while !tag.is_char_boundary(cut) {
        cut -= 1;
    }
    let head = tag[..cut].trim_start();
    let name = head
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("");
    name.rsplit(':').next().unwrap_or(name)
}

/// Whether a start tag closes itself (`<meta ... />`), from its last bytes only.
fn is_self_closing(tag: &str) -> bool {
    tag.bytes()
        .rev()
        .take(NAME_MAX)
        .find(|b| !b.is_ascii_whitespace())
        == Some(b'/')
}

/// Each start tag named `local` (any prefix) in `xml`: where it starts and its text
/// between `<` and `>`.
fn start_tag_positions<'a>(xml: &'a str, local: &'a str) -> impl Iterator<Item = (usize, &'a str)> {
    tag_spans(xml, "<").filter_map(move |(at, gt)| {
        let tag = &xml[at + 1..gt];
        if tag.starts_with(['/', '!', '?']) {
            return None;
        }
        tag_name(tag)
            .eq_ignore_ascii_case(local)
            .then_some((at, tag))
    })
}

fn start_tags<'a>(xml: &'a str, local: &'a str) -> impl Iterator<Item = &'a str> {
    start_tag_positions(xml, local).map(|(_, tag)| tag)
}

/// Where each `</name>` or `</prefix:name>` starts in `xml`, in order.
fn close_positions<'a>(xml: &'a str, local: &'a str) -> impl Iterator<Item = usize> + 'a {
    tag_spans(xml, "</").filter_map(move |(at, gt)| {
        tag_name(&xml[at + 2..gt])
            .eq_ignore_ascii_case(local)
            .then_some(at)
    })
}

/// Where `</name>` or `</prefix:name>` first starts in `xml`.
fn find_close(xml: &str, local: &str) -> Option<usize> {
    close_positions(xml, local).next()
}

/// An attribute's value in a start tag's text, escapes undone.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + name.len()..].trim_start();
        if before.is_some_and(char::is_whitespace)
            && let Some(value) = after.strip_prefix('=')
        {
            let value = value.trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &value[1..];
                let end = body.find(quote)?;
                return Some(unescape(&body[..end]));
            }
        }
        rest = &rest[at + name.len()..];
    }
    None
}

/// The text of each element named `local` (the first `ELEMENTS_MAX`), escapes undone and
/// spaces folded; empty ones left out. Each element's close is the first after it, found
/// in one pass with the starts.
fn element_texts(xml: &str, local: &str) -> Vec<String> {
    let mut closes = close_positions(xml, local).peekable();
    let mut texts = Vec::new();
    for (at, tag) in start_tag_positions(xml, local).take(ELEMENTS_MAX) {
        if is_self_closing(tag) {
            continue;
        }
        let body = at + tag.len() + 2;
        while closes.next_if(|&close| close < body).is_some() {}
        let Some(&close) = closes.peek() else {
            break;
        };
        let text = unescape(&strip_tags(&xml[body..close]));
        let folded = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !folded.is_empty() {
            texts.push(folded);
        }
    }
    texts
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|n| n.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    use super::*;

    fn zip_in(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (inner, data) in files {
            writer
                .start_file(*inner, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn reads_epub_title_and_author() {
        let d = tempfile::tempdir().unwrap();
        let container = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title id="t">Tom &amp; the  Quiet
 Town</dc:title><dc:creator id="a1">A. Writer</dc:creator><dc:creator>B. Helper</dc:creator>
<meta name="cover" content="cover-img"/></metadata>
<manifest><item id="cover-img" href="images/cover.png" media-type="image/png"/></manifest></package>"#;
        let epub = zip_in(
            d.path(),
            "novel.epub",
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", container),
                ("OEBPS/content.opf", opf),
                ("OEBPS/images/cover.png", b"cover bytes"),
            ],
        );
        let meta = book_metadata(&epub).unwrap();
        assert_eq!(meta.title, "Tom & the Quiet Town");
        assert_eq!(meta.author, "A. Writer, B. Helper");
    }

    #[test]
    fn hostile_markup_reads_in_one_pass() {
        let d = tempfile::tempdir().unwrap();
        let container =
            br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
        for (name, opf) in [
            // A megabyte of `<` with no `>`: every tag's search ran to the end before.
            ("lt.epub", "<".repeat(1 << 20)),
            // Titles that never close, and closes that never end.
            ("titles.epub", "<dc:title>".repeat(100_000)),
            ("closes.epub", "</".repeat(500_000)),
            // Titles sharing one far `>` behind a megabyte of spaces.
            (
                "spaces.epub",
                format!("{}{}>", "<dc:title".repeat(10_000), " ".repeat(1 << 20)),
            ),
        ] {
            let epub = zip_in(
                d.path(),
                name,
                &[
                    ("META-INF/container.xml", container),
                    ("content.opf", opf.as_bytes()),
                ],
            );
            let started = std::time::Instant::now();
            let meta = book_metadata(&epub).unwrap();
            let took = started.elapsed();
            assert!(
                took < std::time::Duration::from_secs(5),
                "{name} took {took:?}"
            );
            assert_eq!(meta.title, "", "{name}");
        }
    }

    /// A MOBI 6 book's first bytes: its database header, one record, and that record's
    /// MOBI header with `title` and an EXTH block naming `author`.
    fn mobi_bytes(title: &str, author: &str) -> Vec<u8> {
        let mut exth = Vec::new();
        exth.extend_from_slice(b"EXTH");
        let record_len = 8 + author.len();
        exth.extend_from_slice(&((12 + record_len) as u32).to_be_bytes());
        exth.extend_from_slice(&1u32.to_be_bytes());
        exth.extend_from_slice(&100u32.to_be_bytes());
        exth.extend_from_slice(&(record_len as u32).to_be_bytes());
        exth.extend_from_slice(author.as_bytes());
        let mut record = vec![0u8; 16 + 232];
        record[16..20].copy_from_slice(b"MOBI");
        record[20..24].copy_from_slice(&232u32.to_be_bytes());
        record[28..32].copy_from_slice(&65001u32.to_be_bytes());
        record[128..132].copy_from_slice(&0x40u32.to_be_bytes());
        record.extend_from_slice(&exth);
        let title_at = record.len() as u32;
        record[84..88].copy_from_slice(&title_at.to_be_bytes());
        record[88..92].copy_from_slice(&(title.len() as u32).to_be_bytes());
        record.extend_from_slice(title.as_bytes());
        let mut pdb = vec![0u8; 78];
        pdb[..5].copy_from_slice(b"short");
        pdb[60..68].copy_from_slice(b"BOOKMOBI");
        pdb[76..78].copy_from_slice(&1u16.to_be_bytes());
        pdb.extend_from_slice(&(78u32 + 8 + 2).to_be_bytes());
        pdb.extend_from_slice(&[0u8; 4]);
        pdb.extend_from_slice(&[0u8; 2]);
        pdb.extend_from_slice(&record);
        pdb
    }

    #[test]
    fn an_epub_zipped_with_backslashes_still_reads() {
        // Windows' own zip tools have written `META-INF\container.xml`.
        let d = tempfile::tempdir().unwrap();
        let container = br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        let opf = br#"<package><metadata><dc:title>Back Slashed</dc:title><dc:creator>C. Writer</dc:creator></metadata></package>"#;
        let epub = zip_in(
            d.path(),
            "windows.epub",
            &[
                (r"META-INF\container.xml", container),
                (r"OEBPS\content.opf", opf),
            ],
        );
        let meta = book_metadata(&epub).unwrap();
        assert_eq!(
            (meta.title.as_str(), meta.author.as_str()),
            ("Back Slashed", "C. Writer")
        );
    }

    #[test]
    fn a_mobi_without_a_title_is_named_by_its_database() {
        let d = tempfile::tempdir().unwrap();
        let mobi = d.path().join("untitled.mobi");
        std::fs::write(&mobi, mobi_bytes("", "")).unwrap();
        assert_eq!(book_metadata(&mobi).unwrap().title, "short");
    }

    #[test]
    fn reads_fb2_mobi_and_comic_names_and_refuses_what_isnt_a_book() {
        let d = tempfile::tempdir().unwrap();
        let fb2 = d.path().join("tale.fb2");
        std::fs::write(
            &fb2,
            r#"<?xml version="1.0" encoding="utf-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0"><description><title-info><genre>prose</genre><author><first-name>A.</first-name><last-name>Teller</last-name></author><author></author><book-title>A Short Tale</book-title></title-info></description><body><p>Once.</p></body></FictionBook>"#,
        )
        .unwrap();
        let meta = book_metadata(&fb2).unwrap();
        assert_eq!(
            (meta.title.as_str(), meta.author.as_str()),
            ("A Short Tale", "A. Teller")
        );
        let mobi = d.path().join("kindle.azw3");
        std::fs::write(&mobi, mobi_bytes("The Long Title", "B. Author")).unwrap();
        let meta = book_metadata(&mobi).unwrap();
        assert_eq!(
            (meta.title.as_str(), meta.author.as_str()),
            ("The Long Title", "B. Author")
        );
        // A comic is named by its file; it says no author.
        let comic = zip_in(d.path(), "Night Watch 01.cbz", &[("p1.png", b"x")]);
        let meta = book_metadata(&comic).unwrap();
        assert_eq!(
            (meta.title.as_str(), meta.author.as_str()),
            ("Night Watch 01", "")
        );
        let notes = d.path().join("notes.txt");
        std::fs::write(&notes, "not a book").unwrap();
        assert!(book_metadata(&notes).is_err());
        let broken = d.path().join("broken.epub");
        std::fs::write(&broken, "not a zip").unwrap();
        assert!(book_metadata(&broken).is_err());
    }
}
