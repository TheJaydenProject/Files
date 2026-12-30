//! Shell integration's marks (DESIGN 7.8): `ESC ] 7766 ; <token> ; <kind> [; <args>] ESC \`,
//! args percent-encoded. Only marks carrying this session's token count, so a program
//! that prints something like a mark can never pass for the shell.

/// What the shell's integration script says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// The script is running; true when PSReadLine is there (the hidden chords need it).
    Ready(bool),
    /// At a prompt, the shell is in this folder...
    WhereFs(String),
    /// ...or somewhere that isn't one (`HKCU:\`).
    WhereOther(String),
    Prompt,
    /// A line was accepted: a command runs.
    Run,
    Went(String),
    GoErr(String, String),
    Ran(String),
    Refused(String),
    /// The typed line and the cursor in it.
    Line(String, u32),
    /// A chord came with no payload to act on.
    None,
}

/// What a mark split between two reads leaves for the next.
#[derive(Debug, Default)]
pub struct MarkParser {
    carry: Vec<u8>,
}

/// How a mark starts.
const INTRO: &[u8] = b"\x1b]7766;";
/// A mark longer than this isn't one: what was kept of it is dropped.
const CARRY_MAX: usize = 64 << 10;

/// Where the mark whose body starts at `body` ends: the end of its body and the length
/// of its terminator (`ESC \` or BEL); `Err(at)` when an ESC at `at` starts something
/// else first; `Ok(None)` when the chunk ends before either.
fn mark_end(data: &[u8], body: usize) -> Result<Option<(usize, usize)>, usize> {
    let mut at = body;
    while at < data.len() {
        match data[at] {
            0x07 => return Ok(Some((at, 1))),
            0x1b => match data.get(at + 1) {
                Some(b'\\') => return Ok(Some((at, 2))),
                Some(_) => return Err(at),
                None => return Ok(None),
            },
            _ => at += 1,
        }
    }
    Ok(None)
}

