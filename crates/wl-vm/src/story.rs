//! The story program and its tables, taken from the resource archive.
//!
//! Magnetic's XtractMW turns these into a `.mag` file; here they are used
//! directly. The constants are XtractMW's for "Wonderland 1.21 (MS-DOS)".

use wl_data::{Archive, Kind};

#[derive(Clone)]
pub struct Story {
    /// The 68000 program and its data: the VM's whole memory.
    pub code: Vec<u8>,
    /// Compressed strings followed by the decoding table (`text` + `index`).
    pub strings: Vec<u8>,
    /// Offset in `strings` where the decoding table starts.
    pub decode_table: usize,
    /// String numbers from the table's split point on are offset by this.
    pub string_split: u32,
    /// The dictionary (`wtab`).
    pub dict: Vec<u8>,
    /// Bytes of memory that make up the game state (saved for undo/restart).
    pub undo_size: usize,
    /// Undo snapshots are taken whenever execution reaches this address.
    pub undo_pc: u32,
    /// Address of the score, a big-endian word.
    pub score: usize,
    /// The most the score can reach, as the story itself reports it.
    pub max_score: u16,
    /// Address of the player's room, a big-endian word.
    pub location: usize,
    /// Messages with which the parser turns a command down (not
    /// understood, not here, too far away, …), by number.
    pub refusals: &'static [u16],
    /// Messages with which the story turns down what was asked of a thing
    /// ("you can't do that to …", "… will not move", silly ideas), by
    /// number. Some are also parts of replies that do something.
    pub failures: &'static [u16],
    /// Messages that only frame a reply (a name, a line break, an aside
    /// in brackets), by number: a reply of only these says nothing.
    pub framing: &'static [u16],
}

struct Layout {
    code: (&'static str, usize),
    text: (&'static str, usize),
    index: (&'static str, usize),
    dict: (&'static str, usize),
    string_split: u32,
    undo_size: usize,
    undo_pc: u32,
    /// Offset of the manual-lookup check; patched to RTS.
    protection: usize,
    score: usize,
    max_score: u16,
    location: usize,
    refusals: &'static [u16],
    failures: &'static [u16],
    framing: &'static [u16],
}

const WONDERLAND_1_21: Layout = Layout {
    code: ("code", 0x1523C),
    text: ("text", 0x13C2C),
    index: ("index", 0x103A),
    dict: ("wtab", 0x2FA0),
    string_split: 0x10000,
    undo_size: 0x3900,
    undo_pc: 0x75F2,
    protection: 0x06778,
    // Found by watching memory as the score changes; the `score` command
    // reads the same word.
    score: 0x0C20,
    max_score: 501,
    // Found by comparing memory in several rooms; setting it and looking
    // describes the room set.
    location: 0x0B3E,
    // Found by trying "examine <word>" with words that name nothing at
    // hand, and noting the message numbers of the replies.
    refusals: &[605, 634, 648, 792, 932, 944, 1029, 1097],
    // Found by trying many verbs on the things in the first rooms, and
    // noting the message numbers of the stock replies.
    failures: &[
        548, 550, 555, 557, 559, 560, 568, 572, 573, 583, 591, 592, 597, 598, 606, 607, 609,
        610, 616, 623, 624, 634, 641, 646, 647, 654, 655, 661, 662, 665, 671, 677, 681, 692,
        694, 716, 717, 718, 719, 720, 721, 732, 744, 759, 791, 797, 798, 823, 837, 838, 844,
        905, 912, 913, 918, 926, 1081, 1082, 1132, 1326, 1327, 1336,
    ],
    framing: &[643, 1053, 1054],
};

#[derive(Debug)]
pub struct StoryError(pub String);

impl std::fmt::Display for StoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoryError {}

impl Story {
    pub fn from_archive(archive: &Archive) -> Result<Self, StoryError> {
        let l = &WONDERLAND_1_21;
        let get = |(name, len): (&str, usize)| -> Result<Vec<u8>, StoryError> {
            let e = archive
                .find(Kind::Data, name)
                .find(|e| e.len == len)
                .ok_or_else(|| {
                    StoryError(format!(
                        "story entry '{name}' ({len} bytes) not found: only Wonderland 1.21 for MS-DOS is supported"
                    ))
                })?;
            Ok(archive.bytes(e).to_vec())
        };
        let mut code = get(l.code)?;
        let text = get(l.text)?;
        let index = get(l.index)?;
        let dict = get(l.dict)?;

        // Skip the manual lookup ("copy protection"): make the check return.
        code[l.protection] = 0x4e;
        code[l.protection + 1] = 0x75;

        let decode_table = text.len();
        let mut strings = text;
        strings.extend_from_slice(&index);
        Ok(Story {
            code,
            strings,
            decode_table,
            string_split: l.string_split,
            dict,
            undo_size: l.undo_size,
            undo_pc: l.undo_pc,
            score: l.score,
            max_score: l.max_score,
            location: l.location,
            refusals: l.refusals,
            failures: l.failures,
            framing: l.framing,
        })
    }
}
