//! Big remote folders listed with one command over SSH (B-31, DESIGN 12 "What breaks
//! first"): `find <dir> -mindepth 1 -maxdepth <n> -printf '%y\t%Y\t%s\t%T@\t%P\0'` on an exec
//! channel is one round trip and a stream, where SFTP's READDIR takes one round trip per
//! hundred names. A server that refuses exec, or whose find isn't GNU find (BusyBox, BSD:
//! no -printf), falls back to the SFTP walk.

use files_win::RawEntry;

use crate::SshSession;

/// One line of find's output: the entry's type (`d`, `f`, `l`, ...), the type a link
/// leads to (its own type for anything else), size, modified time in seconds since 1970,
/// and its path under the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRecord {
    pub kind: char,
    pub target: char,
    pub size: u64,
    pub modified_secs: f64,
    pub path: String,
}

/// Why the folder goes back to the SFTP walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fallback {
    /// The server doesn't run commands for this sign-in.
    ExecRefused,
    /// Its find isn't GNU find: no -printf, or output that isn't what -printf writes.
    NotGnuFind,
    /// The connection or the command failed.
    Failed(String),
}

/// The command that lists `dir` to `depth` levels; `dir` single-quoted for the server's
/// shell. None for a folder that isn't an absolute path (find would read `-x` as an
/// option).
pub fn find_command(dir: &str, depth: u32) -> Option<String> {
    if !dir.starts_with('/') || depth == 0 {
        return None;
    }
    let quoted = format!("'{}'", dir.replace('\'', r"'\''"));
    Some(format!(
        r"find {quoted} -mindepth 1 -maxdepth {depth} -printf '%y\t%Y\t%s\t%T@\t%P\0'"
    ))
}

/// find's `-printf '%y\t%s\t%T@\t%P\0'` output as records; None when it isn't that.
pub fn parse_printf_records(output: &[u8]) -> Option<Vec<EntryRecord>> {
    if output.is_empty() {
        return Some(Vec::new());
    }
    // Every record ends in NUL: output that doesn't isn't -printf's.
    let body = output.strip_suffix(b"\0")?;
    body.split(|&b| b == 0)
        .map(|record| {
            let text = std::str::from_utf8(record).ok()?;
            let mut fields = text.splitn(5, '\t');
            let one = |field: &str| {
                let mut chars = field.chars();
                chars.next().filter(|_| chars.next().is_none())
            };
            let kind = one(fields.next()?)?;
            let target = one(fields.next()?)?;
            let size = fields.next()?.parse().ok()?;
            let modified_secs: f64 = fields.next()?.parse().ok()?;
            let path = fields.next()?;
            (!path.is_empty() && modified_secs.is_finite()).then(|| EntryRecord {
                kind,
                target,
                size,
                modified_secs,
                path: path.to_owned(),
            })
        })
        .collect()
}

/// 1601 to 1970 in FILETIME's 100 ns steps.
const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

/// A record as a listing's entry: its name, folder or file, size and modified time.
pub fn raw_entry(record: &EntryRecord) -> RawEntry {
    let modified = UNIX_EPOCH_FILETIME + (record.modified_secs * 10_000_000.0).round() as i64;
    let is_dir = record.target == 'd';
    let is_link = record.kind == 'l';
    let mut attributes = if is_dir {
        files_win::FILE_ATTRIBUTE_DIRECTORY
    } else {
        0
    };
    // A link, as SFTP's listing marks one: a reparse point a walk doesn't follow.
    if is_link {
        attributes |= FILE_ATTRIBUTE_REPARSE_POINT;
    }
    RawEntry {
        name: record.path.encode_utf16().collect(),
        attributes,
        size: if is_dir { 0 } else { record.size },
        created: 0,
        modified,
        accessed: 0,
        file_id: 0,
        reparse_tag: if is_link { SYMLINK_TAG } else { 0 },
    }
}

/// FILE_ATTRIBUTE_REPARSE_POINT.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// IO_REPARSE_TAG_SYMLINK.
const SYMLINK_TAG: u32 = 0xA000_000C;

/// The most find may print for one folder (about 800,000 entries): a server sending more
/// is cut off and the folder goes to the SFTP walk, which caps listings as local ones are.
const OUTPUT_MAX: usize = 64 << 20;
/// How long find may take before the folder goes to the SFTP walk instead.
const FIND_WITHIN: std::time::Duration = std::time::Duration::from_secs(120);

