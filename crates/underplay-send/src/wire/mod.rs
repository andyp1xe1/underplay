// Adapted from tvpipe (Apache-2.0), commit 22111c0: `codec/bplist.rs`,
// `codec/tlv8.rs`, `net/http.rs`, `net/rtsp.rs`, `media/h264.rs`,
// `net/dns.rs`.

pub(crate) mod dns;
pub(crate) mod h264;
pub(crate) mod plist;
pub(crate) mod rtsp;
pub(crate) mod tlv;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Malformed(pub &'static str);

pub(crate) type Result<T> = std::result::Result<T, Malformed>;

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
