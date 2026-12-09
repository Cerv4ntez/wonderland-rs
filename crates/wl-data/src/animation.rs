//! Picture animations: small frames drawn over the picture, moved about by
//! a little command script.
//!
//! In VGA pictures whose data does not end in the still-picture marker,
//! this follows the picture's bitstream (all little-endian):
//!
//! ```text
//! u16      0
//! u16      number of frames, then per frame:
//!            u16 width, u16 height
//!            u16 transparent colour; 16 or more: none, the frame is opaque
//!            u16 length of the coded image, then the image, coded like
//!                the picture itself and with the picture's Huffman tree
//! u16      number of position tables, then per table:
//!            u16 (not understood: 0x0a0a, 0x0a14, 0x0108, …)
//!            u16 number of entries, then per entry:
//!              i16 x, i16 y   where the frame goes, in picture pixels
//!              u16 frame      1-based; 0 = nothing
//!              u16 (not understood, usually 1 or 2)
//! u16      length of the command script, then the script, see [`Player`]
//! ```
//!
//! Worked out here from the data. The tables and script follow the layout
//! that Magnetic (`ms_extract2`, `ms_animate` in `emu.c`, GPL-2.0+) reads
//! from its own graphics files, and [`Player`] follows `ms_animate`.

use crate::archive::read_u16;
use crate::picture::unpack;

#[derive(Debug, Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// Pixels of this colour are not drawn.
    pub transparent: Option<u8>,
    /// Palette indices, row by row.
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: i16,
    pub y: i16,
    /// Index into [`Animation::frames`].
    pub frame: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Animation {
    pub frames: Vec<Frame>,
    pub tables: Vec<Vec<Placement>>,
    pub script: Vec<u8>,
}

impl Animation {
    pub fn parse(tree: &[u8], d: &[u8]) -> Result<Self, String> {
        let mut at = 2;
        let word = |at: &mut usize| -> Result<u16, String> {
            let v = read_u16(d, *at).ok_or("animation data truncated")?;
            *at += 2;
            Ok(v)
        };
        let count = word(&mut at)?;
        let mut frames = Vec::with_capacity(count as usize);
        for i in 0..count {
            let width = word(&mut at)? as usize;
            let height = word(&mut at)? as usize;
            let transparent = word(&mut at)?;
            let len = word(&mut at)? as usize;
            if width == 0 || height == 0 || width > 1024 || height > 1024 {
                return Err(format!("frame {i}: implausible size {width}x{height}"));
            }
            let stream = d.get(at..at + len).ok_or("animation frame truncated")?;
            at += len;
            let pixels = unpack(tree, stream, width, height)
                .map_err(|got| format!("frame {i}: {got} of {} pixels", width * height))?;
            frames.push(Frame {
                width,
                height,
                transparent: (transparent < 16).then_some(transparent as u8),
                pixels,
            });
        }

        let count = word(&mut at)?;
        let mut tables = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let _unknown = word(&mut at)?;
            let n = word(&mut at)?;
            let mut table = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let x = word(&mut at)? as i16;
                let y = word(&mut at)? as i16;
                let frame = (word(&mut at)? as usize)
                    .checked_sub(1)
                    .filter(|&f| f < frames.len());
                let _unknown = word(&mut at)?;
                table.push(Placement { x, y, frame });
            }
            tables.push(table);
        }
        let len = word(&mut at)? as usize;
        let script = d
            .get(at..at + len)
            .ok_or("animation script truncated")?
            .to_vec();
        Ok(Animation {
            frames,
            tables,
            script,
        })
    }
}

#[derive(Clone, Copy)]
struct Track {
    /// Next entry to show; `None` when the table is idle.
    at: Option<usize>,
    /// Steps still to show after this one; -1 = keep going.
    left: i32,
}

/// Steps through an animation's script, one step per tick (the original
/// ticks ten times a second).
///
/// Script commands:
///
/// | bytes          | meaning                                                    |
/// |----------------|------------------------------------------------------------|
/// | `00`           | end                                                        |
/// | `01 t s n`     | table `t` (1-based) starts at entry `s` (1-based), shows `n` entries |
/// | `02 n`         | play `n` steps of all started tables                       |
/// | `03 x`         | end                                                        |
/// | `04 a b c`     | end (not understood)                                       |
/// | `05 x n y`     | the next table in turn starts at its first entry; play `n` steps |
pub struct Player {
    pc: usize,
    tracks: Vec<Track>,
    steps: usize,
    step: usize,
    next_table: usize,
    ended: bool,
    /// Patches the script needs, see [`Player::new`].
    catter: bool,
}

impl Player {
    /// `name` is the picture's name: one Wonderland script needs the same
    /// corrections Magnetic makes to it.
    pub fn new(anim: &Animation, name: &str) -> Self {
        Player {
            pc: 0,
            tracks: vec![Track { at: None, left: -1 }; anim.tables.len()],
            steps: 0,
            step: 0,
            next_table: 0,
            ended: anim.tables.is_empty(),
            catter: name == "catter",
        }
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// The frames to draw for the next tick, or `None` once the script
    /// has ended (the last frames then stay on the picture).
    pub fn tick(&mut self, anim: &Animation) -> Option<Vec<Placement>> {
        // The script cannot run long without showing something; this
        // guards against a script that never does.
        for _ in 0..anim.script.len() + 2 {
            if self.ended {
                return None;
            }
            if self.step < self.steps {
                self.step += 1;
                let mut out = Vec::new();
                for (t, track) in self.tracks.iter_mut().enumerate() {
                    let Some(at) = track.at else { continue };
                    let table = &anim.tables[t];
                    if let Some(p) = table.get(at) {
                        out.push(*p);
                    }
                    if at + 1 < table.len() {
                        track.at = Some(at + 1);
                    }
                    if track.left > 0 {
                        track.left -= 1;
                    } else {
                        track.at = None;
                    }
                }
                if !out.is_empty() {
                    return Some(out);
                }
                continue;
            }
            self.command(anim);
        }
        self.ended = true;
        None
    }

    fn command(&mut self, anim: &Animation) {
        let s = &anim.script;
        let byte = |i: usize| s.get(i).copied().unwrap_or(0);
        self.steps = 0;
        self.step = 0;
        let op = byte(self.pc);
        self.pc += 1;
        match op {
            0x01 => {
                let (t, start, n) = (byte(self.pc) as usize, byte(self.pc + 1), byte(self.pc + 2));
                self.pc += 3;
                let mut track = Track {
                    at: (start as usize).checked_sub(1),
                    left: n as i32 - 1,
                };
                if self.catter {
                    // Magnetic's workaround for this picture, at the same
                    // script positions.
                    match self.pc {
                        96 => track.left = 9,
                        108 | 156 => track.at = None,
                        _ => {}
                    }
                }
                if let Some(slot) = t.checked_sub(1).and_then(|t| self.tracks.get_mut(t)) {
                    *slot = track;
                }
            }
            0x02 => {
                self.steps = byte(self.pc) as usize;
                self.pc += 1;
            }
            0x05 => {
                let n = byte(self.pc + 1);
                self.pc += 3;
                if let Some(slot) = self.tracks.get_mut(self.next_table) {
                    *slot = Track {
                        at: Some(0),
                        left: n as i32,
                    };
                }
                self.next_table += 1;
                self.steps = n as usize;
            }
            _ => self.ended = true,
        }
    }
}
