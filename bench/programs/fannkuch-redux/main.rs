// fannkuch-redux, n = 10 (benchmarks game). Prints checksum and max flips.
//
// Adapted from the Computer Language Benchmarks Game fannkuchredux Rust #2
// program (contributed by the Rust Project Developers and TeXitoi; 3-Clause
// BSD), https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/fannkuchredux-rust-2.html
// Single-threaded: one `work` call walks every permutation, so the program
// spawns no thread and needs no permutation-index split. See SOURCE.md.

use std::{cmp, mem};

const N: usize = 10;

fn rotate(x: &mut [i32]) {
    let mut prev = x[0];
    for place in x.iter_mut().rev() {
        prev = mem::replace(place, prev)
    }
}

fn next_permutation(perm: &mut [i32], count: &mut [i32]) {
    for i in 1..perm.len() {
        rotate(&mut perm[..i + 1]);
        let count_i = &mut count[i];
        if *count_i >= i as i32 {
            *count_i = 0;
        } else {
            *count_i += 1;
            break;
        }
    }
}

fn work(n: usize) -> (i32, i32) {
    let mut perm = [0i32; 16];
    let mut count = [0i32; 16];
    for (i, place) in perm.iter_mut().enumerate() {
        *place = i as i32 + 1;
    }
    let max: u32 = (1..=n as u32).product();

    let mut checksum = 0;
    let mut maxflips = 0;
    let mut permcount = 0u32;
    while permcount < max {
        let mut p = perm;
        let mut flips = 0;
        while p[0] != 1 {
            let k = p[0] as usize;
            p[..k].reverse();
            flips += 1;
        }
        checksum += if permcount.is_multiple_of(2) {
            flips
        } else {
            -flips
        };
        maxflips = cmp::max(maxflips, flips);

        next_permutation(&mut perm[..n], &mut count[..n]);
        permcount += 1;
    }
    (checksum, maxflips)
}

fn main() {
    let (checksum, maxflips) = work(N);
    println!("{checksum} {maxflips}");
}
