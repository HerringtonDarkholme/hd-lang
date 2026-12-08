// map-count: build a text of 2.5M words, split it, count each word.
//
// Ported from main.hd: one text built in a `String`, split on spaces, and
// counted in a hash map hashed by foldhash, as hd's Map is. The map is std's
// `HashMap` (SwissTable); its keys borrow the words from the text.

// The repository's clippy.toml bans std's maps for their random seed; these
// take foldhash's fixed seed.
#![allow(clippy::disallowed_types)]

use std::collections::HashMap;
use std::fmt::Write;

use foldhash::FixedState;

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
    let mut counts: HashMap<&str, i64, FixedState> = HashMap::default();
    for word in text.split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut squares: i64 = 0;
    for c in counts.values() {
        squares += c * c;
    }
    println!("{} {squares}", counts.len());
}

// foldhash 0.2's `fast` hasher, the hash hd's Map and Set use (lib/std/rt/
// hash.hd), ported std-only with a fixed seed: Orson Peters' foldhash
// (Zlib/Apache-2.0/MIT), https://github.com/orlp/foldhash. Integer writes
// fill a 128-bit sponge; a byte slice folds through the short or long path.
mod foldhash {
    use std::hash::{BuildHasher, Hasher};

    const SEED0: u64 = 13883517620612518109;
    const SEED1: u64 = 4577018097722394903;
    const SEED2: u64 = 10526836309316205339;
    const SEED3: u64 = 15073842237943035308;
    const SEED4: u64 = 3458046377305235383;
    const SEED5: u64 = 13322122606961655446;
    // foldhash's ARBITRARY3, the seed of `FixedState::default()`.
    const FIXED: u64 = 589684135938649225;

    #[inline(always)]
    fn folded_multiply(x: u64, y: u64) -> u64 {
        let full = (x as u128) * (y as u128);
        (full as u64) ^ ((full >> 64) as u64)
    }

    #[inline(always)]
    fn word8(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
    }

