// string-build: append 100k formatted pieces to one string, check its length.
//
// Ported from main.hd: one growing `String`. Each piece is formatted straight
// into it, as Go's Fprintf does; main.hd interpolates each piece into a string
// and pushes that into its StringBuilder.

use std::fmt::Write;

fn main() {
    let mut out = String::new();
    for i in 0..100_000 {
        write!(out, "part-{i};").expect("a String accepts every write");
    }
    let text = out;
    if text.len() != 1_088_890 {
        panic!("wrong length: {}", text.len());
    }
}
