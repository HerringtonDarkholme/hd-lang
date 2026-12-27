//! How the store keeps a body's block: without the zero bytes, which are most
//! of the block's words. The coding is Cap'n Proto's packing without its runs:
//! each eight bytes are a byte that says which of them are not zero, then
//! those.

use hd_base::wire::{Reader, Writer};

use crate::tir::u32_of;

/// How many bytes one tag is about.
const GROUP: usize = 8;

/// Writes `bytes`, their count first. Cost: one pass, and at most a ninth
/// more bytes than there are.
pub(crate) fn pack(bytes: &[u8], w: &mut Writer) {
    w.len_of(bytes);
    let at = w.bytes.len();
    w.u32(0);
    w.bytes.reserve(bytes.len() / 2);
    for group in bytes.chunks(GROUP) {
        let mut out = [0; GROUP + 1];
        let mut n = 1;
        for (bit, &byte) in group.iter().enumerate() {
            out[n] = byte;
            out[0] |= u8::from(byte != 0) << bit;
            n += usize::from(byte != 0);
        }
        w.bytes.extend_from_slice(&out[..n]);
    }
    let size = u32_of(w.bytes.len() - at - 4);
    w.bytes[at..at + 4].copy_from_slice(&size.to_le_bytes());
}

/// Adds what [`pack`] was given to `out`; `None` when `r` does not read so.
/// Cost: one pass; bytes that lie about their count allocate no more than
/// eight times what is there.
pub(crate) fn unpack(r: &mut Reader<'_>, out: &mut Vec<u8>) -> Option<()> {
    let mut left = r.u32() as usize;
    let mut packed = r.blob();
    if !r.ok() || left.div_ceil(GROUP) > packed.len() {
        return None;
    }
    out.reserve(left);
    while left > 0 {
        let group = next(&mut packed)?;
        let n = left.min(GROUP);
        // A bit past the end of the last group is not what `pack` writes.
        if group[n..].iter().any(|&byte| byte != 0) {
            return None;
        }
        out.extend_from_slice(&group[..n]);
        left -= n;
    }
    packed.is_empty().then_some(())
}

/// The first `N` groups of what [`pack`] was given; `None` where it had less.
pub(crate) fn start<const N: usize>(r: &mut Reader<'_>) -> Option<[[u8; GROUP]; N]> {
    let size = r.u32() as usize;
    let mut packed = r.blob();
    let mut out = [[0; GROUP]; N];
    for group in &mut out {
        *group = next(&mut packed)?;
    }
    (r.ok() && size >= N * GROUP).then_some(out)
}

/// Takes one group from `packed`.
fn next(packed: &mut &[u8]) -> Option<[u8; GROUP]> {
    let (&tag, rest) = packed.split_first()?;
    let (kept, rest) = rest.split_at_checked(tag.count_ones() as usize)?;
    let mut group = [0; GROUP];
    let mut kept = kept.iter();
    for (bit, byte) in group.iter_mut().enumerate() {
        if tag >> bit & 1 == 1 {
            *byte = *kept.next()?;
        }
    }
    *packed = rest;
    Some(group)
}

#[cfg(test)]
mod tests {
    use super::{GROUP, pack, start, unpack};
    use hd_base::wire::{Reader, Writer};

    fn packed(bytes: &[u8]) -> Vec<u8> {
        let mut w = Writer::default();
        pack(bytes, &mut w);
        w.bytes
    }

    #[test]
    fn a_block_reads_back_and_its_zeros_cost_little() {
        for n in [0, 1, 7, 8, 9, 64, 1001] {
            let small: Vec<u8> = (0..n).map(|i| if i % 4 == 0 { 7 } else { 0 }).collect();
            let full = vec![255; n];
            for bytes in [&small, &full] {
                let wire = packed(bytes);
                assert!(wire.len() <= 8 + n + n.div_ceil(8));
                let mut out = vec![9];
                let mut r = Reader::new(&wire);
                unpack(&mut r, &mut out).expect("it reads back");
                assert!(r.at_end());
                assert_eq!((out[0], &out[1..]), (9, &bytes[..]));
                let head = start::<2>(&mut Reader::new(&wire));
                let head = head.map(|head| head.concat());
                assert_eq!(head.as_deref(), bytes.get(..2 * GROUP));
            }
            // Words under 256 take three bytes of eight.
            assert!(packed(&small).len() <= 8 + 3 * n.div_ceil(8));
        }
    }

    #[test]
    fn a_damaged_block_is_refused() {
        let wire = packed(&[1, 0, 0, 0, 2, 0, 0, 0, 3, 0]);
        for end in 0..wire.len() {
            assert!(unpack(&mut Reader::new(&wire[..end]), &mut Vec::new()).is_none());
        }
        for (at, byte) in [(0, 255), (0, 8), (3, 255), (4, 1), (8, 0), (11, 5)] {
            let mut bad = wire.clone();
            bad[at] = byte;
            assert!(
                unpack(&mut Reader::new(&bad), &mut Vec::new()).is_none(),
                "byte {at} as {byte}"
            );
        }
    }
}
