#![forbid(unsafe_code)]
//! Text for the editor (DESIGN 6.2, FR-14): encodings found and kept byte for byte, line
//! endings, and an index of a file too big to edit so its lines can still be read.

mod document;
mod encoding;
mod eol_indent;
mod line_index;
mod names;

pub use document::{OpenedText, open_text, prepare_save};
pub use encoding::{Detected, EncodeError, decode, detect, encode, encoding_named};
pub use eol_indent::{Eol, detect_eol};
pub use line_index::LineIndex;
pub use names::is_text_name;
