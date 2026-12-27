//! Framing (DESIGN §7.3): a 4-byte little-endian length, then a JSON message
//! `{"v":1,"id":<u64>,"kind":"…","body":{…}}`; frames over 16 MiB are refused.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// The message format's version: a mismatch means one side was updated.
pub const VERSION: u32 = 1;
/// The largest frame either side sends or takes.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// One message; a reply reuses its request's id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub v: u32,
    pub id: u64,
    pub kind: String,
    #[serde(default)]
    pub body: serde_json::Value,
}

fn over_the_cap(length: usize, kind: io::ErrorKind) -> io::Error {
    io::Error::new(
        kind,
        format!("a frame of {length} bytes is over the 16 MiB cap"),
    )
}

pub fn write_frame(w: &mut impl Write, message: &Message) -> io::Result<()> {
    let json = serde_json::to_vec(message).map_err(io::Error::other)?;
    if json.len() > MAX_FRAME {
        return Err(over_the_cap(json.len(), io::ErrorKind::InvalidInput));
    }
    w.write_all(&(json.len() as u32).to_le_bytes())?;
    w.write_all(&json)?;
    w.flush()
}

pub fn read_frame(r: &mut impl Read) -> io::Result<Message> {
    let mut length = [0u8; 4];
    r.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    // Checked before allocating, so a hostile length costs nothing.
    if length > MAX_FRAME {
        return Err(over_the_cap(length, io::ErrorKind::InvalidData));
    }
    let mut json = vec![0u8; length];
    r.read_exact(&mut json)?;
    serde_json::from_slice(&json).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_cap_at_16_mib() {
        let message = Message {
            v: VERSION,
            id: 42,
            kind: "makeFolder".into(),
            body: serde_json::json!({ "path": r"\\?\C:\x" }),
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &message).unwrap();
        assert_eq!(read_frame(&mut wire.as_slice()).unwrap(), message);

        // A length past the cap is refused before anything is read into memory.
        let mut huge = ((MAX_FRAME + 1) as u32).to_le_bytes().to_vec();
        huge.extend_from_slice(b"{}");
        assert!(read_frame(&mut huge.as_slice()).is_err());

        let too_big = Message {
            body: serde_json::Value::String("x".repeat(MAX_FRAME)),
            ..message
        };
        assert!(write_frame(&mut Vec::new(), &too_big).is_err());
    }
}
