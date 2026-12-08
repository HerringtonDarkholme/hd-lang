// Regex over a generated request log: addresses by a class pattern
// (`find_iter`), slow requests line by line (`is_match`), ids replaced
// (`replace_all`), and one capture-group search per error line.
//
// Ported from main.hd. Rust's std has no regex engine, so regex.rs ports
// hd's std.regex, the engine main.hd runs: the same parser, program,
// prefilter, lazy DFAs, backtracker and Pike VM.

mod regex;

use std::fmt::Write;

use regex::Regex;

fn compiled(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(re) => re,
        Err(e) => panic!("pattern: {e}"),
    }
}

fn main() {
    let mut log = String::new();
    for row in 0..30000 {
        let level = if row % 23 == 0 {
            "ERROR"
        } else if row % 7 == 0 {
            "WARN"
        } else {
            "INFO"
        };
        writeln!(
            log,
            "2026-11-22T{}:{}:{} {level} user{}@mail{}.example.com GET /api/v{}/items/{} took {}ms",
            10 + row % 12,
            10 + row % 50,
            10 + row % 49,
            row % 977,
            row % 13,
            row % 3,
            row * 31 % 100000,
            row * 7 % 1500,
        )
        .expect("a String accepts every write");
    }
    let text = log;
    let addresses = compiled("[a-z0-9.]+@[a-z0-9]+\\.example\\.com");
    let slow = compiled("took [0-9][0-9][0-9][0-9]ms");
    let ids = compiled("/items/[0-9]+");
    let who = compiled("ERROR user([0-9]+)@mail([0-9]+)");
    let mut sum = 0;
    for found in addresses.find_iter(&text) {
        sum += found.end - found.start;
    }
    let mut slow_lines = 0;
    let mut error_users = 0;
    for line in text.lines() {
        if slow.is_match(line) {
            slow_lines += 1;
        }
        if let Some(groups) = who.captures(line) {
            let user: usize = groups.get(1).expect("user").text.parse().expect("number");
            let mail: usize = groups.get(2).expect("mail").text.parse().expect("number");
            error_users += user * 13 + mail;
        }
    }
    let masked = ids.replace_all(&text, "/items/:id");
    println!("{sum} {slow_lines} {error_users} {}", masked.len());
}