/// `%XX` escapes back to the text they stand for.
fn percent_decoded(field: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(field.len());
    let mut at = 0;
    while at < field.len() {
        if field[at] == b'%' {
            let hex = std::str::from_utf8(field.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(field[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The mark a body (`<token>;<kind>[;<args>]`) stands for, when it carries `token`.
fn mark_of(body: &[u8], token: &str) -> Option<Mark> {
    let mut fields = body.split(|&b| b == b';');
    if fields.next()? != token.as_bytes() {
        return None;
    }
    let kind = fields.next()?;
    let args: Vec<String> = fields.map(percent_decoded).collect::<Option<_>>()?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match (kind, args.as_slice()) {
        (b"ready", [readline]) => Mark::Ready(*readline == "1"),
        (b"where", ["fs", path]) => Mark::WhereFs((*path).to_owned()),
        (b"where", ["other", text]) => Mark::WhereOther((*text).to_owned()),
        (b"prompt", []) => Mark::Prompt,
        (b"run", []) => Mark::Run,
        (b"went", [path]) => Mark::Went((*path).to_owned()),
        (b"goerr", [path, message]) => Mark::GoErr((*path).to_owned(), (*message).to_owned()),
        (b"ran", [line]) => Mark::Ran((*line).to_owned()),
        (b"refused", [line]) => Mark::Refused((*line).to_owned()),
        (b"line", [text, cursor]) => Mark::Line((*text).to_owned(), cursor.parse().ok()?),
        (b"none", []) => Mark::None,
        _ => return None,
    })
}

/// The marks in `chunk` (with what an earlier chunk left in `state`) that carry `token`.
/// Marks without it, malformed ones, and kinds the script never writes are skipped.
pub fn parse_marks(chunk: &[u8], token: &str, state: &mut MarkParser) -> Vec<Mark> {
    let mut data = std::mem::take(&mut state.carry);
    data.extend_from_slice(chunk);
    let mut marks = Vec::new();
    let mut at = 0;
    while let Some(found) = data[at..].windows(INTRO.len()).position(|w| w == INTRO) {
        let start = at + found;
        let body = start + INTRO.len();
        match mark_end(&data, body) {
            Ok(Some((end, terminator))) => {
                marks.extend(mark_of(&data[body..end], token));
                at = end + terminator;
            }
            // Something else began inside it: it was never a mark; look on from there.
            Err(other) => at = other,
            Ok(None) => {
                if data.len() - start <= CARRY_MAX {
                    state.carry = data[start..].to_vec();
                }
                return marks;
            }
        }
    }
    // The chunk may end partway into a mark's start.
    let rest = &data[at..];
    let kept = (1..INTRO.len().min(rest.len() + 1))
        .rev()
        .find(|&n| rest.ends_with(&INTRO[..n]))
        .unwrap_or(0);
    state.carry = rest[rest.len() - kept..].to_vec();
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "5ec2e7";

    fn mark(fields: &str) -> String {
        format!("\x1b]7766;{TOKEN};{fields}\x1b\\")
    }

    fn every_kind() -> (String, Vec<Mark>) {
        let text = [
            "ready;1",
            r"where;fs;C%3A%5CUsers%5Csomeone%5Cmy%20files",
            r"where;other;HKCU%3A%5C",
            "prompt",
            "run",
            r"went;C%3A%5Cnew",
            r"goerr;C%3A%5Cgone;Cannot%20find%20path%20%27C%3A%5Cgone%27",
            "ran;echo%20hi",
            "refused;echo%20hi",
            "line;dir%20a%3Bb;5",
            "none",
        ]
        .map(mark)
        .join("plain output between\r\n");
        let marks = vec![
            Mark::Ready(true),
            Mark::WhereFs(r"C:\Users\someone\my files".into()),
            Mark::WhereOther(r"HKCU:\".into()),
            Mark::Prompt,
            Mark::Run,
            Mark::Went(r"C:\new".into()),
            Mark::GoErr(r"C:\gone".into(), r"Cannot find path 'C:\gone'".into()),
            Mark::Ran("echo hi".into()),
            Mark::Refused("echo hi".into()),
            Mark::Line("dir a;b".into(), 5),
            Mark::None,
        ];
        (text, marks)
    }

    #[test]
    fn parses_each_mark_kind() {
        let (text, marks) = every_kind();
        let mut state = MarkParser::default();
        assert_eq!(parse_marks(text.as_bytes(), TOKEN, &mut state), marks);
        // BEL ends a mark too, as many shells write it; ready;0 is no PSReadLine.
        let bel = format!("\x1b]7766;{TOKEN};ready;0\x07");
        assert_eq!(
            parse_marks(bel.as_bytes(), TOKEN, &mut state),
            [Mark::Ready(false)]
        );
    }

    #[test]
    fn spoofed_marks_without_token_are_ignored() {
        let mut state = MarkParser::default();
        let spoofs = [
            "\x1b]7766;went;C%3A%5Cevil\x1b\\".to_owned(),
            "\x1b]7766;wrongtoken;went;C%3A%5Cevil\x1b\\".to_owned(),
            format!("\x1b]7766;{TOKEN}x;went;C%3A%5Cevil\x1b\\"),
            format!("\x1b]7766;x{TOKEN};ran;rm\x1b\\"),
            // The right token, but a kind or arguments the script never writes.
            mark("run-this;del%20*"),
            mark("line;abc;not-a-number"),
            mark("went"),
        ];
        for spoof in &spoofs {
            assert_eq!(
                parse_marks(spoof.as_bytes(), TOKEN, &mut state),
                [],
                "{spoof:?}"
            );
        }
        // An opened mark that never ends doesn't swallow the real one after it.
        let stuck = format!("\x1b]7766;{TOKEN};went;C%3A%5Cbad{}", mark("prompt"));
        assert_eq!(
            parse_marks(stuck.as_bytes(), TOKEN, &mut state),
            [Mark::Prompt]
        );
    }

    #[test]
    fn marks_split_across_chunks_are_reassembled() {
        let (text, marks) = every_kind();
        let bytes = text.as_bytes();
        for at in 0..=bytes.len() {
            let mut state = MarkParser::default();
            let mut found = parse_marks(&bytes[..at], TOKEN, &mut state);
            found.extend(parse_marks(&bytes[at..], TOKEN, &mut state));
            assert_eq!(found, marks, "split at {at}");
        }
        // Byte by byte, too.
        let mut state = MarkParser::default();
        let found: Vec<Mark> = bytes
            .iter()
            .flat_map(|b| parse_marks(std::slice::from_ref(b), TOKEN, &mut state))
            .collect();
        assert_eq!(found, marks);
    }
}
