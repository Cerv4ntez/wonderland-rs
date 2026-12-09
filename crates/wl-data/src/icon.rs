//! One-bit icons (archive type 5).
//!
//! ```text
//! 0x00 u16 LE  width in pixels (0 in a few entries: use the row stride)
//! 0x02 u16 LE  height
//! 0x04 u16 LE  bitmap length in bytes
//! 0x06 …       rows, each padded to whole bytes, least significant bit
//!              first; a set bit is ink (black on the original screen)
//! ```
//!
//! Groups seen in Wonderland:
//! - `I…` (`Ipen`, `Igauge`, …): 32×32 desktop icons
//! - `ic<n>`: 24×24 object icons, `n` being the game's object number
//! - `map<n>`: 24×24 tiles used to draw locations on the map
//! - `cpass`: the 85×85 compass rose

use crate::Error;
use crate::archive::{Archive, Kind, read_u16};

#[derive(Debug, Clone)]
pub struct Bitmap {
    pub name: String,
    pub width: usize,
    pub height: usize,
    /// One bool per pixel, row by row; `true` is ink.
    pub ink: Vec<bool>,
}

impl Bitmap {
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.ink[y * self.width + x]
    }
}

pub fn decode(name: &str, data: &[u8]) -> Result<Bitmap, Error> {
    let bad = |what: &str| Error::Format(format!("icon {name}: {what}"));
    let (Some(w), Some(height), Some(len)) =
        (read_u16(data, 0), read_u16(data, 2), read_u16(data, 4))
    else {
        return Err(bad("header too short"));
    };
    let (height, len) = (height as usize, len as usize);
    if height == 0 || len == 0 || len % height != 0 {
        return Err(bad(&format!("odd size: {len} bytes for {height} rows")));
    }
    let stride = len / height;
    let width = if w == 0 { stride * 8 } else { w as usize };
    if width > stride * 8 {
        return Err(bad(&format!("width {width} exceeds row stride {stride}")));
    }
    let rows = data
        .get(6..6 + len)
        .ok_or_else(|| bad("bitmap truncated"))?;
    let ink = (0..height)
        .flat_map(|y| (0..width).map(move |x| rows[y * stride + x / 8] >> (x % 8) & 1 == 1))
        .collect();
    Ok(Bitmap {
        name: name.to_string(),
        width,
        height,
        ink,
    })
}

/// Load the icon with this name.
pub fn load(archive: &Archive, name: &str) -> Result<Bitmap, Error> {
    let e = archive
        .find(Kind::Icon, name)
        .next()
        .ok_or_else(|| Error::Missing(format!("icon {name}")))?;
    decode(&e.name, archive.bytes(e))
}

/// The icon shown in the item list for a game object, if it has one.
pub fn object_icon(archive: &Archive, object: u16) -> Option<Bitmap> {
    load(archive, &format!("ic{object}")).ok()
}
