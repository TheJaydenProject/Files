//! Pictures for the viewer (DESIGN FR-11): which kinds the window shows itself, which
//! go through WIC first, and that transcode. Captures (FR-16): frames, PNG files and the
//! clipboard's picture.
#![forbid(unsafe_code)]

mod book_meta;
mod frame;
mod gif_writer;
mod image;
mod keyframes;
mod pdf_thumb;
mod plan;
mod png;
#[cfg(test)]
mod test_media;
mod trim;
mod wic;

pub use book_meta::{BookMeta, book_metadata};
pub use frame::Frame;
pub use gif_writer::{GifToMp4, GifWriter, gif_to_mp4, mp4_to_gif, offers_mp4};
pub use image::{
    is_cmyk_jpeg, is_picture, needs_transcode, needs_transcode_file, picture_extensions,
    shows_natively,
};
pub use keyframes::{IndexedPicture, Keyframe, Mp4Index, keyframes, read_index};
pub use pdf_thumb::pdf_first_page_png;
pub use plan::{GIF_MAX_FPS, LARGEST_SIDE, RecordingPlan, SourceSize, gif_fps, plan};
pub use png::{clipboard_bitmap, encode_png};
pub use trim::{TrimOutcome, clock_text, filmstrip, trim, trim_problem};
pub use wic::{MediaError, transcode_to_png};
