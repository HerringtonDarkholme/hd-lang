//! Where the instructions of a build's bodies stand in one of its files.

use hd_base::syntax::columns::File;
use hd_base::wire::{Reader, Writer};
use hd_base::{HashMap, NodeIdx, leb};

/// The file and the line of each instruction of `asked`, a body's path and an
/// index in it, in the build `built`. An instruction that no source writes has
/// the first line of its body, and one of a body without a line has none.
///
/// # Panics
/// The compiler's stage fails.
#[must_use]
pub fn lines(built: &hd_driver::Output, asked: &[(&str, u32)]) -> Vec<Option<(String, u32)>> {
    // As the count sites of a checked build (`selfhost/src/link/audit.hd`).
    let mut anchors = Writer::default();
    anchors.u8(1);
    for (item, inst) in asked {
        anchors.u32(0);
        anchors.str("");
        anchors.str(item);
        anchors.u32(*inst);
        anchors.str("");
    }
    let mut section = b"\x10hd.count.anchors".to_vec();
    section.extend(anchors.bytes);
    let mut module = b"\0asm\x01\0\0\0\0".to_vec();
    leb::put(&mut module, section.len() as u64);
    module.extend(section);
    let positions = built.positions(&mut hd_driver::PositionPool::default());
    let sites = positions.sites(&module, "").expect("a stage's answer");
    // The section's number and length, then its name and a version.
    let mut sites = &sites[1..];
    let _ = leb::take(&mut sites, 32);
    let mut r = Reader::new(&sites[b"_hd.count.sites_".len()..]);
    let site = |_| {
        r.u32();
        r.str();
        let (file, line) = (r.str().to_owned(), r.u32());
        r.str();
        (line != 0).then_some((file, line))
    };
    asked.iter().map(site).collect()
}

/// The bodies of the module that is a file.
pub struct Spans {
    /// How the paths of the module's items start, and its syntax; `None` when
    /// the build has no such file.
    module: Option<(String, File)>,
    /// By a body's path, the syntax node of each of its instructions.
    nodes: HashMap<String, Vec<NodeIdx>>,
}

impl Spans {
    /// Those of the file `file` in the build `built`.
    #[must_use]
    pub fn of(built: &hd_driver::Output, file: &str) -> Self {
        let m = built.files.iter().position(|f| f == file);
        let module = m.and_then(|m| {
            let items = built.modules[m].replacen('.', "/", 1) + "/";
            Some((items, crate::file(built.texts.get(m)?)))
        });
        let bodies = m.map_or_else(Vec::new, |m| built.bodies(m));
        let asked: Vec<_> = bodies.iter().map(|(path, _)| (path.as_str(), 0)).collect();
        let lines = lines(built, &asked);
        let mut nodes = HashMap::default();
        for ((path, bytes), line) in bodies.into_iter().zip(lines) {
            // A derived instance has no line: its nodes are of its template's
            // file.
            if line.is_some()
                && let Some(own) = stored_body_nodes(&bytes)
            {
                nodes.entry(path).or_insert(own);
            }
        }
        Self { module, nodes }
    }

    /// The bytes of the instruction `inst` of the body `item`; `None` for one
    /// of another file or that no source writes.
    #[must_use]
    pub fn span(&self, item: &str, inst: u32) -> Option<(usize, usize)> {
        self.node_span(item, *self.nodes.get(item)?.get(inst as usize)?)
    }

    /// The bytes of each instruction of the body `item`, none for a body that
    /// no source writes.
    pub(super) fn body(&self, item: &str) -> Vec<Option<(usize, usize)>> {
        let nodes = self.nodes.get(item).map_or(&[][..], |nodes| nodes);
        nodes.iter().map(|n| self.node_span(item, *n)).collect()
    }

    /// The bytes of the syntax node `node`, in a body of the item `item` as a
    /// pass left it.
    pub(super) fn node_span(&self, item: &str, node: NodeIdx) -> Option<(usize, usize)> {
        let (items, file) = self.module.as_ref()?;
        let (lo, hi) = item.starts_with(items).then(|| file.node(node))??;
        Some((lo as usize, hi as usize))
    }
}

/// Decodes the syntax-node column of a stored TIR body (`selfhost/src/tir/wire.hd`).
fn stored_body_nodes(bytes: &[u8]) -> Option<Vec<NodeIdx>> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let block = 16usize.checked_add(word(4)? as usize)?;
    let at = block.checked_add(word(block + 8)? as usize)?;
    let is_packed = *bytes.get(block)? == 0;
    let mut r = Reader::new(bytes.get(at..)?);
    let words = if is_packed {
        let mut col = r.blob();
        if col.is_empty() {
            if !r.ok() {
                return None;
            }
            Vec::new()
        } else {
            let count = u32::from_le_bytes(col.get(0..4)?.try_into().ok()?) as usize;
            col = &col[4..];
            if count > col.len() {
                return None;
            }
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                let (&lead, rest) = col.split_first()?;
                let size = match lead {
                    0..=223 => {
                        out.push(u32::from(lead));
                        col = rest;
                        continue;
                    }
                    224..=252 => {
                        let (&low, rest) = rest.split_first()?;
                        out.push(224 + (u32::from(lead - 224) << 8 | u32::from(low)));
                        col = rest;
                        continue;
                    }
                    253 => 0,
                    254 => 2,
                    255 => 4,
                };
                let (head, tail) = rest.split_at_checked(size)?;
                let mut le = [0; 4];
                le[..size].copy_from_slice(head);
                out.push(if size == 0 {
                    hd_driver::tir::NONE
                } else {
                    u32::from_le_bytes(le)
                });
                col = tail;
            }
            if !col.is_empty() {
                return None;
            }
            out
        }
    } else {
        let n = r.count();
        (0..n).map(|_| r.u32()).collect()
    };
    r.ok()
        .then(|| words.into_iter().map(NodeIdx::from_raw).collect())
}
