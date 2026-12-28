// Copied from tvpipe (Apache-2.0). See README.md.

#![allow(dead_code)]

pub mod airplay;
pub mod error;
pub mod storage;

pub mod net {
    pub mod device;
    pub mod discover;
    pub mod dns;
    pub mod iface;
    pub mod mdns;
}
pub mod util {
    pub mod bytes;
    pub mod hex;
}
