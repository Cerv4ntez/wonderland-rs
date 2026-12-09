//! wl-extract: inspect the Wonderland resource archive.
//!
//!   wl-extract <game-dir> list
//!   wl-extract <game-dir> pictures <out-dir>
//!   wl-extract <game-dir> icons <out-dir>
//!   wl-extract <game-dir> map <out-dir>
//!   wl-extract <game-dir> raw <out-dir>

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use wl_data::map::{DIRECTIONS, Shape};
use wl_data::{Archive, Kind, Map, icon, picture};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, cmd) = match args.as_slice() {
        [dir, cmd, ..] => (PathBuf::from(dir), cmd.as_str()),
        _ => bail!("usage: wl-extract <game-dir> list | pictures | icons | map | raw <out-dir>"),
    };
    let archive =
        Archive::open(&dir).with_context(|| format!("opening archive in {}", dir.display()))?;
    let out = || args.get(2).map(PathBuf::from).context("missing <out-dir>");

    match cmd {
        "list" => list(&archive),
        "pictures" => pictures(&archive, &out()?)?,
        "icons" => icons(&archive, &out()?)?,
        "map" => map(&archive, &out()?)?,
        "raw" => raw(&archive, &out()?)?,
        other => bail!("unknown command {other:?}"),
    }
    Ok(())
}

fn list(archive: &Archive) {
    let mut kinds: BTreeMap<_, (usize, usize)> = BTreeMap::new();
    for e in archive.entries() {
        println!(
            "{:5} {:<12} {:<6} {:>8} {:>7}",
            e.index,
            format!("{:?}", e.kind),
            e.name,
            e.offset,
            e.len
        );
        let k = kinds.entry(e.kind).or_default();
        k.0 += 1;
        k.1 += e.len;
    }
    eprintln!("\n{} entries", archive.entries().len());
    for (kind, (n, bytes)) in kinds {
        eprintln!(
            "  {:<12} {n:4} entries {bytes:9} bytes",
            format!("{kind:?}")
        );
    }
}

fn pictures(archive: &Archive, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let (mut ok, mut failed) = (0, 0);
    for (data, tree) in picture::picture_entries(archive) {
        match picture::decode(&data.name, archive.bytes(tree), archive.bytes(data)) {
            Ok(pic) => {
                let file = out.join(format!("{:04}_{}.png", data.index, pic.name));
                write_png(&file, pic.width, pic.height, &pic.to_rgb())?;
                println!(
                    "{} {}x{}{}",
                    file.display(),
                    pic.width,
                    pic.height,
                    if pic.animated { " (animated)" } else { "" }
                );
                ok += 1;
            }
            Err(e) => {
                eprintln!("{e}");
                failed += 1;
            }
        }
    }
    eprintln!("{ok} pictures written, {failed} failed");
    Ok(())
}

fn icons(archive: &Archive, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let mut n = 0;
    for e in archive.entries().iter().filter(|e| e.kind == Kind::Icon) {
        match icon::decode(&e.name, archive.bytes(e)) {
            Ok(b) => {
                let rgb: Vec<u8> = b
                    .ink
                    .iter()
                    .flat_map(|&i| if i { [0; 3] } else { [255; 3] })
                    .collect();
                write_png(
                    &out.join(format!("{}.png", b.name)),
                    b.width,
                    b.height,
                    &rgb,
                )?;
                n += 1;
            }
            Err(err) => eprintln!("{err}"),
        }
    }
    eprintln!("{n} icons written");
    Ok(())
}

/// Render every map level to a PNG, and print the tables as text.
fn map(archive: &Archive, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let map = Map::load(archive)?;
    println!(
        "{} locations, {} connections, levels {:?}",
        map.locations.len(),
        map.connections.len(),
        map.levels
    );
    for a in &map.areas {
        println!(
            "area {:2} {:<22} at {:?}: locations {:?}",
            a.id, a.name, a.label_at, a.locations
        );
    }
    for (i, l) in map.locations.iter().enumerate() {
        let exits: Vec<String> = l
            .exits
            .iter()
            .zip(DIRECTIONS)
            .filter_map(|(e, d)| e.map(|c| format!("{d}:{c}")))
            .collect();
        println!(
            "loc {i:3} level {} pos {:?} tile {:?} exits {}",
            l.level,
            l.pos,
            l.tile,
            exits.join(" ")
        );
    }

    let levels = map.locations.iter().map(|l| l.level).max().unwrap_or(0);
    for level in 0..=levels {
        let (w, h) = (640usize, 500usize);
        let mut c = Canvas {
            w,
            h,
            rgb: vec![255; w * h * 3],
        };
        let here = |l: &wl_data::map::Location| l.level == level;
        // Connections touching this level.
        for loc in map.locations.iter().filter(|l| here(l)) {
            for id in loc.exits.iter().flatten() {
                match map.connection(*id) {
                    Some(Shape::Polyline(pts)) => {
                        for seg in pts.windows(2) {
                            c.line(seg[0], seg[1], [0, 0, 0]);
                        }
                    }
                    Some(Shape::Marker { at, .. }) => {
                        c.rect(at.0 as usize - 2, at.1 as usize - 2, 5, 5, [200, 0, 0])
                    }
                    None => {}
                }
            }
        }
        for loc in map.locations.iter().filter(|l| here(l)) {
            let (Some((x, y)), Some(t)) = (loc.pos, loc.tile) else {
                continue;
            };
            if let Ok(tile) = icon::load(archive, &format!("map{t}")) {
                for ty in 0..tile.height {
                    for tx in 0..tile.width {
                        let col = if tile.get(tx, ty) {
                            [0, 0, 0]
                        } else {
                            [255, 255, 255]
                        };
                        c.set(x as usize + tx, y as usize + ty, col);
                    }
                }
            }
        }
        for a in &map.areas {
            let on_level = a
                .locations
                .iter()
                .any(|&l| map.locations.get(l as usize).is_some_and(here));
            if let (true, Some((x, y))) = (on_level, a.label_at) {
                c.rect(x as usize, y as usize, 6, 6, [0, 90, 200]);
            }
        }
        let file = out.join(format!("level{level}.png"));
        write_png(&file, w, h, &c.rgb)?;
        eprintln!("{}", file.display());
    }
    Ok(())
}

struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Canvas {
    fn set(&mut self, x: usize, y: usize, col: [u8; 3]) {
        if x < self.w && y < self.h {
            let i = (y * self.w + x) * 3;
            self.rgb[i..i + 3].copy_from_slice(&col);
        }
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, col: [u8; 3]) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, col);
            }
        }
    }

    fn line(&mut self, a: (u16, u16), b: (u16, u16), col: [u8; 3]) {
        let (x0, y0, x1, y1) = (a.0 as i32, a.1 as i32, b.0 as i32, b.1 as i32);
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for s in 0..=steps {
            let x = x0 + (x1 - x0) * s / steps;
            let y = y0 + (y1 - y0) * s / steps;
            self.set(x as usize, y as usize, col);
        }
    }
}

fn raw(archive: &Archive, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    for e in archive.entries() {
        let file = out.join(format!("{:04}_{:?}_{}.bin", e.index, e.kind, e.name));
        fs::write(&file, archive.bytes(e))?;
    }
    eprintln!(
        "{} entries written to {}",
        archive.entries().len(),
        out.display()
    );
    Ok(())
}

fn write_png(path: &Path, w: usize, h: usize, rgb: &[u8]) -> Result<()> {
    let file = fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgb)?;
    Ok(())
}
