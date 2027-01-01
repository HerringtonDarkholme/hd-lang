//! The copies of the static runtime (`src/bin/static_runtime/copy.rs`).

#[path = "../../src/bin/static_runtime/copy.rs"]
mod copy;

/// Copies within one buffer, as `copy_within` does: each length that has a
/// path of its own and those beside it, at each distance that makes the two
/// ranges overlap, and apart, and at each place within 16 bytes.
#[allow(unsafe_code)]
#[test]
fn a_copy_moves_its_bytes_and_no_others() {
    const SIZE: usize = 8192;
    let fresh: Vec<u8> = (0..SIZE)
        .map(|at| (at * 7 + at / 251).to_le_bytes()[0])
        .collect();
    let lengths = (0..=130).chain([255, 2016, 2047, 2048, 2049, 2063, 2500]);
    for length in lengths {
        for distance in (0..72).chain([length, length + 33]) {
            for (from, to) in [(300, 300 + distance), (300 + distance, 300)] {
                let (from, to) = (from + length % 16, to + length % 16);
                let mut want = fresh.clone();
                want.copy_within(from..from + length, to);
                let mut bytes = fresh.clone();
                let start = bytes.as_mut_ptr();
                // SAFETY: both ranges are in the buffer: 300 + 15 + 2533 + 2500
                // is less than its size.
                let answer =
                    unsafe { copy::memmove(start.add(to).cast(), start.add(from).cast(), length) };
                assert_eq!(answer as usize, start as usize + to);
                assert!(bytes == want, "{length} bytes from {from} to {to}");
            }
        }
    }
    let mut bytes = [0; 40];
    // SAFETY: both have 40 bytes.
    unsafe { copy::memcpy(bytes.as_mut_ptr().cast(), fresh.as_ptr().cast(), 40) };
    assert_eq!(bytes, fresh[..40]);
}
