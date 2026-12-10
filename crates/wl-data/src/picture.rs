//! Location pictures.
//!
//! Each picture is two archive entries with the same name: a 609-byte
//! Huffman tree (type 7) and the picture data (type 6):
//!
//! ```text
//! tree:  0x000 [32]   bitmask: entry is a leaf when taking bit 0
//!        0x020 [256]  bit-0 branch targets / leaf symbols
//!        0x120 [32]   bitmask: entry is a leaf when taking bit 1
//!        0x140 [256]  bit-1 branch targets / leaf symbols
//!        0x240 u8     RLE escape symbol
//! data:  0x04  [16] u16 LE  palette, 0x0RGB with 3 bits per channel
//!        0x24  u16    width
//!        0x26  u16    height
//!        0x2a  u16    bitstream length in bytes
//!        0x2c  …      bitstream, MSB first
//!        end   u32    0x00005ed0 for a still picture; anything else means
//!                     animation data follows the bitstream
//! ```
//!
//! Each decoded symbol is one byte holding two 4-bit pixels (low nibble
//! first). Runs are coded as `escape, count-4, symbol`; `escape, 0xff` is a
//! literal escape byte. Finally every row is XORed with the row above.
//!
//! Format as documented by dMagnetic's `gfxloader_gfx4` (BSD-2). The
//! animation data is described in [`crate::animation`].

use crate::Error;
use crate::archive::{Archive, Entry, Kind, read_u16, read_u32};

const TREE_LEN: usize = 609;
const STILL_MAGIC: u32 = 0x0000_5ed0;

/// A decoded picture: palette indices plus a 24-bit RGB palette.
#[derive(Debug, Clone)]
pub struct Picture {
    pub name: String,
    pub width: usize,
    pub height: usize,
    /// One palette index (0–15) per pixel, row by row.
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 16],
    /// True when animation data follows the still frame.
    pub animated: bool,
    /// The animation, for VGA pictures that have one.
    pub animation: Option<crate::animation::Animation>,
}

impl Picture {
    /// The picture as packed RGB bytes, 3 per pixel.
    pub fn to_rgb(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&p| self.palette[p as usize & 15])
            .collect()
    }
}

/// Every picture in the archive, as (data entry, tree entry) pairs.
///
/// The tree normally sits directly after its data, which also tells apart
/// pictures that share a name; failing that, the first tree with the same
/// name is used.
pub fn picture_entries(archive: &Archive) -> Vec<(&Entry, &Entry)> {
    let trees: Vec<&Entry> = archive
        .entries()
        .iter()
        .filter(|e| e.kind == Kind::PictureTree)
        .collect();
    archive
        .entries()
        .iter()
        .filter(|e| e.kind == Kind::Picture)
        .filter_map(|data| {
            let tree = trees
                .iter()
                .find(|t| t.offset == data.offset + data.len && t.name == data.name)
                .or_else(|| {
                    trees
                        .iter()
                        .find(|t| t.name.eq_ignore_ascii_case(&data.name))
                })?;
            Some((data, *tree))
        })
        .collect()
}

/// Which of the MS-DOS release's two sets of pictures to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Set {
    /// 16 colours of 512, chosen per picture; some pictures are animated.
    /// The same pictures as the Amiga and Atari ST releases. Named in
    /// lower case ("bank"); the still versions of some animated ones in
    /// capitals ("CATTER").
    #[default]
    Vga,
    /// The 16 fixed EGA colours, no animations. Named with a capital
    /// ("Bank"). A few pictures have no EGA version: the VGA one is shown.
    Ega,
}

/// Load the picture of this name from the VGA set: the entry of exactly
/// this name, else the first of any case.
pub fn load(archive: &Archive, name: &str) -> Result<Picture, Error> {
    load_from(archive, name, Set::Vga)
}

/// Load the picture of this name from `set`.
pub fn load_from(archive: &Archive, name: &str, set: Set) -> Result<Picture, Error> {
    let entries = picture_entries(archive);
    let ega_name = capitalised(name);
    let ega = || {
        entries
            .iter()
            .find(|(d, _)| d.name == ega_name && d.name != name.to_uppercase())
    };
    let vga = || {
        entries
            .iter()
            .find(|(d, _)| d.name == name)
            .or_else(|| entries.iter().find(|(d, _)| d.name.eq_ignore_ascii_case(name)))
    };
    let found = match set {
        Set::Ega => ega().or_else(vga),
        Set::Vga => vga(),
    };
    let (data, tree) = found.ok_or_else(|| Error::Missing(format!("picture {name}")))?;
    decode(&data.name, archive.bytes(tree), archive.bytes(data))
}

