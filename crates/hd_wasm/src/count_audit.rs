//! Checked-only dynamic count sites, inserted after count optimization.
//! The guest holds integers; source names and lines stay in custom sections.
use hd_base::wire::{Reader, Writer};

/// Resolve the private site's source anchors against this build's sources.
/// This happens after linking, so cached machine code never freezes line numbers.
pub fn resolve(wasm: &mut Vec<u8>, line: impl Fn(&str, u32) -> Option<(String, u32)>) {
    let leb = |bytes: &mut &[u8]| usize::try_from(hd_base::leb::take(bytes, 32)?).ok();
    let Some(mut bytes) = wasm.get(8..) else {
        return;
    };
    let mut data = None;
    while let Some((&id, rest)) = bytes.split_first() {
        bytes = rest;
        let Some(len) = leb(&mut bytes) else {
            return;
        };
        let Some((mut section, rest)) = bytes.split_at_checked(len) else {
            return;
        };
        bytes = rest;
        if id == 0 {
            let Some(len) = leb(&mut section) else {
                return;
            };
            let Some((name, section)) = section.split_at_checked(len) else {
                return;
            };
            if name == b"hd.count.anchors" {
                data = Some(section);
            }
        }
    }
    let Some(data) = data else {
        return;
    };
    let mut source = Reader::new(data);
    if source.u8() != 1 {
        return;
    }
    let mut out = Writer::default();
    out.u8(1);
    while !source.at_end() && source.ok() {
        let site = source.u32();
        let function = source.str();
        let item = source.str();
        let origin = source.u32();
        let reason = source.str();
        let (file, number) = line(item, origin).unwrap_or_else(|| ("<generated>".to_owned(), 0));
        out.u32(site);
        out.str(function);
        out.str(&file);
        out.u32(number);
        out.str(reason);
    }
    if !source.ok() {
        return;
    }
    let mut section = wasm_encoder::Module::new();
    section.section(&wasm_encoder::CustomSection {
        name: "hd.count.sites".into(),
        data: out.bytes.into(),
    });
    wasm.extend_from_slice(&section.finish()[8..]);
}
