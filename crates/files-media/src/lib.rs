//! Pictures for the viewer (DESIGN FR-11): which kinds the window shows itself, which
//! go through WIC first, and that transcode.
#![forbid(unsafe_code)]

mod book_meta;
mod image;
mod pdf_thumb;
mod wic;

pub use book_meta::{BookMeta, book_metadata};
pub use image::{
    is_cmyk_jpeg, is_picture, needs_transcode, needs_transcode_file, picture_extensions,
    shows_natively,
};
pub use pdf_thumb::pdf_first_page_png;
pub use wic::{MediaError, transcode_to_png};
