use crate::tvpipe::util::hex;

pub(crate) fn keyframe() -> Vec<u8> {
    let sps = hex::decode("2742001f898a300a00b74d40434041e10084d0").unwrap();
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
