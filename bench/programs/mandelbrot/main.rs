// mandelbrot: a 1400 x 1400 grid, 50 iterations. Prints the points inside.
//
// The scalar form of the Computer Language Benchmarks Game mandelbrot Rust
// program (contributed by Matt Watson and TeXitoi; 3-Clause BSD),
// https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/mandelbrot-rust-1.html
// Its escape iteration runs one point at a time, as main.hd does, instead of
// eight lanes. Single-threaded, and adapted to main.hd: points are
// 2x/size - 1.5 and 2y/size - 1, z starts at 0, a point escapes when
// |z|^2 <= 4 fails before an iteration, and the program counts the points
// that never escape instead of writing a bitmap. See SOURCE.md.

const SIZE: usize = 1400;
const MAX_ITER: usize = 50;

/// Whether the point `cr + ci i` stays within |z| <= 2 for every iteration.
fn inside(cr: f64, ci: f64) -> bool {
    let mut zr = 0.0;
    let mut zi = 0.0;
    let mut i = 0;
    while i < MAX_ITER && zr * zr + zi * zi <= 4.0 {
        let t = zr * zr - zi * zi + cr;
        zi = 2.0 * zr * zi + ci;
        zr = t;
        i += 1;
    }
    i == MAX_ITER
}

fn main() {
    let size = SIZE as f64;
    let mut count = 0u32;
    for y in 0..SIZE {
        let ci = 2.0 * y as f64 / size - 1.0;
        for x in 0..SIZE {
            let cr = 2.0 * x as f64 / size - 1.5;
            if inside(cr, ci) {
                count += 1;
            }
        }
    }
    println!("{count}");
}
