//! Big remote folders listed with one command over SSH (B-31, DESIGN 12 "What breaks
//! first"): find on an exec channel is one round trip and a stream, where SFTP's READDIR
//! takes one round trip per hundred names.
//!
//! No folder name ever goes into a command's text (13A review A-C1): sshd runs the text
//! with the person's login shell, and fish, cmd.exe and PowerShell quote differently from
//! sh, so a name in it could run as a command. Instead, once a connection, a constant
//! probe proves a POSIX sh and GNU find; then a constant command takes the folder on
//! stdin, NUL-terminated, and xargs hands it to find as an argument no shell parses.
//! Anything else goes back to the SFTP walk.

use std::time::{Duration, Instant};

use files_win::RawEntry;

use crate::SshSession;

/// The probe: a word sh's quoting turns into `a'b\`, then a folder's type through
/// -printf. Only a POSIX sh with GNU find answers exactly PROBE_ANSWER.
pub const PROBE_COMMAND: &str = r"printf '%s\0' 'a'\''b\' && find / -maxdepth 0 -printf '%y\0'";
pub const PROBE_ANSWER: &[u8] = b"a'b\\\0d\0";

/// The listing: the folder comes on stdin, NUL-terminated, and reaches find as `$1`. -H
/// follows the folder itself when it is a link (review A-I1); -mindepth 0 prints its own
/// record first (an empty %P), which a listing must hold.
pub const LIST_COMMAND: &str = r#"xargs -0 sh -c 'exec find -H "$1" -mindepth 0 -maxdepth 1 -printf "%y\t%Y\t%s\t%T@\t%P\0"' sh"#;

/// One record of find's output: the entry's type (`d`, `f`, `l`, ...), the type a link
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

/// Why find isn't used. The first four turn it off for the connection; Failed sends only
/// that folder to the SFTP walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fallback {
    /// The server doesn't run commands for this sign-in.
    ExecRefused,
    /// The probe's answer wasn't exact: the login shell isn't sh, or find isn't GNU find.
    NotGnuFind,
    /// Nothing came back in time (a key forced to sftp-server takes the command and waits).
    TooSlow,
    /// More came back than Files reads.
    TooBig,
    /// This folder: an unreadable folder, a vanished entry, a name that isn't UTF-8, or an
    /// answer without the folder's own record.
    Failed(String),
}

impl Fallback {
    /// Whether find stays off for the rest of the connection.
    pub fn is_for_the_connection(&self) -> bool {
        !matches!(self, Fallback::Failed(_))
    }
}

/// The probe's answer: exactly PROBE_ANSWER, exit 0.
pub fn probe_passes(output: &[u8], exit: Option<u32>) -> bool {
    exit == Some(0) && output == PROBE_ANSWER
}

/// The listing's answer as the folder's entries: the folder's own record first (an
/// empty path, a folder), then its entries. None when it isn't that.
pub fn parse_listing(output: &[u8]) -> Option<Vec<EntryRecord>> {
    // Every record ends in NUL: output that doesn't isn't -printf's.
    let body = output.strip_suffix(b"\0")?;
    let mut records = body.split(|&b| b == 0).map(parse_record);
    let own = records.next()??;
    if !own.path.is_empty() || own.target != 'd' {
        return None;
    }
    records
        .map(|record| record.filter(|r| !r.path.is_empty()))
        .collect()
}

fn parse_record(record: &[u8]) -> Option<EntryRecord> {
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
    modified_secs.is_finite().then(|| EntryRecord {
        kind,
        target,
        size,
        modified_secs,
        path: path.to_owned(),
    })
}

/// 1601 to 1970 in FILETIME's 100 ns steps.
const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