    #[inline(always)]
    fn word4(bytes: &[u8], at: usize) -> u64 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes")) as u64
    }

    #[inline(always)]
    fn hash_bytes_short(bytes: &[u8], accumulator: u64) -> u64 {
        let len = bytes.len();
        let mut s0 = accumulator;
        let mut s1 = SEED1;
        if len >= 8 {
            s0 ^= word8(bytes, 0);
            s1 ^= word8(bytes, len - 8);
        } else if len >= 4 {
            s0 ^= word4(bytes, 0);
            s1 ^= word4(bytes, len - 4);
        } else if len > 0 {
            s0 ^= bytes[0] as u64;
            s1 ^= ((bytes[len - 1] as u64) << 8) | bytes[len / 2] as u64;
        }
        folded_multiply(s0, s1)
    }

    #[cold]
    fn hash_bytes_long(mut bytes: &[u8], accumulator: u64) -> u64 {
        let mut s0 = accumulator;
        let mut s1 = s0.wrapping_add(SEED1);
        if bytes.len() > 128 {
            let mut s2 = s0.wrapping_add(SEED2);
            let mut s3 = s0.wrapping_add(SEED3);
            if bytes.len() > 256 {
                let mut s4 = s0.wrapping_add(SEED4);
                let mut s5 = s0.wrapping_add(SEED5);
                loop {
                    s0 = folded_multiply(word8(bytes, 0) ^ s0, word8(bytes, 48) ^ SEED0);
                    s1 = folded_multiply(word8(bytes, 8) ^ s1, word8(bytes, 56) ^ SEED0);
                    s2 = folded_multiply(word8(bytes, 16) ^ s2, word8(bytes, 64) ^ SEED0);
                    s3 = folded_multiply(word8(bytes, 24) ^ s3, word8(bytes, 72) ^ SEED0);
                    s4 = folded_multiply(word8(bytes, 32) ^ s4, word8(bytes, 80) ^ SEED0);
                    s5 = folded_multiply(word8(bytes, 40) ^ s5, word8(bytes, 88) ^ SEED0);
                    bytes = &bytes[96..];
                    if bytes.len() <= 256 {
                        break;
                    }
                }
                s0 ^= s4;
                s1 ^= s5;
            }
            loop {
                s0 = folded_multiply(word8(bytes, 0) ^ s0, word8(bytes, 32) ^ SEED0);
                s1 = folded_multiply(word8(bytes, 8) ^ s1, word8(bytes, 40) ^ SEED0);
                s2 = folded_multiply(word8(bytes, 16) ^ s2, word8(bytes, 48) ^ SEED0);
                s3 = folded_multiply(word8(bytes, 24) ^ s3, word8(bytes, 56) ^ SEED0);
                bytes = &bytes[64..];
                if bytes.len() <= 128 {
                    break;
                }
            }
            s0 ^= s2;
            s1 ^= s3;
        }
        let len = bytes.len();
        s0 = folded_multiply(word8(bytes, 0) ^ s0, word8(bytes, len - 16) ^ SEED0);
        s1 = folded_multiply(word8(bytes, 8) ^ s1, word8(bytes, len - 8) ^ SEED0);
        if len >= 32 {
            s0 = folded_multiply(word8(bytes, 16) ^ s0, word8(bytes, len - 32) ^ SEED0);
            s1 = folded_multiply(word8(bytes, 24) ^ s1, word8(bytes, len - 24) ^ SEED0);
            if len >= 64 {
                s0 = folded_multiply(word8(bytes, 32) ^ s0, word8(bytes, len - 48) ^ SEED0);
                s1 = folded_multiply(word8(bytes, 40) ^ s1, word8(bytes, len - 40) ^ SEED0);
                if len >= 96 {
                    s0 = folded_multiply(word8(bytes, 48) ^ s0, word8(bytes, len - 64) ^ SEED0);
                    s1 = folded_multiply(word8(bytes, 56) ^ s1, word8(bytes, len - 56) ^ SEED0);
                }
            }
        }
        s0 ^ s1
    }

    pub struct FoldHasher {
        accumulator: u64,
        sponge: u128,
        sponge_len: u32,
    }

    impl FoldHasher {
        #[inline(always)]
        fn write_num(&mut self, value: u64, bits: u32) {
            if self.sponge_len + bits > 128 {
                let lo = self.sponge as u64;
                let hi = (self.sponge >> 64) as u64;
                self.accumulator = folded_multiply(lo ^ self.accumulator, hi ^ SEED0);
                self.sponge = value as u128;
                self.sponge_len = bits;
            } else {
                self.sponge |= (value as u128) << self.sponge_len;
                self.sponge_len += bits;
            }
        }
    }

    impl Hasher for FoldHasher {
        #[inline(always)]
        fn write(&mut self, bytes: &[u8]) {
            let accumulator = self.accumulator.rotate_right(bytes.len() as u32);
            self.accumulator = if bytes.len() <= 16 {
                hash_bytes_short(bytes, accumulator)
            } else {
                hash_bytes_long(bytes, accumulator)
            };
        }

        #[inline(always)]
        fn write_u8(&mut self, value: u8) {
            self.write_num(value as u64, 8);
        }

        #[inline(always)]
        fn write_u16(&mut self, value: u16) {
            self.write_num(value as u64, 16);
        }

        #[inline(always)]
        fn write_u32(&mut self, value: u32) {
            self.write_num(value as u64, 32);
        }

        #[inline(always)]
        fn write_u64(&mut self, value: u64) {
            self.write_num(value, 64);
        }

        #[inline(always)]
        fn write_usize(&mut self, value: usize) {
            self.write_num(value as u64, usize::BITS);
        }

        #[inline(always)]
        fn finish(&self) -> u64 {
            if self.sponge_len > 0 {
                let lo = self.sponge as u64;
                let hi = (self.sponge >> 64) as u64;
                folded_multiply(lo ^ self.accumulator, hi ^ SEED0)
            } else {
                self.accumulator
            }
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct FixedState;

    impl BuildHasher for FixedState {
        type Hasher = FoldHasher;

        #[inline(always)]
        fn build_hasher(&self) -> FoldHasher {
            FoldHasher {
                accumulator: FIXED,
                sponge: 0,
                sponge_len: 0,
            }
        }
    }
}
