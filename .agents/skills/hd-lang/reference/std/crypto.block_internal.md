# Module `std.crypto.block_internal`

The block-hash framing that `std.crypto`'s digests share.

std.crypto.block_internal.BlockState  pub trait BlockState  A digest's chaining value and compression function.
std.crypto.block_internal.BlockHash  pub struct BlockHash[S < BlockState]  A hash computation over state `S` that takes its input in pieces.
