//! Readers for the data files of the MS-DOS "Magnetic Windows" release of
//! Wonderland. Nothing here contains game data; it all comes from the
//! player's own copy.

pub mod animation;
pub mod archive;
pub mod hints;
pub mod icon;
pub mod map;
pub mod picture;

pub use archive::{Archive, Entry, Kind, join_parts};
pub use icon::Bitmap;
pub use map::Map;
pub use picture::Picture;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {0}: {1}")]
    Io(PathBuf, #[source] std::io::Error),
    #[error("missing game file: {0}")]
    Missing(String),
    #[error("unexpected data: {0}")]
    Format(String),
}
