use std::fmt::Write as _;

/// A layout's niche as ` niche=OFFSET:BYTES/START..=END`: the bytes at
/// `OFFSET` hold only `START..=END` (wrapping); empty for none.
fn niche(n: Option<hd_driver::Niche>) -> String {
    n.map_or_else(String::new, |n| {
        format!(
            " niche={}:{}/{:#x}..={:#x}",
            n.offset, n.bytes, n.start, n.end
        )
    })
}

/// Where the subject declares the struct `name`, from its first decorator.
/// An interface has no place for a private one.
// cost: one pass over the case's text per struct of the case.
fn declared(p: &super::Program, name: &str) -> Option<usize> {
    let mut at = 0;
    let mut decorated = None;
    for line in p.text.split_inclusive('\n') {
        let head = line.strip_prefix("pub ").unwrap_or(line);
        if let Some(rest) = head
            .strip_prefix("struct ")
            .and_then(|r| r.strip_prefix(name))
            && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
        {
            let lo = decorated.unwrap_or(at);
            return p.inside(lo, at + line.trim_end().len()).then_some(lo);
        }
        decorated = line.starts_with('@').then(|| decorated.unwrap_or(at));
        at += line.len();
    }
    None
}

/// Exact memory layouts of the concrete declarations inside the subject.
pub(super) fn view(p: &super::Program, at: super::Build) -> String {
    let built = super::inspection::build(p, at);
    let mut out = super::Dump::new(p);
    for ty in &built.fixture_layouts {
        let Some(lo) = ty
            .item
            .strip_prefix("app/main/")
            .and_then(|n| declared(p, n))
        else {
            continue;
        };
        out.at(lo);
        let layout = &ty.layout;
        let _ = writeln!(
            out,
            "{} size={} align={} cycle-capable={}{}",
            layout.name,
            layout.at.size,
            layout.at.align,
            layout.cycle_capable,
            niche(layout.at.niche)
        );
        let counted = |leaves: &[(u32, bool)]| {
            if leaves.is_empty() {
                return "none".to_owned();
            }
            leaves
                .iter()
                .map(|(offset, conditional)| {
                    format!("{offset}{}", if *conditional { "?" } else { "" })
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(out, "  counted: {}", counted(&layout.at.counted));
        for f in &layout.fields {
            let _ = writeln!(
                out,
                "  {}: {} offset={} size={} align={} counted={}{}",
                f.path,
                f.ty,
                f.offset,
                f.at.size,
                f.at.align,
                counted(&f.at.counted),
                niche(f.at.niche)
            );
        }
    }
    if out.flat.is_empty() && !built.diags.has_errors() {
        out.push_str("no concrete struct layouts\n");
    }
    let diagnostics = built.render();
    if !diagnostics.trim().is_empty() {
        out.at(p.text.len());
        let _ = writeln!(out, "{}", diagnostics.trim_end());
    }
    out.finish()
}
