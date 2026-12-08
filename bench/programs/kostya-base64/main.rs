// I/O adapter of base64/base64.rs/src/bin/base64.rs at
// 83852b246c4f6342ba676d3f2eabc21c3089ef18 (MIT). See SOURCE.md.
use base64::Engine;
use std::env;

fn main() {
    let mut args = env::args().skip(1);
    let str_size = args
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(131_072);
    let tries = args
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(8192);
    let base64_engine = base64::engine::general_purpose::STANDARD;

    for [src, dst] in &[["hello", "aGVsbG8="], ["world", "d29ybGQ="]] {
        let encoded = base64_engine.encode(src);
        assert_eq!(encoded, *dst);

        let decoded = String::from_utf8(base64_engine.decode(dst).unwrap()).unwrap();
        assert_eq!(decoded, *src);
    }

    let input = vec![b'a'; str_size];
    let output = base64_engine.encode(&input);
    let _str3 = base64_engine.decode(&output).unwrap();

    let mut sum_encoded = 0;
    for _ in 0..tries {
        sum_encoded += base64_engine.encode(&input).len();
    }

    let mut sum_decoded = 0;
    for _ in 0..tries {
        sum_decoded += base64_engine.decode(&output).unwrap().len();
    }

    println!("{sum_encoded}");
    println!("{sum_decoded}");
}