/// Lists `dir` with find over an exec channel of `session`: one round trip, then the
/// records as they stream. Anything but GNU find's records, exit 0, is a fall back.
pub async fn remote_find(
    session: &SshSession,
    dir: &str,
    depth: u32,
) -> Result<Vec<EntryRecord>, Fallback> {
    let command = find_command(dir, depth)
        .ok_or_else(|| Fallback::Failed(format!("{dir} isn't a full path on the server")))?;
    let failed = |e: russh::Error| Fallback::Failed(e.to_string());
    let run = async {
        let mut channel = session
            .handle
            .channel_open_session()
            .await
            .map_err(failed)?;
        channel
            .exec(true, command.as_bytes())
            .await
            .map_err(failed)?;
        let mut output = Vec::new();
        let mut code = None;
        while let Some(message) = channel.wait().await {
            match message {
                russh::ChannelMsg::Failure => return Err(Fallback::ExecRefused),
                russh::ChannelMsg::Data { data } => {
                    output.extend_from_slice(&data);
                    if output.len() > OUTPUT_MAX {
                        let _ = channel.close().await;
                        return Err(Fallback::Failed("find printed too much".into()));
                    }
                }
                russh::ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                russh::ChannelMsg::Close => break,
                _ => {}
            }
        }
        // No exit 0 (no -printf, an unreadable folder) or output -printf doesn't write.
        match code {
            Some(0) => parse_printf_records(&output).ok_or(Fallback::NotGnuFind),
            _ => Err(Fallback::NotGnuFind),
        }
    };
    tokio::time::timeout(FIND_WITHIN, run)
        .await
        .unwrap_or_else(|_| Err(Fallback::Failed("find took too long".into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: char, target: char, size: u64, secs: f64, path: &str) -> EntryRecord {
        EntryRecord {
            kind,
            target,
            size,
            modified_secs: secs,
            path: path.into(),
        }
    }

    #[test]
    fn parses_printf_records() {
        let output = b"d\td\t4096\t1704067200.5000000000\tsrc\0\
f\tf\t12\t1704067201.0000000000\tnotes one.txt\0\
l\td\t7\t1704067202.2500000000\tlatest\0";
        let records = parse_printf_records(output).unwrap();
        assert_eq!(
            records,
            [
                record('d', 'd', 4096, 1_704_067_200.5, "src"),
                record('f', 'f', 12, 1_704_067_201.0, "notes one.txt"),
                record('l', 'd', 7, 1_704_067_202.25, "latest"),
            ]
        );
        // A name with a tab or a newline in it stays whole: records end at NUL.
        let odd = parse_printf_records(b"f\tf\t1\t0.0\ta\tb\nc\0").unwrap();
        assert_eq!(odd[0].path, "a\tb\nc");
        // Nothing at all is an empty folder.
        assert_eq!(parse_printf_records(b""), Some(Vec::new()));
        // What BusyBox or BSD find prints instead isn't records.
        assert_eq!(parse_printf_records(b"find: unrecognized: -printf\n"), None);
        assert_eq!(parse_printf_records(b"%y\t%Y\t%s\t%T@\t%P\0"), None);
    }

    #[test]
    fn records_become_entries() {
        let folder = raw_entry(&record('d', 'd', 4096, 0.0, "src"));
        assert_eq!(String::from_utf16_lossy(&folder.name), "src");
        assert_ne!(folder.attributes & files_win::FILE_ATTRIBUTE_DIRECTORY, 0);
        let file = raw_entry(&record('f', 'f', 12, 1.5, "a.txt"));
        assert_eq!(file.attributes & files_win::FILE_ATTRIBUTE_DIRECTORY, 0);
        assert_eq!(file.size, 12);
        // FILETIME: 100 ns steps since 1601.
        assert_eq!(file.modified, 116_444_736_000_000_000 + 15_000_000);
        // A link to a folder opens like one and is marked a link, as SFTP's listing has it.
        let link = raw_entry(&record('l', 'd', 7, 0.0, "latest"));
        assert_ne!(link.attributes & files_win::FILE_ATTRIBUTE_DIRECTORY, 0);
        assert_ne!(link.attributes & 0x400, 0, "a reparse point");
        assert_eq!(link.reparse_tag, 0xA000_000C, "a symbolic link's tag");
    }

    #[test]
    fn the_command_quotes_the_folder_and_refuses_relative_ones() {
        assert_eq!(
            find_command("/home/u/it's here", 1).as_deref(),
            Some(
                r"find '/home/u/it'\''s here' -mindepth 1 -maxdepth 1 -printf '%y\t%Y\t%s\t%T@\t%P\0'"
            )
        );
        assert_eq!(find_command("-delete", 1), None);
        assert_eq!(find_command("relative", 1), None);
        assert_eq!(find_command("/x", 0), None, "depth 0 lists nothing");
    }
}
