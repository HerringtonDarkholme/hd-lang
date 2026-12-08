// json: encode records to JSON text, decode them back, check the sums.
//
// Ported from main.hd with serde's derives and serde_json, Rust's standard
// JSON codec, as main.hd derives `Serialize` and `Deserialize` for std's.

use serde::{Deserialize, Serialize};

const N: usize = 170_000;

#[derive(Serialize, Deserialize)]
struct Record {
    id: i64,
    name: String,
    active: bool,
    score: i64,
    tags: Vec<String>,
}

fn main() {
    let records: Vec<Record> = (0..N)
        .map(|i| Record {
            id: i as i64,
            name: format!("user{i}"),
            active: i % 3 == 0,
            score: (i * 37 % 1000) as i64,
            tags: vec![format!("t{}", i % 10), format!("g{}", i % 7)],
        })
        .collect();
    let text = serde_json::to_string(&records).expect("JSON value is writable");
    let back: Vec<Record> = match serde_json::from_str(&text) {
        Ok(list) => list,
        Err(e) => panic!("decode: {e}"),
    };
    let mut sum: i64 = 0;
    for r in &back {
        sum += r.score + r.tags[1].len() as i64 + if r.active { 1 } else { 0 };
    }
    println!("{} {sum}", text.len());
}
