// Copied from tvpipe (Apache-2.0). See README.md.

#![allow(dead_code)]

pub mod airplay;
pub mod crypto;
pub mod error;
pub mod storage;
pub mod types;

pub mod codec {
    pub mod bplist;
    pub mod tlv8;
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
