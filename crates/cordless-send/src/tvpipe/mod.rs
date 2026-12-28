//! Code copied from tvpipe (Apache-2.0), trimmed to what sending needs.
//! Where it came from and what changed: `README.md` in this folder.
#![allow(dead_code)]

pub mod airplay;
pub mod error;
pub mod storage;
pub mod types;

pub mod codec {
    pub mod bplist;
    #[cfg(test)]
    mod fuzz;
    #[cfg(test)]
    pub mod json;
    pub mod tlv8;
}
pub mod crypto {
    pub mod aes;
    pub mod bigint;
    pub mod modes;
    pub mod ring;
    pub mod srp;
}
pub mod media {
    pub mod abr;
    pub mod clock;
    pub mod h264;
}
pub mod net {
    pub mod device;
    pub mod discover;
    pub mod dns;
    pub mod http;
    pub mod iface;
    pub mod mdns;
    pub mod rtsp;
}
pub mod util {
    pub mod bytes;
    pub mod hex;
    pub mod ratio;
    pub mod thread;
    pub mod time;
    pub mod timer;
    pub mod vectors;
}
