//! The built-in hints: a tree of topics with graded hints at the leaves.
//!
//! Two archive entries: `helpee` (the index) and `helpxt` (the texts).
//!
//! ```text
//! helpee: u16 LE  number of blocks, then per block:
//!         u16     n, the number of entries
//!         u16     kind: 1 = list of topics, 2 = list of hints
//!         n × u16 offset of each entry's text in helpxt
//!         n × u16 (kind 1 only) the block each topic leads to
//!         u16     parent block, 0xffff for the root
//! helpxt: at each offset, u16 LE length, then the text
//! ```
//!
//! Layout as read by HintLink (Stefan Meier, in Magnetic, GPL-2.0+).

use crate::Error;
use crate::archive::{Archive, Kind, read_u16};

#[derive(Debug, Clone)]
pub enum Node {
    /// Topics, each leading to another block.
    Topics {
        titles: Vec<String>,
        links: Vec<usize>,
        parent: Option<usize>,
    },
    /// Hints to reveal one by one, mildest first.
    Hints {
        texts: Vec<String>,
        parent: Option<usize>,
    },
}

#[derive(Debug, Clone)]
pub struct Hints {
    pub nodes: Vec<Node>,
}

impl Hints {
    pub fn load(archive: &Archive) -> Result<Self, Error> {
        let get = |name: &str| {
            archive
                .find(Kind::Data, name)
                .next()
                .map(|e| archive.bytes(e))
                .ok_or_else(|| Error::Missing(format!("hint table {name}")))
        };
        Self::parse(get("helpee")?, get("helpxt")?)
    }

    pub fn parse(index: &[u8], text: &[u8]) -> Result<Self, Error> {
        let bad = || Error::Format("hints: index truncated".into());
        let word = |at: &mut usize| -> Result<u16, Error> {
            let v = read_u16(index, *at).ok_or_else(bad)?;
            *at += 2;
            Ok(v)
        };
        let string = |off: u16| -> Result<String, Error> {
            let off = off as usize;
            let len = read_u16(text, off).ok_or_else(bad)? as usize;
            let bytes = text.get(off + 2..off + 2 + len).ok_or_else(bad)?;
            let s: String = bytes
                .iter()
                .take_while(|&&b| b != 0)
                .map(|&b| b as char)
                .collect();
            Ok(s.trim().to_string())
        };

        let mut at = 0;
        let count = word(&mut at)? as usize;
        let mut nodes = Vec::with_capacity(count);
        for _ in 0..count {
            let n = word(&mut at)? as usize;
            let kind = word(&mut at)?;
            let mut texts = Vec::with_capacity(n);
            for _ in 0..n {
                let off = word(&mut at)?;
                texts.push(string(off)?);
            }
            let mut links = Vec::new();
            if kind == 1 {
                for _ in 0..n {
                    links.push(word(&mut at)? as usize);
                }
            }
            let parent = Some(word(&mut at)? as usize).filter(|&p| p != 0xffff);
            nodes.push(match kind {
                1 => Node::Topics {
                    titles: texts,
                    links,
                    parent,
                },
                _ => Node::Hints { texts, parent },
            });
        }
        if nodes
            .iter()
            .any(|n| matches!(n, Node::Topics { links, .. } if links.iter().any(|&l| l >= count)))
        {
            return Err(Error::Format(
                "hints: topic leads to a missing block".into(),
            ));
        }
        Ok(Hints { nodes })
    }

    pub fn root(&self) -> Option<&Node> {
        self.nodes.first()
    }
}
