//! The messages inside a Link session (DESIGN 7.9): MessagePack, each after its length as
//! a 4-byte big-endian number. The stream of them is cut into Noise frames, so a message
//! may span frames and a frame may hold several.

use serde::{Deserialize, Serialize};

use crate::LinkError;

/// The largest message either side sends or takes: 16 MiB.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// A screen the host can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// The viewer's keyboard and mouse (DESIGN 7.9: scan codes, coordinates 0 to 65535).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputEvent {
    /// A key pressed or let go, by its scan code (set 1); `extended` for the E0 keys.
    Key {
        scan: u16,
        extended: bool,
        down: bool,
    },
    /// The pointer at (`x`, `y`), 0 to 65535 across the screen shown, with a button
    /// pressed or let go (`button` None: it only moved).
    Mouse {
        x: u16,
        y: u16,
        button: Option<MouseButton>,
        down: bool,
    },
    /// The wheel turned: 120 a notch, positive away from you (or right, `horizontal`).
    Wheel { delta: i32, horizontal: bool },
}

/// The delay details (`Ctrl+Shift+D`): each side's own numbers, once a second.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Stats {
    pub rtt_ms: u32,
    pub fps: u32,
    pub kbps: u32,
    pub encode_ms: f32,
    pub decode_ms: f32,
}

/// One message (DESIGN 7.9, with `notice`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Message {
    /// Who this side is: its computer name and, for the host, the screens it shows.
    Hello {
        name: String,
        screens: Vec<Screen>,
    },
    /// One H.264 access unit (Annex B) of `screen`, at `ts` microseconds.
    Video {
        screen: u8,
        ts: u64,
        keyframe: bool,
        #[serde(with = "serde_bytes")]
        au: Vec<u8>,
    },
    Input(InputEvent),
    /// Text for the host's clipboard (only while it lets the viewer take over).
    Clipboard {
        text: String,
    },
    /// The host's screen is blanked, or not.
    Blank {
        on: bool,
    },
    /// Host to viewer: whether the viewer may drive this PC now (`link.take_over`); the
    /// viewer sends its clipboard only while it may.
    Access {
        take_over: bool,
    },
    Stats(Stats),
    /// Something the viewer is told: why a key was refused, or that it only views.
    Notice {
        text: String,
    },
    /// The session ends, and why.
    Bye {
        reason: String,
    },
}

