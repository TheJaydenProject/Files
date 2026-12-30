#![forbid(unsafe_code)]
//! Text for the editor (DESIGN 6.2, FR-14): encodings found and kept byte for byte, line
//! endings, and an index of a file too big to edit so its lines can still be read.

mod compare;
mod copy_as;
mod document;
mod encoding;
mod eol_indent;
mod inspector;
mod json_index;
mod line_index;
mod names;
mod pictures;
mod piece_table;
mod recognize;

pub use compare::next_difference;
pub use copy_as::{CopyAs, copy_as};
pub use document::{OpenedText, editing_limit, open_text, open_text_as, prepare_save};
pub use encoding::{Detected, EncodeError, decode, detect, encode, encoding_named};
pub use eol_indent::{Eol, Indent, convert_indent, detect_eol, detect_indent};
pub use inspector::{Inspection, inspect};
pub use json_index::{JsonIndex, JsonKind, NodeId, NodeView, ROOT};
pub use line_index::LineIndex;
pub use names::is_text_name;
pub use pictures::{FoundPicture, find_pictures, picture_label};
pub use piece_table::{EditRefused, PieceTable};
pub use recognize::recognize;
