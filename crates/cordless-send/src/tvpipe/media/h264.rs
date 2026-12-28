use crate::tvpipe::error::Result;
use crate::tvpipe::util::bytes::Reader;

/// NAL unit types we care about (H.264 Table 7-1).
pub mod nal_type {
    pub const NON_IDR: u8 = 1;
    pub const IDR: u8 = 5;
    pub const SEI: u8 = 6;
    pub const SPS: u8 = 7;
    pub const PPS: u8 = 8;
    pub const AUD: u8 = 9;
    pub const SPS_EXT: u8 = 13;
}

/// The `nal_unit_type` of a NAL unit (its first byte's low 5 bits).
pub fn nal_unit_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| b & 0x1f)
}

/// Iterates the NAL units of an AVCC buffer (big-endian length prefixes of
/// `length_size` bytes). Yields an error once and then stops if a length
/// runs past the end.
pub struct AvccNals<'a> {
    r: Reader<'a>,
    length_size: usize,
    failed: bool,
}

impl<'a> Iterator for AvccNals<'a> {
    type Item = Result<&'a [u8]>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.r.is_at_end() {
            return None;
        }
        if !matches!(self.length_size, 1 | 2 | 4) {
            self.failed = true;
            return Some(Err(self.r.error("invalid NAL length size")));
        }
        let rv = self
            .r
            .uint_be(self.length_size)
            .and_then(|len| self.r.bytes(len as usize));
        if rv.is_err() {
            self.failed = true;
        }
        Some(rv)
    }
}

/// NAL units of an AVCC buffer. `length_size` must be 1, 2 or 4 (from the
/// `avcC` record); anything else yields an error.
pub fn avcc_nals(data: &[u8], length_size: usize) -> AvccNals<'_> {
    AvccNals {
        r: Reader::new(data, "h264 avcc"),
        length_size,
        failed: false,
    }
}
