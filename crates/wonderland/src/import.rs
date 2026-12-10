//! Bringing the player's copy of the game into the app, from the game's
//! folder or a ZIP archive of it. The files the app needs are checked and
//! joined into one, `wonderland.dat` in the app's data folder, which the
//! app reads from then on: the original copy can go anywhere afterwards.

use std::io::Read;
use std::path::{Path, PathBuf};

use wl_data::{Archive, join_parts};
use wl_vm::Story;

/// Where the imported game is kept.
pub fn game_file() -> PathBuf {
    gtk::glib::user_data_dir()
        .join("wonderland-rs")
        .join("wonderland.dat")
}

/// Import the game from `source` (a folder or a ZIP file) into `to`.
pub fn import(source: &Path, to: &Path) -> Result<(), String> {
    let data = if source.is_dir() {
        from_folder(source)?
    } else {
        from_zip(source)?
    };
    check(&data)?;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not import: {e}"))?;
    }
    let part = to.with_extension("part");
    std::fs::write(&part, &data)
        .and_then(|_| std::fs::rename(&part, to))
        .map_err(|e| format!("Could not import: {e}"))
}

/// Whether `data` is the game this app plays.
fn check(data: &[u8]) -> Result<(), String> {
    let archive = Archive::from_bytes(data.to_vec())
        .map_err(|e| format!("These files are damaged or not the game’s ({e})."))?;
    Story::from_archive(&archive).map_err(|_| {
        "These are not the files of Wonderland 1.21 for MS-DOS, the release this app plays."
            .to_string()
    })?;
    Ok(())
}

/// The game's files are `TWO.RSC` and the others listed in `ALL.RDF`.
fn is_marker(name: &str) -> bool {
    name.eq_ignore_ascii_case("all.rdf") || name.eq_ignore_ascii_case("two.rsc")
}

const NOT_FOUND: &str = "The game’s files (TWO.RSC, THREE.RSC, …) were not found there.";

/// The game in `dir` or a folder below it.
fn from_folder(dir: &Path) -> Result<Vec<u8>, String> {
    let found = find_folder(dir, 4).ok_or(NOT_FOUND)?;
    let archive = Archive::open(&found).map_err(|e| e.to_string())?;
    Ok(archive.bytes_of().to_vec())
}

fn find_folder(dir: &Path, depth: usize) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    if entries
        .iter()
        .any(|p| p.is_file() && p.file_name().and_then(|f| f.to_str()).is_some_and(is_marker))
    {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    entries
        .iter()
        .filter(|p| p.is_dir())
        .find_map(|p| find_folder(p, depth - 1))
}

/// The game in a ZIP archive, in any folder of it.
fn from_zip(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open it: {e}"))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|_| "That is neither a folder nor a ZIP archive.".to_string())?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .collect();
    let base = |n: &str| n.rsplit(['/', '\\']).next().unwrap_or(n).to_string();
    let folder = |n: &str| n[..n.len() - base(n).len()].to_string();
    // The shallowest folder holding the game's files.
    let home = names
        .iter()
        .filter(|n| is_marker(&base(n)))
        .map(|n| folder(n))
        .min_by_key(|f| f.matches('/').count())
        .ok_or(NOT_FOUND)?;
    let zip = std::cell::RefCell::new(&mut zip);
    join_parts(|wanted| {
        let Some(name) = names
            .iter()
            .find(|n| folder(n) == home && base(n).eq_ignore_ascii_case(wanted))
        else {
            return Ok(None);
        };
        let mut zip = zip.borrow_mut();
        let mut entry = zip
            .by_name(name)
            .map_err(|e| wl_data::Error::Format(format!("{name}: {e}")))?;
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| wl_data::Error::Format(format!("{name}: {e}")))?;
        Ok(Some(bytes))
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the game: WONDERLAND_DATA names its folder.
    #[test]
    fn imports_a_folder_and_a_zip() {
        let Some(game) = std::env::var_os("WONDERLAND_DATA").map(PathBuf::from) else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("wl-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // A folder holding the game folder.
        let out = tmp.join("a.dat");
        import(game.parent().unwrap(), &out).unwrap();
        let joined = std::fs::read(&out).unwrap();
        assert!(Archive::open(&out).is_ok());

        // A ZIP with the files, in lower case, in a subfolder.
        let zip_path = tmp.join("game.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for f in std::fs::read_dir(&game).unwrap().flatten() {
                let name = f.file_name().to_string_lossy().to_lowercase();
                if name.ends_with(".rsc") || name.ends_with(".rdf") {
                    w.start_file(format!("wonder/{name}"), opts).unwrap();
                    std::io::Write::write_all(&mut w, &std::fs::read(f.path()).unwrap())
                        .unwrap();
                }
            }
            w.finish().unwrap();
        }
        let out2 = tmp.join("b.dat");
        import(&zip_path, &out2).unwrap();
        assert_eq!(std::fs::read(&out2).unwrap(), joined);

        // Something else.
        assert!(import(&tmp.join("a.dat"), &tmp.join("c.dat")).is_err());
        assert!(import(&std::env::temp_dir().join("wl-none"), &tmp.join("c.dat")).is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
