// spectral-norm, n = 2800 (benchmarks game). Prints trunc(norm * 1e9).
//
// Adapted from the Computer Language Benchmarks Game spectralnorm Rust
// program (contributed by the Rust Project Developers and TeXitoi; 3-Clause
// BSD), https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/spectralnorm-rust-1.html
// Single-threaded with no `unsafe`: `mult` runs over the whole output, not
// four chunks on threads. Each dot product sums its terms in order, as
// main.hd and Go do, instead of in two interleaved lanes: that split
// reassociates the float sum, which hd's compiler may not do. See SOURCE.md.

#![allow(non_snake_case)]

const N: usize = 2800;

fn main() {
    let answer = spectralnorm(N);
    println!("{}", (answer * 1e9) as i64);
}

fn spectralnorm(n: usize) -> f64 {
    let mut u = vec![1.0; n];
    let mut v = vec![0.0; n];
    let mut tmp = vec![0.0; n];
    for _ in 0..10 {
        mult_AtAv(&u, &mut v, &mut tmp);
        mult_AtAv(&v, &mut u, &mut tmp);
    }
    (dot(&u, &v) / dot(&v, &v)).sqrt()
}

fn mult_AtAv(v: &[f64], out: &mut [f64], tmp: &mut [f64]) {
    mult_Av(v, tmp);
    mult_Atv(tmp, out);
}

fn mult_Av(v: &[f64], out: &mut [f64]) {
    mult(v, out, A);
}

fn mult_Atv(v: &[f64], out: &mut [f64]) {
    mult(v, out, |i, j| A(j, i));
}

fn mult<F>(v: &[f64], out: &mut [f64], a: F)
where
    F: Fn(usize, usize) -> f64,
{
    for (i, slot) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (j, x) in v.iter().enumerate() {
            sum += a(i, j) * x;
        }
        *slot = sum;
    }
}

fn A(i: usize, j: usize) -> f64 {
    1.0 / ((i + j) * (i + j + 1) / 2 + i + 1) as f64
}

fn dot(v: &[f64], u: &[f64]) -> f64 {
    v.iter()
        .zip(u.iter())
        .map(|(a, b)| *a * *b)
        .fold(0., |acc, i| acc + i)
}
