//! `fromHashOf` seeds: Java derives named random streams from the MD5 of a name.
//!
//! `PositionalRandomFactory::from_hash(hash)` XORs the two big-endian halves of
//! `md5(name)` into the factory's seed. Both the AOT compiler and runtime loader resolve names before sampling.

use md5::{Digest, Md5};

/// `(high 64 bits, low 64 bits)` of `md5(name)`, big-endian, as Java reads them.
pub fn hash_of(name: &str) -> (u64, u64) {
    let digest = Md5::digest(name.as_bytes());
    let mut lo = [0u8; 8];
    let mut hi = [0u8; 8];
    lo.copy_from_slice(&digest[..8]);
    hi.copy_from_slice(&digest[8..]);
    (u64::from_be_bytes(lo), u64::from_be_bytes(hi))
}
