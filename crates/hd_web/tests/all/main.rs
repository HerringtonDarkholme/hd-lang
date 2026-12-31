//! `hd_web`'s integration tests as one binary. Each separate test binary is a
//! full debug link of the compiler, so one per crate is the cheap layout.

mod compile;
mod lsp;
mod repl;
mod std_fixture;
mod wire;

pub(crate) fn leb(out: &mut Vec<u8>, n: usize) {
    hd_base::leb::put(out, n as u64);
}

pub(crate) fn put_str(out: &mut Vec<u8>, s: &str) {
    leb(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn request(files: &[(&str, &str)], entry: &str, goal: u8) -> Vec<u8> {
    let mut out = Vec::new();
    leb(&mut out, files.len());
    for &(path, text) in files {
        put_str(&mut out, path);
        put_str(&mut out, text);
    }
    put_str(&mut out, entry);
    out.push(goal);
    out
}

pub(crate) fn repl_start(files: &[(&str, &str)]) -> Vec<u8> {
    request(files, "", 4)
}

pub(crate) fn repl_input(text: &str) -> Vec<u8> {
    let mut out = request(&[], "", 5);
    put_str(&mut out, text);
    out
}

pub(crate) fn repl_input_as(number: u32, text: &str) -> Vec<u8> {
    let mut out = repl_input(text);
    leb(&mut out, number as usize);
    out
}

pub(crate) fn repl_outcome(input: u32, outcome: u8) -> Vec<u8> {
    let mut out = request(&[], "", 6);
    leb(&mut out, input as usize);
    out.push(outcome);
    out
}

pub(crate) fn repl_rebuild_as(number: u32, text: &str) -> Vec<u8> {
    let mut out = request(&[], "", 7);
    put_str(&mut out, text);
    leb(&mut out, number as usize);
    out
}

pub(crate) fn lsp_at(files: &[(&str, &str)], file: &str, goal: u8, line: u32, ch: u32) -> Vec<u8> {
    let mut out = request(files, file, goal);
    leb(&mut out, line as usize);
    leb(&mut out, ch as usize);
    out
}

pub(crate) fn lsp_resolve(key: &[usize]) -> Vec<u8> {
    let mut out = request(&[], "", 10);
    for &w in key {
        leb(&mut out, w);
    }
    out
}