/// "bank" → "Bank".
fn capitalised(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub fn decode(name: &str, tree: &[u8], data: &[u8]) -> Result<Picture, Error> {
    let bad = |what: &str| Error::Format(format!("picture {name}: {what}"));
    if tree.len() < TREE_LEN {
        return Err(bad("tree too short"));
    }
    if data.len() < 0x2c {
        return Err(bad("header too short"));
    }

    let mut palette = [[0u8; 3]; 16];
    for (i, rgb) in palette.iter_mut().enumerate() {
        let v = read_u16(data, 4 + i * 2).unwrap();
        let scale = |c: u16| ((c & 7) as u32 * 255 / 7) as u8;
        *rgb = [scale(v >> 8), scale(v >> 4), scale(v)];
    }
    let width = read_u16(data, 0x24).unwrap() as usize;
    let height = read_u16(data, 0x26).unwrap() as usize;
    let stream_len = read_u16(data, 0x2a).unwrap() as usize;
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return Err(bad(&format!("implausible size {width}x{height}")));
    }
    let stream = data
        .get(0x2c..)
        .map(|s| &s[..stream_len.min(s.len())])
        .ok_or_else(|| bad("no bitstream"))?;
    let animated = read_u32(data, data.len() - 4) != Some(STILL_MAGIC);

    let pixels = unpack(tree, stream, width, height).map_err(|got| {
        bad(&format!(
            "bitstream ended after {got} of {} pixels",
            width * height
        ))
    })?;
    let animation = if animated {
        let tail = data.get(0x2c + stream_len..).unwrap_or(&[]);
        Some(crate::animation::Animation::parse(tree, tail).map_err(|e| bad(&e))?)
    } else {
        None
    };

    Ok(Picture {
        name: name.to_string(),
        width,
        height,
        pixels,
        palette,
        animated,
        animation,
    })
}

/// Decode one Huffman/RLE/XOR coded image of `width` × `height` pixels.
/// On a short stream, the error is the number of pixels decoded.
pub(crate) fn unpack(
    tree: &[u8],
    stream: &[u8],
    width: usize,
    height: usize,
) -> Result<Vec<u8>, usize> {
    let escape = tree[0x240];
    let total = width * height;
    let mut pixels = Vec::with_capacity(total);
    let mut node = 0usize;
    let mut rle = Rle::Normal;

    'stream: for &byte in stream {
        for bit in (0..8).rev() {
            let one = byte >> bit & 1 == 1;
            let (mask_at, table_at) = if one { (0x120, 0x140) } else { (0x000, 0x020) };
            let is_leaf = tree[mask_at + node / 8] & (0x80 >> (node % 8)) != 0;
            let value = tree[table_at + node];
            if !is_leaf {
                node = value as usize;
                continue;
            }
            node = 0;

            let (symbol, repeat) = match rle {
                Rle::Normal if value == escape => {
                    rle = Rle::Count;
                    continue;
                }
                Rle::Normal => (value, 1),
                Rle::Count if value == 0xff => {
                    rle = Rle::Normal;
                    (escape, 1)
                }
                Rle::Count => {
                    rle = Rle::Symbol(value as usize + 4);
                    continue;
                }
                Rle::Symbol(n) => {
                    rle = Rle::Normal;
                    (value, n)
                }
            };
            for _ in 0..repeat {
                // Low nibble is the left pixel. On odd widths the high
                // nibble of the last byte in a row is dropped.
                pixels.push(symbol & 0xf);
                if pixels.len() % width != 0 {
                    pixels.push(symbol >> 4);
                }
                if pixels.len() >= total {
                    break 'stream;
                }
            }
        }
    }
    if pixels.len() < total {
        return Err(pixels.len());
    }
    pixels.truncate(total);
    for i in width..total {
        pixels[i] ^= pixels[i - width];
    }
    Ok(pixels)
}

#[derive(Clone, Copy)]
enum Rle {
    Normal,
    Count,
    Symbol(usize),
}