/// A record as a listing's entry: its name, folder or file, size and modified time.
pub fn raw_entry(record: &EntryRecord) -> RawEntry {
    // A lying server's time stays in range (X17): the cast saturates, the add too, and
    // nothing lands before 1601.
    let ticks = (record.modified_secs * 10_000_000.0).round() as i64;
    let modified = UNIX_EPOCH_FILETIME.saturating_add(ticks).max(0);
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

/// The most a listing may print (about 800,000 entries); a server sending more is cut off.
const OUTPUT_MAX: usize = 64 << 20;
/// How long the probe's first byte may take: a real server answers in well under this,
/// and a key forced to sftp-server never answers at all (review A-I2). Only the probe's:
/// a big folder on a slow disk may take longer before find prints anything (Y6).
const FIRST_BYTE_WITHIN: Duration = Duration::from_secs(5);
/// How long the whole answer may take.
const FIND_WITHIN: Duration = Duration::from_secs(120);

/// Runs the constant probe on `session`; Ok when a POSIX sh with GNU find answered.
pub async fn probe_find(session: &SshSession) -> Result<(), Fallback> {
    let (output, exit) = run(session, PROBE_COMMAND, None, Some(FIRST_BYTE_WITHIN)).await?;
    if probe_passes(&output, exit) {
        Ok(())
    } else {
        Err(Fallback::NotGnuFind)
    }
}

/// Lists `dir` (an absolute path; check the connection with probe_find first) with the
/// constant command, `dir` sent on stdin: one round trip, then the records as they stream.
pub async fn remote_find(session: &SshSession, dir: &str) -> Result<Vec<EntryRecord>, Fallback> {
    // find would read a name starting with `-` as an option; a full path never does.
    if !dir.starts_with('/') {
        return Err(Fallback::Failed(format!(
            "{dir} isn't a full path on the server"
        )));
    }
    let mut stdin = dir.as_bytes().to_vec();
    stdin.push(0);
    let (output, exit) = run(session, LIST_COMMAND, Some(&stdin), None).await?;
    if exit != Some(0) {
        return Err(Fallback::Failed(format!("find ended with {exit:?}")));
    }
    parse_listing(&output)
        .ok_or_else(|| Fallback::Failed("find's answer didn't hold the folder's own record".into()))
}

/// Runs `command` on an exec channel, writing `stdin` (then its end) when given: what it
/// printed and its exit code. Its first byte must come within `first_byte_within` when
/// given; the whole answer within FIND_WITHIN.
async fn run(
    session: &SshSession,
    command: &str,
    stdin: Option<&[u8]>,
    first_byte_within: Option<Duration>,
) -> Result<(Vec<u8>, Option<u32>), Fallback> {
    let failed = |e: russh::Error| Fallback::Failed(e.to_string());
    let started = Instant::now();
    let mut channel = session
        .handle
        .channel_open_session()
        .await
        .map_err(failed)?;
    channel
        .exec(true, command.as_bytes())
        .await
        .map_err(failed)?;
    if let Some(stdin) = stdin {
        channel.data(stdin).await.map_err(failed)?;
        channel.eof().await.map_err(failed)?;
    }
    let mut output = Vec::new();
    let mut exit = None;
    let mut heard = false;
    loop {
        let limit = match first_byte_within {
            Some(first) if !heard => first,
            _ => FIND_WITHIN,
        };
        let Some(left) = limit.checked_sub(started.elapsed()) else {
            let _ = channel.close().await;
            return Err(Fallback::TooSlow);
        };
        let Ok(message) = tokio::time::timeout(left, channel.wait()).await else {
            let _ = channel.close().await;
            return Err(Fallback::TooSlow);
        };
        let Some(message) = message else {
            break;
        };
        match message {
            russh::ChannelMsg::Failure => return Err(Fallback::ExecRefused),
            russh::ChannelMsg::Data { data } => {
                heard = true;
                output.extend_from_slice(&data);
                if output.len() > OUTPUT_MAX {
                    let _ = channel.close().await;
                    return Err(Fallback::TooBig);
                }
            }
            russh::ChannelMsg::ExitStatus { exit_status } => {
                heard = true;
                exit = Some(exit_status);
            }
            russh::ChannelMsg::Close => break,
            _ => {}
        }
    }
    Ok((output, exit))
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
    fn a_listing_starts_with_the_folders_own_record() {
        let output = b"d\td\t4096\t1704067100.0\t\0\
d\td\t4096\t1704067200.5000000000\tsrc\0\
f\tf\t12\t1704067201.0000000000\tnotes one.txt\0\
l\td\t7\t1704067202.2500000000\tlatest\0";
        assert_eq!(
            parse_listing(output).unwrap(),
            [
                record('d', 'd', 4096, 1_704_067_200.5, "src"),
                record('f', 'f', 12, 1_704_067_201.0, "notes one.txt"),
                record('l', 'd', 7, 1_704_067_202.25, "latest"),
            ]
        );
        // An empty folder is its own record alone.
        assert_eq!(parse_listing(b"d\td\t0\t0.0\t\0"), Some(Vec::new()));
        // A name with a tab or a newline in it stays whole: records end at NUL.
        let odd = parse_listing(b"d\td\t0\t0.0\t\0f\tf\t1\t0.0\ta\tb\nc\0").unwrap();
        assert_eq!(odd[0].path, "a\tb\nc");
        // Nothing at all, no record of its own, or its own record not a folder: no listing
        // (review A-I1: an empty answer isn't an empty folder).
        assert_eq!(parse_listing(b""), None);
        assert_eq!(parse_listing(b"f\tf\t1\t0.0\ta.txt\0"), None);
        assert_eq!(parse_listing(b"f\tf\t1\t0.0\t\0"), None);
        // What BusyBox or BSD find prints instead isn't records.
        assert_eq!(parse_listing(b"find: unrecognized: -printf\n"), None);
        assert_eq!(parse_listing(b"%y\t%Y\t%s\t%T@\t%P\0"), None);
    }

    #[test]
    fn the_probe_answer_must_be_exact() {
        assert!(probe_passes(b"a'b\\\0d\0", Some(0)));
        // Exit codes and near misses: a shell that kept the backslash differently, no
        // -printf, or nothing.
        assert!(!probe_passes(b"a'b\\\0d\0", Some(1)));
        assert!(!probe_passes(b"a'b\\\0d\0", None));
        assert!(!probe_passes(b"a'b'\0d\0", Some(0)));
        assert!(!probe_passes(b"a'b\\\0", Some(0)));
        assert!(!probe_passes(b"", Some(0)));
    }

    #[test]
    fn the_commands_are_constant() {
        // No folder is ever formatted into them: both are fixed text (review A-C1).
        assert!(!LIST_COMMAND.contains("{"));
        assert!(LIST_COMMAND.starts_with("xargs -0 "));
        assert!(LIST_COMMAND.contains(r#"find -H "$1" -mindepth 0 -maxdepth 1"#));
        assert!(PROBE_COMMAND.starts_with("printf "));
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
    fn a_lying_servers_time_stays_in_range() {
        // X17 (review A-M4): 1e300 seconds passes is_finite and overflowed the add.
        let far = raw_entry(&record('f', 'f', 1, 1e300, "a.txt"));
        assert_eq!(far.modified, i64::MAX);
        let before = raw_entry(&record('f', 'f', 1, -1e300, "b.txt"));
        assert_eq!(before.modified, 0);
    }
}
