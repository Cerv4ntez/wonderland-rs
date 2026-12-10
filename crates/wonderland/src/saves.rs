//! Saved games, kept in `~/.local/share/wonderland-rs/saves`: the ones the
//! player made and those made on entering a room (autosaves).
//!
//! A file holds a few `key=value` lines about the game, an empty line, and
//! then the bytes the story saved:
//!
//! ```text
//! wonderland-rs save 1
//! time=1765370000          seconds since 1970
//! kind=auto                or "manual"
//! score=12/501
//! room=1                   the room's number, and its title
//! title=The Room Title
//! visited=1,2,4            rooms seen, for the map
//! pictures=1:pic1,2:pic2   which picture belongs to which room
//! name=1:The Room Title    a room's name as its heading said, one per line
//!
//! <the story's bytes>
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &str = "wonderland-rs save 1";
const EXTENSION: &str = "wlsave";
/// How many autosaves to keep; the player's own saves are all kept.
const KEEP_AUTOSAVES: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Auto,
    Manual,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Save {
    /// Seconds since 1970.
    pub time: i64,
    pub kind: Kind,
    pub score: (u16, u16),
    pub room: Option<u8>,
    pub title: String,
    pub visited: BTreeSet<u8>,
    pub pictures: BTreeMap<u8, String>,
    /// Room names seen in headings.
    pub names: BTreeMap<u8, String>,
    pub bytes: Vec<u8>,
}

/// A save on disk, its bytes not yet read.
#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub save: Save,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn folder() -> PathBuf {
    gtk::glib::user_data_dir()
        .join("wonderland-rs")
        .join("saves")
}

impl Save {
    pub fn encode(&self) -> Vec<u8> {
        let list = |v: Vec<String>| v.join(",");
        let header = format!(
            "{MAGIC}\ntime={}\nkind={}\nscore={}/{}\nroom={}\ntitle={}\nvisited={}\npictures={}\n\n",
            self.time,
            match self.kind {
                Kind::Auto => "auto",
                Kind::Manual => "manual",
            },
            self.score.0,
            self.score.1,
            self.room.map(|r| r.to_string()).unwrap_or_default(),
            self.title.replace('\n', " "),
            list(self.visited.iter().map(|r| r.to_string()).collect()),
            list(
                self.pictures
                    .iter()
                    .map(|(r, p)| format!("{r}:{}", p.replace([',', ':', '\n'], "")))
                    .collect()
            ),
        );
        let mut header = header;
        header.pop(); // the empty line, after the names
        for (r, n) in &self.names {
            header.push_str(&format!("name={r}:{}\n", n.replace('\n', " ")));
        }
        header.push('\n');
        let mut out = header.into_bytes();
        out.extend_from_slice(&self.bytes);
        out
    }

    /// Read a save; `None` if `data` is not one.
    pub fn decode(data: &[u8]) -> Option<Save> {
        let end = data.windows(2).position(|w| w == b"\n\n")?;
        let header = std::str::from_utf8(&data[..end]).ok()?;
        let mut lines = header.lines();
        if lines.next()? != MAGIC {
            return None;
        }
        let mut s = Save {
            time: 0,
            kind: Kind::Auto,
            score: (0, 0),
            room: None,
            title: String::new(),
            visited: BTreeSet::new(),
            pictures: BTreeMap::new(),
            names: BTreeMap::new(),
            bytes: data[end + 2..].to_vec(),
        };
        for line in lines {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let items = || v.split(',').filter(|x| !x.is_empty());
            match k {
                "time" => s.time = v.parse().unwrap_or(0),
                "kind" => s.kind = if v == "manual" { Kind::Manual } else { Kind::Auto },
                "score" => {
                    if let Some((a, b)) = v.split_once('/') {
                        s.score = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
                    }
                }
                "room" => s.room = v.parse().ok(),
                "name" => {
                    if let Some((r, n)) = v.split_once(':')
                        && let Ok(r) = r.parse()
                    {
                        s.names.insert(r, n.to_string());
                    }
                }
                "title" => s.title = v.to_string(),
                "visited" => s.visited = items().filter_map(|r| r.parse().ok()).collect(),
                "pictures" => {
                    s.pictures = items()
                        .filter_map(|x| {
                            let (r, p) = x.split_once(':')?;
                            Some((r.parse().ok()?, p.to_string()))
                        })
                        .collect()
                }
                _ => {}
            }
        }
        Some(s)
    }
}

/// Write `save` to `dir`, then drop the oldest autosaves beyond the ones
/// kept.
pub fn store(dir: &Path, save: &Save) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not save: {e}"))?;
    let kind = match save.kind {
        Kind::Auto => "auto",
        Kind::Manual => "save",
    };
    let mut path = dir.join(format!("{}-{kind}.{EXTENSION}", save.time));
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("{}-{kind}-{n}.{EXTENSION}", save.time));
    }
    // Write next to it first, so a crash never leaves half a save.
    let part = path.with_extension("part");
    std::fs::write(&part, save.encode())
        .and_then(|_| std::fs::rename(&part, &path))
        .map_err(|e| format!("Could not save: {e}"))?;

    let autos: Vec<Entry> = list(dir)
        .into_iter()
        .filter(|e| e.save.kind == Kind::Auto)
        .collect();
    for old in autos.iter().skip(KEEP_AUTOSAVES) {
        let _ = std::fs::remove_file(&old.path);
    }
    Ok(path)
}

/// The saves in `dir`, newest first.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == EXTENSION))
        .filter_map(|path| {
            let save = Save::decode(&std::fs::read(&path).ok()?)?;
            Some(Entry { path, save })
        })
        .collect();
    out.sort_by(|a, b| b.save.time.cmp(&a.save.time).then(b.path.cmp(&a.path)));
    out
}

/// The newest save in `dir`.
pub fn latest(dir: &Path) -> Option<Save> {
    list(dir).into_iter().next().map(|e| e.save)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(time: i64, kind: Kind) -> Save {
        Save {
            time,
            kind,
            score: (12, 501),
            room: Some(2),
            title: "A Room".into(),
            visited: [1, 2].into(),
            pictures: [(1, "pic1".to_string()), (2, "pic2".to_string())].into(),
            names: [(2, "A Room: with a colon".to_string())].into(),
            // Story bytes may hold anything, empty lines too.
            bytes: vec![0, b'\n', b'\n', 7, 255],
        }
    }

    #[test]
    fn reads_back_what_it_writes() {
        let s = save(1_765_370_000, Kind::Manual);
        assert_eq!(Save::decode(&s.encode()), Some(s));
        assert_eq!(Save::decode(b"not a save\n\nxx"), None);
    }

    #[test]
    fn keeps_the_newest_autosaves_and_every_own_save() {
        let dir = std::env::temp_dir().join(format!("wl-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        store(&dir, &save(5, Kind::Manual)).unwrap();
        for t in 0..KEEP_AUTOSAVES as i64 + 3 {
            store(&dir, &save(10 + t, Kind::Auto)).unwrap();
        }
        let all = list(&dir);
        assert_eq!(all.len(), KEEP_AUTOSAVES + 1);
        assert_eq!(all[0].save.time, 10 + KEEP_AUTOSAVES as i64 + 2);
        assert!(all.iter().any(|e| e.save.kind == Kind::Manual));
        assert_eq!(latest(&dir).unwrap().time, all[0].save.time);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
