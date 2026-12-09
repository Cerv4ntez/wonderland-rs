//! The map window's data.
//!
//! The map shows *locations* (one per room the player can visit), joined by
//! *connections*. All tables are indexed by location number unless noted;
//! everything is little-endian.
//!
//! | entry    | contents                                                    |
//! |----------|-------------------------------------------------------------|
//! | `maplev` | u8 per location: which level (sheet) of the map it is on    |
//! | `mapltr` | NUL-separated level names ("Level 0" …)                     |
//! | `maporg` | (u16 x, u16 y) per location: top-left of its tile; 0xffff = not drawn |
//! | `maptok` | u8 per location: tile icon `map<n>`; 0xff = none            |
//! | `mapdat` | 8 × u8 per location: connection id leaving towards N, NE, E, SE, S, SW, W, NW; 0 = none |
//! | `mapexi` | u16 marker count, then one record per connection (id 1, 2, …), ended by 0xffff:<br>`0, 0, n, (n+1) × (x, y)` a polyline of n segments<br>`k, 0, x, y` (k ≠ 0) a marker, used for exits that leave the sheet |
//! | `mapcdt` | NUL-separated area names                 |
//! | `mapcdr` | per area: u16 area id, u16 locations…, 0xffff; list ends with 0xffff |
//! | `mapcdo` | (u16 x, u16 y) per area: where its name is drawn            |
//!
//! Not yet understood: `maplca`, `mapsir`.
//!
//! Worked out from the data itself: every connection id occurs in two
//! locations in opposite directions, apart from a few one-way exits, and
//! `mapexi` holds exactly one record per id.

use crate::Error;
use crate::archive::{Archive, Kind, read_u16};

pub const DIRECTIONS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

#[derive(Debug, Clone)]
pub struct Location {
    pub level: u8,
    /// Top-left of the tile in map coordinates; `None` if not drawn.
    pub pos: Option<(u16, u16)>,
    /// Tile icon number (`map<n>`).
    pub tile: Option<u8>,
    /// Connection id per direction, see [`DIRECTIONS`].
    pub exits: [Option<u16>; 8],
}

#[derive(Debug, Clone)]
pub enum Shape {
    Polyline(Vec<(u16, u16)>),
    Marker { kind: u16, at: (u16, u16) },
}

#[derive(Debug, Clone)]
pub struct Area {
    pub id: u16,
    pub name: String,
    pub locations: Vec<u16>,
    pub label_at: Option<(u16, u16)>,
}

#[derive(Debug, Clone)]
pub struct Map {
    pub levels: Vec<String>,
    pub locations: Vec<Location>,
    /// Connection `id` is at index `id - 1`.
    pub connections: Vec<Shape>,
    pub areas: Vec<Area>,
}

impl Map {
    pub fn load(archive: &Archive) -> Result<Self, Error> {
        let get = |name: &str| -> Result<&[u8], Error> {
            let e = archive
                .entries()
                .iter()
                .find(|e| {
                    matches!(e.kind, Kind::Data | Kind::MapTable | Kind::MapData) && e.name == name
                })
                .ok_or_else(|| Error::Missing(format!("map table {name}")))?;
            Ok(archive.bytes(e))
        };
        let bad = |what: String| Error::Format(format!("map: {what}"));

        let lev = get("maplev")?;
        let org = get("maporg")?;
        let tok = get("maptok")?;
        let dat = get("mapdat")?;
        let n = lev.len();
        if org.len() != n * 4 || tok.len() != n || dat.len() != n * 8 {
            return Err(bad(format!(
                "table sizes disagree: {n} levels, {} positions, {} tiles, {} exit bytes",
                org.len(),
                tok.len(),
                dat.len()
            )));
        }
        let locations = (0..n)
            .map(|i| {
                let x = read_u16(org, i * 4).unwrap();
                let y = read_u16(org, i * 4 + 2).unwrap();
                let mut exits = [None; 8];
                for (d, exit) in exits.iter_mut().enumerate() {
                    *exit = Some(dat[i * 8 + d] as u16).filter(|&c| c != 0);
                }
                Location {
                    level: lev[i],
                    pos: (x != 0xffff && y != 0xffff).then_some((x, y)),
                    tile: Some(tok[i]).filter(|&t| t != 0xff),
                    exits,
                }
            })
            .collect();

        let connections = parse_connections(get("mapexi")?).map_err(bad)?;
        let areas = parse_areas(get("mapcdr")?, get("mapcdt")?, get("mapcdo")?).map_err(bad)?;
        let levels = c_strings(get("mapltr")?);

        Ok(Self {
            levels,
            locations,
            connections,
            areas,
        })
    }

    pub fn connection(&self, id: u16) -> Option<&Shape> {
        self.connections.get((id as usize).checked_sub(1)?)
    }
}

fn parse_connections(d: &[u8]) -> Result<Vec<Shape>, String> {
    let words: Vec<u16> = d
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let at = |i: usize| {
        words
            .get(i)
            .copied()
            .ok_or_else(|| "mapexi truncated".to_string())
    };
    let mut shapes = Vec::new();
    let mut i = 1; // word 0: number of marker records
    while at(i)? != 0xffff {
        let kind = at(i)?;
        if kind == 0 {
            let segments = at(i + 2)? as usize;
            let points = (0..=segments)
                .map(|p| Ok((at(i + 3 + p * 2)?, at(i + 4 + p * 2)?)))
                .collect::<Result<_, String>>()?;
            shapes.push(Shape::Polyline(points));
            i += 3 + (segments + 1) * 2;
        } else {
            shapes.push(Shape::Marker {
                kind,
                at: (at(i + 2)?, at(i + 3)?),
            });
            i += 4;
        }
    }
    let markers = shapes
        .iter()
        .filter(|s| matches!(s, Shape::Marker { .. }))
        .count();
    if markers != words[0] as usize {
        return Err(format!(
            "mapexi announces {} markers, found {markers}",
            words[0]
        ));
    }
    Ok(shapes)
}

fn parse_areas(cdr: &[u8], cdt: &[u8], cdo: &[u8]) -> Result<Vec<Area>, String> {
    let names = c_strings(cdt);
    let mut areas = Vec::new();
    let mut i = 0;
    loop {
        let id = read_u16(cdr, i).ok_or("mapcdr truncated")?;
        i += 2;
        if id == 0xffff {
            break;
        }
        let mut locations = Vec::new();
        loop {
            let l = read_u16(cdr, i).ok_or("mapcdr truncated")?;
            i += 2;
            if l == 0xffff {
                break;
            }
            locations.push(l);
        }
        let name = names
            .get(id as usize)
            .cloned()
            .ok_or(format!("no name for area {id}"))?;
        let label_at = read_u16(cdo, id as usize * 4).zip(read_u16(cdo, id as usize * 4 + 2));
        areas.push(Area {
            id,
            name,
            locations,
            label_at,
        });
    }
    Ok(areas)
}

fn c_strings(d: &[u8]) -> Vec<String> {
    d.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().map(|&b| b as char).collect())
        .collect()
}
