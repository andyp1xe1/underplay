// ITU-T H.264: SPS 7.3.2.1.1, cropping 7.4.2.1.1, emulation prevention 7.4.1,
// Exp-Golomb codes 9.1.

use super::{Malformed, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NalType {
    Slice,
    Keyframe,
    Sps,
    Pps,
    Delimiter,
    Other,
}

impl NalType {
    pub(crate) fn of(unit: &[u8]) -> NalType {
        match unit.first().map(|b| b & 31) {
            Some(1..=4) => NalType::Slice,
            Some(5) => NalType::Keyframe,
            Some(7) => NalType::Sps,
            Some(8) => NalType::Pps,
            Some(9) => NalType::Delimiter,
            _ => NalType::Other,
        }
    }
}

pub(crate) fn nal_units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = after_start_code(stream);
    std::iter::from_fn(move || {
        let unit = rest?;
        let next = find_start_code(unit);
        rest = next.map(|n| &unit[n + 3..]);
        let unit = &unit[..next.unwrap_or(unit.len())];
        let zeros = unit.iter().rev().take_while(|&&b| b == 0).count();
        Some(&unit[..unit.len() - zeros])
    })
    .filter(|u| !u.is_empty())
}

fn find_start_code(data: &[u8]) -> Option<usize> {
    let mut end = 2;
    while let Some(&byte) = data.get(end) {
        match byte {
            0 => end += 1,
            1 if data[end - 2..end] == [0, 0] => return Some(end - 2),
            _ => end += 3,
        }
    }
    None
}

fn after_start_code(stream: &[u8]) -> Option<&[u8]> {
    let at = find_start_code(stream)?;
    Some(&stream[at + 3..])
}

pub(crate) fn picture_size(sps: &[u8]) -> Result<(u32, u32)> {
    let [_, profile, _, _, rest @ ..] = sps else {
        return Err(Malformed("h264: truncated SPS"));
    };
    let mut b = BitReader::new(rest);
    b.ue()?;
    let mut chroma = 1;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.bit()?;
        }
        b.ue()?;
        b.ue()?;
        b.bit()?;
        if b.bit()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? {
                    b.skip_scaling_list(if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => b.ue().map(drop)?,
        1 => {
            b.bit()?;
            b.ue()?;
            b.ue()?;
            for _ in 0..b.ue()?.min(255) {
                b.ue()?;
            }
        }
        _ => {}
    }
    b.ue()?;
    b.bit()?;
    let columns = b.ue()? as u64 + 1;
    let rows = b.ue()? as u64 + 1;
    let whole_frames = b.bit()?;
    if !whole_frames {
        b.bit()?;
    }
    b.bit()?;
    let mut crop = [0u64; 4];
    if b.bit()? {
        for c in &mut crop {
            *c = b.ue()? as u64;
        }
    }
    let fields = if whole_frames { 1 } else { 2 };
    let step_x = if matches!(chroma, 1 | 2) { 2 } else { 1 };
    let step_y = if chroma == 1 { 2 } else { 1 } * fields;
    let width = (columns * 16).checked_sub((crop[0] + crop[1]) * step_x);
    let height = (rows * 16 * fields).checked_sub((crop[2] + crop[3]) * step_y);
    match (width, height) {
        (Some(w @ 1..=16_384), Some(h @ 1..=16_384)) => Ok((w as u32, h as u32)),
        _ => Err(Malformed("h264: invalid picture size")),
    }
}

struct BitReader {
    data: Vec<u8>,
    at: usize,
}

impl BitReader {
    fn new(unit: &[u8]) -> BitReader {
        let mut data = Vec::with_capacity(unit.len());
        let mut zeros = 0;
        for &b in unit {
            if b == 3 && zeros >= 2 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            data.push(b);
        }
        BitReader { data, at: 0 }
    }

    fn bit(&mut self) -> Result<bool> {
        let byte = self
            .data
            .get(self.at / 8)
            .ok_or(Malformed("h264: truncated SPS"))?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Ok(bit == 1)
    }

    fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return Err(Malformed("h264: Exp-Golomb code too long"));
            }
        }
        let mut n = 1u64;
        for _ in 0..zeros {
            n = n << 1 | self.bit()? as u64;
        }
        Ok((n - 1) as u32)
    }

    fn se(&mut self) -> Result<i64> {
        let n = self.ue()? as i64;
        Ok(if n % 2 == 0 { -n / 2 } else { (n + 1) / 2 })
    }

    fn skip_scaling_list(&mut self, len: usize) -> Result<()> {
        let (mut last, mut next) = (8, 8);
        for _ in 0..len {
            if next != 0 {
                next = (last + self.se()?).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    #[test]
    fn splits_nal_units() {
        let stream = [
            &[0, 0, 0, 1, 0x67, 1, 2][..],
            &[0, 0, 1, 0x68, 3],
            &[0, 0, 0, 1, 0x65, 0, 0, 3, 0, 7, 0, 0],
            &[0, 0, 1, 0x41, 9],
        ]
        .concat();
        let found: Vec<&[u8]> = nal_units(&stream).collect();
        assert_eq!(
            found,
            [
                &[0x67, 1, 2][..],
                &[0x68, 3],
                &[0x65, 0, 0, 3, 0, 7],
                &[0x41, 9]
            ]
        );
        let kinds: Vec<NalType> = found.iter().map(|u| NalType::of(u)).collect();
        assert_eq!(
            kinds,
            [
                NalType::Sps,
                NalType::Pps,
                NalType::Keyframe,
                NalType::Slice
            ]
        );
        for none in [&[][..], &[1, 2, 3], &[0, 0, 1], &[0, 0, 0, 1, 0, 0]] {
            assert_eq!(nal_units(none).count(), 0);
        }
    }

    #[test]
    fn start_code_search_matches_a_simple_one() {
        for n in 0..4u32.pow(8) {
            let data: Vec<u8> = (0..8).map(|i| (n >> (2 * i) & 3) as u8).collect();
            let simple = data.windows(3).position(|w| w == [0, 0, 1]);
            assert_eq!(find_start_code(&data), simple, "{data:?}");
        }
    }

    #[test]
    fn sps_vectors() {
        let all = vectors::load("h264/sps.txt");
        assert!(all.len() > 5);
        for v in all {
            let sps = v.hex("sps");
            let size = (v.parse("width"), v.parse("height"));
            assert_eq!(picture_size(&sps), Ok(size), "{}", v.name());
            for cut in 0..sps.len() {
                let _ = picture_size(&sps[..cut]);
            }
        }
    }
}
