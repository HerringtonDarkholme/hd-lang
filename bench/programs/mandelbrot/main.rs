// mandelbrot: a 1400 x 1400 grid, 50 iterations. Prints the points inside.
//
// The escape kernel is adapted from the Computer Language Benchmarks Game
// mandelbrot Rust program (contributed by Matt Watson and TeXitoi; 3-Clause
// BSD), https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/mandelbrot-rust-1.html
// It runs eight pixels of a row as one vector of lanes. Single-threaded, and
// adapted to main.hd: points are 2x/size - 1.5 and 2y/size - 1, z starts at
// 0, a lane escapes when |z|^2 <= 4 fails before an iteration, and the
// program counts the points that never escape instead of writing a bitmap.
// See SOURCE.md.

const SIZE: usize = 1400;
const MAX_ITER: usize = 50;
const VLEN: usize = 8;
const ZEROS: Vecf64 = [0.0; VLEN];

type Vecf64 = [f64; VLEN];

fn mul2(x: Vecf64, y: Vecf64) -> Vecf64 {
    let mut res = ZEROS;
    for i in 0..VLEN {
        res[i] = x[i] * y[i];
    }
    res
}

fn add2(x: Vecf64, y: Vecf64) -> Vecf64 {
    let mut res = ZEROS;
    for i in 0..VLEN {
        res[i] = x[i] + y[i];
    }
    res
}

fn sub2(x: Vecf64, y: Vecf64) -> Vecf64 {
    let mut res = ZEROS;
    for i in 0..VLEN {
        res[i] = x[i] - y[i];
    }
    res
}

fn scale2(k: f64, x: Vecf64) -> Vecf64 {
    let mut res = ZEROS;
    for i in 0..VLEN {
        res[i] = k * x[i];
    }
    res
}

/// One bit per lane, set when that lane's point escapes.
fn mbrot8(cr: Vecf64, ci: Vecf64) -> u8 {
    let mut zr = ZEROS;
    let mut zi = ZEROS;
    let mut esc_bits = 0u8;
    for _ in 0..MAX_ITER {
        let rr = mul2(zr, zr);
        let ii = mul2(zi, zi);
        let mag = add2(rr, ii);
        for (i, m) in mag.iter().enumerate() {
            // `!(m <= 4)`, as main.hd's loop condition, so a NaN escapes.
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(*m <= 4.0) {
                esc_bits |= 128 >> i;
            }
        }
        if esc_bits == 0xff {
            break;
        }
        let zi2 = mul2(scale2(2.0, zr), zi);
        zr = add2(sub2(rr, ii), cr);
        zi = add2(zi2, ci);
    }
    esc_bits
}

fn main() {
    let size = SIZE as f64;
    let xvals: Vec<f64> = (0..SIZE).map(|x| 2.0 * x as f64 / size - 1.5).collect();
    let mut inside = 0u32;
    for y in 0..SIZE {
        let ci = [2.0 * y as f64 / size - 1.0; VLEN];
        for cr in xvals.as_chunks::<VLEN>().0 {
            inside += (!mbrot8(*cr, ci)).count_ones();
        }
    }
    println!("{inside}");
}
