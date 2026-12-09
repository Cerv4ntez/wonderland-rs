//! The Magnetic Windows resource archive.
//!
//! The MS-DOS release splits one archive across several floppy-sized files
//! (`TWO.RSC` … `EIGHT.RSC`), listed in order with their sizes in `ALL.RDF`.
//! Joined end to end they form a single byte stream:
//!
//! ```text
//! 0x00  u32 LE   offset of the directory
//! dir:  u16 LE   number of entries
//!       entries, 18 bytes each:
//!         u16   unknown (always 0 so far)
//!         u32   offset of the data in the joined stream
//!         u32   length of the data
//!         [6]   name, NUL-padded
//!         u16   resource type (see [`Kind`])
//! ```
//!
//! Layout documented by XtractMW (Magnetic, GPL-2.0+) and dMagnetic (BSD-2).

use std::fs;
use std::path::{Path, PathBuf};

use crate::Error;

/// What a directory entry holds, as far as is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// 3: map lookup tables (`mapltr`, `mapcdt`).
    MapTable,
    /// 4: data blobs: story code/text/index/dictionary, map, help text…
    Data,
    /// 5: object icons for the item list (`Ipen`, `Igauge`, …).
    Icon,
    /// 6: compressed picture bitstream with its palette and size.
    Picture,
    /// 7: Huffman tree belonging to the picture of the same name.
    PictureTree,
    /// 8: bitmap fonts.
    Font,
    /// 9: further map data (`mapexi`, `maporg`, …).
    MapData,
    /// 10: mouse pointers.
    Pointer,
    Other(u16),
}

impl From<u16> for Kind {
    fn from(v: u16) -> Self {
        match v {
            3 => Kind::MapTable,
            4 => Kind::Data,
            5 => Kind::Icon,
            6 => Kind::Picture,
            7 => Kind::PictureTree,
            8 => Kind::Font,
            9 => Kind::MapData,
            10 => Kind::Pointer,
            n => Kind::Other(n),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub offset: usize,
    pub len: usize,
    /// Position of this entry in the directory; names are not unique.
    pub index: usize,
}

/// The whole archive held in memory (about 2.5 MB).
pub struct Archive {
    data: Vec<u8>,
    entries: Vec<Entry>,
}

/// The split files in order, used when `ALL.RDF` is missing.
const DEFAULT_PARTS: &[&str] = &[
    "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

impl Archive {
    /// Open the archive from the game folder (the one holding `TWO.RSC`).
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let parts = part_files(dir)?;
        let mut data = Vec::new();
        for (path, expected) in &parts {
            let bytes = fs::read(path).map_err(|e| Error::Io(path.clone(), e))?;
            if let Some(n) = expected {
                if bytes.len() != *n {
                    return Err(Error::Format(format!(
                        "{} is {} bytes, ALL.RDF says {n}",
                        path.display(),
                        bytes.len()
                    )));
                }
            }
            data.extend_from_slice(&bytes);
        }
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Self, Error> {
        let bad = |what: &str| Error::Format(format!("archive: {what}"));
        let dir = read_u32(&data, 0).ok_or_else(|| bad("too short"))? as usize;
        let count =
            read_u16(&data, dir).ok_or_else(|| bad("directory offset out of range"))? as usize;
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let at = dir + 2 + index * 18;
            let e = data
                .get(at..at + 18)
                .ok_or_else(|| bad("directory truncated"))?;
            let offset = u32::from_le_bytes(e[2..6].try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(e[6..10].try_into().unwrap()) as usize;
            let name_raw = &e[10..16];
            let end = name_raw.iter().position(|&b| b == 0).unwrap_or(6);
            let name = name_raw[..end].iter().map(|&b| b as char).collect();
            let kind = Kind::from(u16::from_le_bytes([e[16], e[17]]));
            if offset + len > data.len() {
                return Err(bad(&format!("entry {index} ({name}) points past the end")));
            }
            entries.push(Entry {
                name,
                kind,
                offset,
                len,
                index,
            });
        }
        Ok(Self { data, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn bytes(&self, entry: &Entry) -> &[u8] {
        &self.data[entry.offset..entry.offset + entry.len]
    }

    /// All entries of a kind with this name (case-insensitive), in directory order.
    pub fn find<'a>(&'a self, kind: Kind, name: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries
            .iter()
            .filter(move |e| e.kind == kind && e.name.eq_ignore_ascii_case(name))
    }
}

/// Locate the split files, preferring the order and sizes in `ALL.RDF`.
///
/// The RDF lines read `c:\wonder\Two.rsc<TAB>362496`; only the base name is
/// used, matched case-insensitively against the files that actually exist.
fn part_files(dir: &Path) -> Result<Vec<(PathBuf, Option<usize>)>, Error> {
    let listing: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| Error::Io(dir.to_path_buf(), e))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    let lookup = |name: &str| {
        listing
            .iter()
            .find(|p| {
                p.file_name()
                    .and_then(|f| f.to_str())
                    .is_some_and(|f| f.eq_ignore_ascii_case(name))
            })
            .cloned()
    };

    if let Some(rdf) = lookup("all.rdf") {
        let text = fs::read(&rdf).map_err(|e| Error::Io(rdf.clone(), e))?;
        let text = String::from_utf8_lossy(&text);
        let mut parts = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let mut fields = line.split_whitespace();
            let (Some(path), Some(size)) = (fields.next(), fields.next()) else {
                return Err(Error::Format(format!("ALL.RDF: bad line {line:?}")));
            };
            let base = path.rsplit(['\\', '/', ':']).next().unwrap_or(path);
            let size = size
                .parse()
                .map_err(|_| Error::Format(format!("ALL.RDF: bad size in {line:?}")))?;
            let found = lookup(base).ok_or_else(|| Error::Missing(base.to_string()))?;
            parts.push((found, Some(size)));
        }
        return Ok(parts);
    }

    let parts: Vec<_> = DEFAULT_PARTS
        .iter()
        .map_while(|p| lookup(&format!("{p}.rsc")))
        .map(|p| (p, None))
        .collect();
    if parts.is_empty() {
        return Err(Error::Missing("TWO.RSC".into()));
    }
    Ok(parts)
}

pub(crate) fn read_u16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn read_u32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}
