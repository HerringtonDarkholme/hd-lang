# Module `std.crypto.cipher`

Authenticated encryption with AES-GCM, and AES counter mode.

std.crypto.cipher.Block  pub trait Block  A block cipher that `std.crypto.cipher.Gcm` and `std.crypto.cipher.Ctr` can run on; `Aes` is the one provided.
std.crypto.cipher.CipherError  pub enum CipherError  Why a GCM setup was rejected, or why a message did not authenticate.
std.crypto.cipher.Gcm  pub struct Gcm[B < Block]  AES in Galois/Counter Mode: encryption with a built-in authentication tag.
std.crypto.cipher.Ctr  pub struct Ctr[B < Block]  AES counter mode: a stream cipher that XORs the data with a keystream.
