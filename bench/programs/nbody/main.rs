// nbody (benchmarks game). Prints trunc(energy * 1e9) before and after.
//
// Adapted from the Computer Language Benchmarks Game nbody Rust program
// (contributed by the Rust Project Developers and TeXitoi; 3-Clause BSD),
// https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/nbody-rust-1.html
// The bodies are the same fixed array and pair walk. The arithmetic is
// main.hd's, operation for operation, so the floats round as hd's do: an
// initial velocity is v * DAYS, a mass m * 4 * PI * PI, and a velocity step
// subtracts dx * mj * mag. See SOURCE.md.

// The initial conditions keep the published literals' digits.
#![allow(clippy::excessive_precision)]

use std::f64::consts::PI;

const STEPS: usize = 7_000_000;
const DAYS: f64 = 365.24;
const N_BODIES: usize = 5;

#[derive(Clone, Copy)]
struct Planet {
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    mass: f64,
}

const fn body(x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, mass: f64) -> Planet {
    Planet {
        x,
        y,
        z,
        vx: vx * DAYS,
        vy: vy * DAYS,
        vz: vz * DAYS,
        mass: mass * 4.0 * PI * PI,
    }
}

static BODIES: [Planet; N_BODIES] = [
    // Sun
    body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0),
    // Jupiter
    body(
        4.84143144246472090e+00,
        -1.16032004402742839e+00,
        -1.03622044471123109e-01,
        1.66007664274403694e-03,
        7.69901118419740425e-03,
        -6.90460016972063023e-05,
        9.54791938424326609e-04,
    ),
    // Saturn
    body(
        8.34336671824457987e+00,
        4.12479856412430479e+00,
        -4.03523417114321381e-01,
        -2.76742510726862411e-03,
        4.99852801234917238e-03,
        2.30417297573763929e-05,
        2.85885980666130812e-04,
    ),
    // Uranus
    body(
        1.28943695621391310e+01,
        -1.51111514016986312e+01,
        -2.23307578892655734e-01,
        2.96460137564761618e-03,
        2.37847173959480950e-03,
        -2.96589568540237556e-05,
        4.36624404335156298e-05,
    ),
    // Neptune
    body(
        1.53796971148509165e+01,
        -2.59193146099879641e+01,
        1.79258772950371181e-01,
        2.68067772490389322e-03,
        1.62824170038242295e-03,
        -9.51592254519715870e-05,
        5.15138902046611451e-05,
    ),
];

fn advance(bodies: &mut [Planet; N_BODIES], dt: f64, steps: usize) {
    for _ in 0..steps {
        // Pops each body off the head of the slice and pairs it with the
        // rest, as upstream's `shift_mut_ref` does.
        let mut rest: &mut [Planet] = bodies;
        while let Some((bi, tail)) = std::mem::take(&mut rest).split_first_mut() {
            for bj in tail.iter_mut() {
                let dx = bi.x - bj.x;
                let dy = bi.y - bj.y;
                let dz = bi.z - bj.z;

                let d2 = dx * dx + dy * dy + dz * dz;
                let mag = dt / (d2 * d2.sqrt());

                let mi = bi.mass;
                let mj = bj.mass;
                bi.vx -= dx * mj * mag;
                bi.vy -= dy * mj * mag;
                bi.vz -= dz * mj * mag;
                bj.vx += dx * mi * mag;
                bj.vy += dy * mi * mag;
                bj.vz += dz * mi * mag;
            }
            // Every pair with `bi` is done, so its velocity is final.
            bi.x += dt * bi.vx;
            bi.y += dt * bi.vy;
            bi.z += dt * bi.vz;
            rest = tail;
        }
    }
}

fn energy(bodies: &[Planet; N_BODIES]) -> f64 {
    let mut e = 0.0;
    let mut bodies = bodies.iter();
    while let Some(bi) = bodies.next() {
        e += 0.5 * bi.mass * (bi.vx * bi.vx + bi.vy * bi.vy + bi.vz * bi.vz);
        for bj in bodies.clone() {
            let dx = bi.x - bj.x;
            let dy = bi.y - bj.y;
            let dz = bi.z - bj.z;
            e -= bi.mass * bj.mass / (dx * dx + dy * dy + dz * dz).sqrt();
        }
    }
    e
}

fn offset_momentum(bodies: &mut [Planet; N_BODIES]) {
    let solar = 4.0 * PI * PI;
    let mut px = 0.0;
    let mut py = 0.0;
    let mut pz = 0.0;
    for bi in bodies.iter() {
        px += bi.vx * bi.mass;
        py += bi.vy * bi.mass;
        pz += bi.vz * bi.mass;
    }
    let sun = &mut bodies[0];
    sun.vx = 0.0 - px / solar;
    sun.vy = 0.0 - py / solar;
    sun.vz = 0.0 - pz / solar;
}

fn main() {
    let mut bodies = BODIES;
    offset_momentum(&mut bodies);
    let before = (energy(&bodies) * 1e9) as i64;
    advance(&mut bodies, 0.01, STEPS);
    let after = (energy(&bodies) * 1e9) as i64;
    println!("{before} {after}");
}
