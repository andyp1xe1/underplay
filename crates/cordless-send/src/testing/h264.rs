use super::vectors::decode;

pub(crate) fn keyframe() -> Vec<u8> {
    let sps = decode("2742001f898a300a00b74d40434041e10084d0").unwrap();
    let pps = [0x68, 0xcb, 0x8c, 0xb2];
    let slice = [0x65, 0x88, 1, 2];
    [
        &[0, 0, 0, 1][..],
        &sps,
        &[0, 0, 0, 1],
        &pps,
        &[0, 0, 1],
        &slice,
    ]
    .concat()
}

pub(crate) fn frame(n: u8) -> Vec<u8> {
    vec![0, 0, 0, 1, 0x41, 0x9a, n, 0x80]
}

pub(crate) fn with_lengths<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for u in units {
        out.extend((u.len() as u32).to_be_bytes());
        out.extend(u);
    }
    out
}
