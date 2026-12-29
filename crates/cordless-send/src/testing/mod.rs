// Adapted from tvpipe (Apache-2.0), commit 22111c0: `airplay/fake_mirror.rs`,
// `airplay/pairing/fake.rs`, `airplay/legacy_pair.rs`, `util/vectors.rs`.

#[cfg(test)]
pub(crate) mod h264;
pub(crate) mod legacy;
pub(crate) mod network;
pub(crate) mod pairing;
pub(crate) mod receiver;
#[cfg(test)]
mod tool;
#[cfg(test)]
pub(crate) mod vectors;