/// `message` with its length in front; one over 16 MiB is refused.
pub fn encode(message: &Message) -> Result<Vec<u8>, LinkError> {
    let body = rmp_serde::to_vec_named(message)
        .map_err(|e| LinkError::Protocol(format!("a message couldn't be written: {e}")))?;
    if body.len() > MAX_MESSAGE {
        return Err(too_large(body.len()));
    }
    let mut bytes = Vec::with_capacity(4 + body.len());
    bytes.extend_from_slice(&(body.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&body);
    Ok(bytes)
}

fn too_large(bytes: usize) -> LinkError {
    LinkError::Protocol(format!(
        "a message of {bytes} bytes is over the 16 MiB limit"
    ))
}

/// Messages from the bytes of a session, as they come.
#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next whole message, if it has come. A length over 16 MiB is refused as soon as
    /// it is read, before anything waits for the rest.
    #[cfg(test)]
    pub fn next(&mut self) -> Result<Option<Message>, LinkError> {
        self.next_within(MAX_MESSAGE)
    }

    /// `next`, refusing a message longer than `most` bytes as soon as its length is read
    /// (a hello before its sender is allowed in).
    pub fn next_within(&mut self, most: usize) -> Result<Option<Message>, LinkError> {
        let Some(head) = self.buffer.first_chunk::<4>() else {
            return Ok(None);
        };
        let length = u32::from_be_bytes(*head) as usize;
        if length > MAX_MESSAGE {
            return Err(too_large(length));
        }
        if length > most {
            return Err(LinkError::Protocol(format!(
                "a message of {length} bytes is longer than {most} allowed here"
            )));
        }
        let Some(body) = self.buffer.get(4..4 + length) else {
            return Ok(None);
        };
        let message = rmp_serde::from_slice(body)
            .map_err(|e| LinkError::Protocol(format!("a message couldn't be read: {e}")))?;
        self.buffer.drain(..4 + length);
        Ok(Some(message))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One of every message, as DESIGN 7.9 lists them (and notice).
    pub(crate) fn every_message() -> Vec<Message> {
        vec![
            Message::Hello {
                name: "office-pc".into(),
                screens: vec![Screen {
                    width: 1920,
                    height: 1080,
                }],
            },
            Message::Video {
                screen: 0,
                ts: 33_333,
                keyframe: true,
                au: vec![0, 0, 0, 1, 0x67, 0x42],
            },
            Message::Input(InputEvent::Key {
                scan: 0x1D,
                extended: true,
                down: true,
            }),
            Message::Input(InputEvent::Mouse {
                x: 32_768,
                y: 65_535,
                button: Some(MouseButton::Right),
                down: false,
            }),
            Message::Input(InputEvent::Mouse {
                x: 0,
                y: 1,
                button: None,
                down: false,
            }),
            Message::Input(InputEvent::Wheel {
                delta: -120,
                horizontal: false,
            }),
            Message::Clipboard {
                text: "naïve ✓ text".into(),
            },
            Message::Blank { on: true },
            Message::Access { take_over: true },
            Message::Stats(Stats {
                rtt_ms: 12,
                fps: 30,
                kbps: 6_000,
                encode_ms: 4.5,
                decode_ms: 2.25,
            }),
            Message::Notice {
                text: "Windows only takes this from the real keyboard.".into(),
            },
            Message::Bye {
                reason: "denied".into(),
            },
        ]
    }

    #[test]
    fn every_message_round_trips_length_prefixed() {
        for message in every_message() {
            let bytes = encode(&message).unwrap();
            let length = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(length, bytes.len() - 4, "{message:?}");
            let mut decoder = Decoder::default();
            decoder.push(&bytes);
            assert_eq!(decoder.next().unwrap(), Some(message));
            assert_eq!(decoder.next().unwrap(), None);
        }
    }

    #[test]
    fn video_is_sent_as_bytes_not_a_list_of_numbers() {
        // MessagePack's bin type: an access unit costs its own size, not up to twice it.
        let au = vec![0xFFu8; 10_000];
        let bytes = encode(&Message::Video {
            screen: 0,
            ts: 0,
            keyframe: false,
            au,
        })
        .unwrap();
        assert!(bytes.len() < 10_100, "{} bytes", bytes.len());
    }

    #[test]
    fn a_decoder_puts_split_messages_back_together() {
        let messages = every_message();
        let mut stream = Vec::new();
        for message in &messages {
            stream.extend(encode(message).unwrap());
        }
        let mut decoder = Decoder::default();
        let mut decoded = Vec::new();
        // Odd-sized pieces, as Noise frames cut the stream.
        for piece in stream.chunks(7) {
            decoder.push(piece);
            while let Some(message) = decoder.next().unwrap() {
                decoded.push(message);
            }
        }
        assert_eq!(decoded, messages);
    }

    #[test]
    fn a_message_over_16_mib_is_refused_both_ways() {
        let huge = Message::Clipboard {
            text: "x".repeat(MAX_MESSAGE + 1),
        };
        assert!(matches!(encode(&huge), Err(LinkError::Protocol(_))));
        // A declared length over the limit is refused before anything waits for it.
        let mut decoder = Decoder::default();
        decoder.push(&(MAX_MESSAGE as u32 + 1).to_be_bytes());
        assert!(matches!(decoder.next(), Err(LinkError::Protocol(_))));
        // Bytes that aren't a message are refused too.
        let mut decoder = Decoder::default();
        decoder.push(&[0, 0, 0, 3, 0xC1, 0xC1, 0xC1]);
        assert!(matches!(decoder.next(), Err(LinkError::Protocol(_))));
    }
}
