//! Plain HTML fragments with named slots. Only templates are scanned: values
//! (already escaped or rendered markup) cannot introduce a second expansion.
//! doc:dev starts a fresh process per regeneration. Read each template once.
use std::sync::OnceLock;

/// cost: linear in template and output bytes, with a fixed slot count
/// per template. A replacement is never scanned for slots.
pub(super) fn fill(source: &str, slots: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source.trim_end();
    while let Some((before, tail)) = rest.split_once("{{") {
        out.push_str(before);
        let Some((key, after)) = tail.split_once("}}") else {
            break;
        };
        if let Some((_, value)) = slots.iter().find(|(name, _)| *name == key) {
            out.push_str(value);
        } else {
            debug_assert!(false, "unknown template slot {key}");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

pub(super) fn source(
    name: &str,
    embedded: &'static str,
    cache: &'static OnceLock<String>,
) -> &'static str {
    static DEV: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    match DEV.get_or_init(|| std::env::var_os("HD_DOC_TEMPLATES").map(Into::into)) {
        Some(dir) => cache.get_or_init(|| {
            std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| {
                eprintln!("hd doc template {name}: {e}. Using the embedded template.");
                embedded.to_owned()
            })
        }),
        None => embedded,
    }
}

macro_rules! view {
    ($file:literal $(, $key:ident = $value:expr)* $(,)?) => {{
        static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let source = crate::template::source(concat!($file, ".html"),
            include_str!(concat!("../ui/templates/", $file, ".html")), &CACHE);
        crate::template::fill(source, &[$((stringify!($key), &$value)),*])
    }};
}
