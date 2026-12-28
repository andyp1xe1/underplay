// Adapted from tvpipe (Apache-2.0), commit 22111c0: `airplay/keys.rs`, `airplay/secure.rs`,
// `airplay/timing.rs`, `airplay/mirror.rs`, `airplay/audio.rs`,
// `airplay/events.rs`, `airplay/info.rs`, `airplay/legacy_pair.rs`,
// `airplay/pairing.rs`, `airplay/policy.rs`, `airplay/setup.rs`.

pub(crate) mod audio;
pub(crate) mod channel;
pub(crate) mod events;
pub(crate) mod features;
#[cfg(test)]
mod fuzz;
pub(crate) mod info;
pub(crate) mod keys;
pub(crate) mod legacy;
pub(crate) mod pairing;
pub(crate) mod quirks;
pub(crate) mod setup;
pub(crate) mod time;
pub(crate) mod video;
