// map-count: build a text of 2.5M words, split it, count each word.
//
// Ported from main.hd: one text built in a `String`, split on spaces, and
// counted in hashbrown's `HashMap` (SwissTable) with its default hasher,
// foldhash, the hash hd's Map uses. Its keys borrow the words from the text.

use std::fmt::Write;

use hashbrown::HashMap;

const N: u64 = 2_500_000;

fn main() {
    let mut out = String::new();
    for i in 0..N {
        if i > 0 {
            out.push(' ');
        }
        write!(out, "w{}", i * 7919 % 50_021).expect("a String accepts every write");
    }
    let text = out;
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for word in text.split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut squares: i64 = 0;
    for c in counts.values() {
        squares += c * c;
    }
    println!("{} {squares}", counts.len());
}
