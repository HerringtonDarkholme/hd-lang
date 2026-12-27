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

/// Exact memory layouts of the concrete declarations inside the subject.
pub(super) fn view(p: &super::Program, at: super::Build) -> String {
    let built = super::inspection::build(p, at);
    let spans = super::spans::Spans::of(&built, "main.hd");
    let mut out = super::Dump::new(p);
    for ty in &built.fixture_layouts {
        let at = spans.structure(&ty.item);
        let Some((lo, _)) = at.filter(|(lo, hi)| p.inside(*lo, *hi)) else {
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
