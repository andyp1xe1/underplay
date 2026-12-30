// SPDX-License-Identifier: LGPL-3.0-or-later
//
// Known answers from `internal/airplay/{fpsap_test.go,fairplay_vectors_test.go,fairplay_key_test.go}`
// in doubletake, commit be27776, and records made with it in `tests/vectors/fairplay`.

use super::md5::{self, Mutation};
use super::*;
use crate::system::crypto::aes_cbc_decrypt;
use crate::testing::vectors::{self, decode};

fn hex<const N: usize>(text: &str) -> [u8; N] {
    decode(text).unwrap().try_into().unwrap()
}

fn md5_le(state: &[u8; 16], block: &[u8; 64], mutation: Mutation) -> [u8; 16] {
    let words = md5::compress(md5::words_le(state), block, mutation);
    words.map(u32::to_le_bytes).concat().try_into().unwrap()
}

fn unwrap(session: &Session, wrapped: &[u8; 72]) -> [u8; 16] {
    let key = whitebox::wrapping_key(&session.local, &session.remote);
    let mask = wrapped[16..32].try_into().unwrap();
    let mut unwrapped: [u8; 16] = wrapped[56..].try_into().unwrap();
    aes_cbc_decrypt(&key, mask, &mut unwrapped);
    unwrapped
}

fn m4(m3: &[u8; 164]) -> Vec<u8> {
    [&header(4, 20)[..], &m3[TAIL..]].concat()
}

fn m2(mode: u8) -> Vec<u8> {
    [&header(2, 130)[..], &[2, mode], &[0x5a; 128]].concat()
}

fn sap_values(m: &[u8], mode: usize, start: usize) -> [u8; 128] {
    let value = m[start..start + 128].try_into().unwrap();
    message::decrypt(usize::from(m[mode]), value)
}

const CAPTURED_M2: &str = "46504c59030102000000008202034a114c26b77d4e2eec2c8f89fdb653b5b32d\
    3576bc176816d110a14c3f53c08dbb936183bfdfe0a4f3c12e85216003b46f738c40c54da6c436d29d1b\
    342d63c7b314309ae79a33bb1787709ef077cbfe4190117a3423e270fd1a2eac44da1a7934f59dc681d1\
    b70783f228c4d077c2d495f5285c3bf8df586fc2ebfe17fb5b65";

fn reference_local_sap() -> [u8; 128] {
    hex(
        "0001e4e3dd688293e6fa66b95ba41768e587c65f750218ff1be21543d573cefb\
         087bd36e0c6363c3c8242f4abcfa6d660b801032015405eb4ab04dda7aeff38f\
         fb36f4cfa48f0b5d92ae363f68b45925bbe6413ab6bdc4968f548d21e67d20f\
         1912b6820e53f1013cde29df7350a9b9fa7c51320aea62d2949786c87642e34ba",
    )
}

fn reference_receiver_sap() -> [u8; 128] {
    hex(
        "0001cc342a5e5b1a6773c20e21b8224df862481864ef810aae2e3703c8819c23\
         539de5f5d749bc5b7a266c496283ce7f03937ae1f616de0c15ff338ccaffb09e\
         aabbe40f5d5f558fb97f1731f8f7da60a0ec6579c33ea98312c3b67135a6694f\
         f82305d9ba5c615fa254d2b1834583cee42d4426c835a7a5f6c8421c0da3f1c7",
    )
}

#[test]
fn primitives() {
    let block: [u8; 64] = std::array::from_fn(|i| (i * 3 + 1) as u8);
    let key: [u8; 16] = std::array::from_fn(|i| i as u8);
    let digest = md5_le(&key, &block, Mutation::Kdf);
    assert_eq!(digest, hex("f6f728cb5a4397b675664f9291b859aa"));
    let hash = sap::sap_hash(&block);
    assert_eq!(hash, hex("75498a4e218773030e9cdf04f0c49367"));
}

#[test]
fn hashes_of_many_blocks() {
    let mut hashes = Vec::new();
    let mut state: u64 = 0x6a09e667f3bcc909;
    for _ in 0..64 {
        let block = std::array::from_fn(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        });
        hashes.extend(sap::sap_hash(&block));
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &hashes);
    let expected = "36ad2a7920076af59452d9f0c91e3b7d1aebc53f9143bd6819e39119d4535c92";
    assert_eq!(digest.as_ref(), decode(expected).unwrap());
}

#[test]
fn ciphers_of_every_mode() {
    let cases = [
        (
            "b66a3295ffa6b56e02ed1b3d67fef74b90fe148570de65e6773669126a4905d8405644cae0b2f5ed6109c099c7aea7398dac8d623fbd69b87242b374d98f89502bb5a63e29c46a8ed0e98466966191ec1e6c8675087fde21337db1c8fab4c21db824026335f6fc37e2e5b6f53357d06994bd383d6029a0aff654fb1521bcdde4",
            "f7dd1ccb9e745f7951a6e325d73a1f5f",
        ),
        (
            "0f95c6ddc8987eda18577da2db074e7c04715af8b3914a73be1b3d6c111953017ee0a39dfcab3e0d57f2f9fbd59c5e18101788c2ab8e3cbb403bcb48b53f3e5bf74f949e79fa5ca679df4bfcb33a69b1442675d03f948fe5bd0c5ffb64b73a5ab58f46d6baae097b599624147c2487991163ecffc4d966240f9526346a10fdb0",
            "b44ad891396f097aa309bc132f5b8889",
        ),
        (
            "40f18751b44d733e0aa0416401a7d3f40375fad3ce56900602578bca14660909820e6ef3a5e943cafef5370f72c52177d9b82278b414811201a3d99202bedcca26a4d1ad08bc2669f4bae6ca54b8a120d0425edb6082f51f5aecdb547bfdb319099c9ea2729ae6a1c4480827ce9991e273843cf1c7d74ebbebc2657659bcea9f",
            "d38cd8efecdb20f333273c4312d9b236",
        ),
        (
            "70a3c30edf0e1dfa1785ce4336ed547062672a47f714a0c1f89a83d95691103dfe5cf653d4cb8299793faf33fd0d4482ef5333b41ab094a90e1baf996bcf4989783f6918397fbacddaf00a2b97556dd8099841578bc5eb1444912b47298eaf356fdd6701bb3f64e725a80eb4c6f3556195de35c93e7cc703bdd24351468e9847",
            "769e2fe4c5ad7fbe6fd6772d00f529f4",
        ),
    ];
    let encrypted: [u8; 128] = std::array::from_fn(|i| ((i + 16) * 5 + 7) as u8);
    for (mode, (value, key)) in cases.into_iter().enumerate() {
        let decrypted = message::decrypt(mode, &encrypted);
        assert_eq!(decrypted, hex(value), "mode {mode}");
        assert_eq!(message::encrypt(mode, &decrypted), encrypted, "mode {mode}");
        let wrapping_key = whitebox::wrapping_key(&decrypted, &reference_receiver_sap());
        assert_eq!(wrapping_key, hex(key), "mode {mode}");
    }
}

#[test]
fn signing_keys_and_tails() {
    let local = reference_local_sap();
    let with = |i: usize, value: u8| {
        let mut remote = [0; 128];
        remote[i] = value;
        remote
    };
    let captured = decode(CAPTURED_M2).unwrap()[14..].try_into().unwrap();
    let signing_keys = [
        ([0; 128], "7e38958ffe4ed433743919fe7eb16376afa4eb9e"),
        (with(0, 1), "ea46797d726c6a9be43ffa72385ff97ce1c54f1b"),
    ];
    for (remote, expected) in signing_keys {
        let key = whitebox::descriptor(&local, &message::decrypt(3, &remote));
        assert_eq!(key, hex(expected));
    }
    let tails = [
        ([0; 128], "6f627565f3e77f5b5ede91beee7baf92e4241e0b"),
        ([0xff; 128], "dc2cc74f2ed55484f59f95b96082f0f5c017dd17"),
        (captured, "4b911e48af23d8406368aeafbb61bfcd569e3e55"),
        (with(0, 0x42), "9bfb9556b8659c2ac94b7ef9e587d71e159ea624"),
        (with(63, 0x42), "150d9fa4eb456e73ba48de5779c5c996b16b3b23"),
        (with(64, 0x42), "a167db30424ff8890d085c0f1c92b2c5cc06fc45"),
        (with(127, 0x42), "d246ec5e7adc8118994b8df77146529486ac7caf"),
    ];
    for (remote, expected) in tails {
        let tail = whitebox::m3_tail(&local, &message::decrypt(3, &remote));
        assert_eq!(tail, hex(expected));
    }
}

#[test]
fn captured_keys() {
    let m3 = decode("46504c590301030000000098018f1a9c7d0af257b31f21f5c2d2bc814c032d457835ad0b06250574bbc7ab4a58cca6eead2c911d7f3e1e7ed4c058955dff3d5ceef014387a985bdb34995015e3dfbdacc56047cb926e093b13e9fdb5e1eee317c018bbc87fc5453c7671647da686da3d564875d03f8aea9d60092de06110bc7be0c16f391c369c75344ae47f33acfcf10e63a9b58bfce215e96001c49e4be967c5067f2a").unwrap();
    let wrapped = hex("46504c59010201000000003c0000000088e4f82c8178c18b4751ac24b27c0c2a00000010c899dc6965c1081de6a9d966e2ba3e34548cdbc651c322db18dc22f58fe154a60aecee18");
    let remote = reference_receiver_sap();
    let local = sap_values(&m3, 12, 16);
    let key = unwrap(&Session { local, remote }, &wrapped);
    assert_eq!(key, hex("8e1214398d46d72e7b1b8e32f80c8bf0"));

    let m2 = decode("46504c5903010200000000820201cf32a25714b2524f8aa0ad7af164e37bcf4424e200047efc0ad67afcd95ded1c2730bb591b962ed63a9c4ded88ba8fc78de64d91ccfd5c7b56da88e31f5cceafc7431995a01665a54e1939d25b94db64b9e45d8d063e1e6af07e9656162b0efa404275ea5a44d9591c7256b9fbe6513898b80227721988571650942ad946688a").unwrap();
    let m3 = decode("46504c590301030000000098018f1a9c5b9228300aafe0b41f28b66a62a6cd62bf84eb623273dead10b1f034a8d568126faa133f6ad5ab91acda3839817b4d9530b679fee43ac9e950f6e7aaf1381bd2d3d5198a03bf5648890d19234270a3583e4651893be09c6c75463c42e544fec9abc9f7722a2cc254364365ef91ded76b8c00f9674b08920fb9401e4be6d52a33f2f9ed6fadb672be45c3cde5ad94f3fea5b32ee4").unwrap();
    assert_eq!(sap_values(&m2, 13, 14), remote);
    let local = sap_values(&m3, 12, 16);
    let signing_key = whitebox::descriptor(&local, &remote);
    assert_eq!(signing_key, hex("2fd95dc2c23122bc77c57b983a9188c4760db322"));
    let session = Session { local, remote };
    let wrapped = session.wrap(
        &hex("000102030405060708090a0b0c0d0e0f"),
        &hex("c853e777b9b65e7652d768d97c974f15"),
    );
    let expected = "46504c59010201000000003c00000000c853e777b9b65e7652d768d97c974f15\
                    000000102a53a0008888fe26bfb1e1f825f38f50d6730059";
    assert_eq!(wrapped[..56], decode(expected).unwrap());
}

#[test]
fn recorded_primitives() {
    let mut seen = [0; 3];
    for block in vectors::load("fairplay/primitives.txt") {
        let name = block.name();
        let bytes = |key: &str| block.hex(key);
        if block.get("hash").is_some() {
            let hash = sap::sap_hash(&bytes("block").try_into().unwrap());
            assert_eq!(hash.to_vec(), bytes("hash"), "{name}");
            seen[0] += 1;
        } else if block.get("mutation").is_some() {
            let mutation = match block.parse::<u8>("mutation") {
                0 => Mutation::Swap,
                1 => Mutation::Cycle,
                _ => Mutation::Kdf,
            };
            let state = bytes("state").try_into().unwrap();
            let digest = md5_le(&state, &bytes("block").try_into().unwrap(), mutation);
            assert_eq!(digest.to_vec(), bytes("out"), "{name}");
            seen[1] += 1;
        } else {
            let mode = block.parse("mode");
            let value = bytes("pt").try_into().unwrap();
            let encrypted = bytes("ct").try_into().unwrap();
            assert_eq!(message::encrypt(mode, &value), encrypted, "{name}");
            assert_eq!(message::decrypt(mode, &encrypted), value, "{name}");
            seen[2] += 1;
        }
    }
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
}

#[test]
fn recorded_sessions() {
    let blocks = vectors::load("fairplay/session.txt");
    assert!(blocks.len() >= 13);
    for block in blocks {
        let name = block.name();
        let handshake = Handshake::new(&block.hex("entropy").try_into().unwrap());
        assert_eq!(handshake.m1().to_vec(), block.hex("m1"), "{name}");
        let (m3, unconfirmed) = handshake.m3(&block.hex("m2")).unwrap();
        assert_eq!(m3.to_vec(), block.hex("m3"), "{name}");
        let session = unconfirmed.confirm(&m4(&m3)).unwrap();
        let key = block.hex("key").try_into().unwrap();
        let wrapped = session.wrap(&key, &block.hex("mask").try_into().unwrap());
        assert_eq!(wrapped.to_vec(), block.hex("ekey"), "{name}");
        assert_eq!(unwrap(&session, &wrapped), key, "{name}");
    }
}

#[test]
fn refuses_a_wrong_m2() {
    let is_accepted = |m2: &[u8]| Handshake::new(&[1; 126]).m3(m2).is_ok();
    assert!(is_accepted(&m2(3)));
    let with = |i: usize, value: u8| {
        let mut m2 = m2(3);
        m2[i] = value;
        m2
    };
    assert!(!is_accepted(&[]));
    assert!(!is_accepted(&m2(3)[..141]));
    assert!(!is_accepted(&[m2(3), vec![0]].concat()));
    for (i, value) in [(0, b'X'), (6, 4), (11, 0x81), (12, 1), (13, 4), (13, 0xff)] {
        assert!(!is_accepted(&with(i, value)), "{i} {value}");
    }
}

#[test]
fn refuses_a_wrong_m4() {
    let confirm = |change: fn(&mut Vec<u8>)| {
        let (m3, unconfirmed) = Handshake::new(&[2; 126]).m3(&m2(0)).unwrap();
        let mut m4 = m4(&m3);
        change(&mut m4);
        unconfirmed.confirm(&m4)
    };
    assert!(confirm(|_| ()).is_ok());
    assert!(confirm(|m4| m4[31] ^= 1).is_err());
    assert!(confirm(|m4| m4.truncate(31)).is_err());
    assert!(confirm(|m4| m4[6] = 3).is_err());
}

#[test]
fn accepts_any_bytes_without_a_panic() {
    let mut state: u64 = 0x243f6a8885a308d3;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2000 {
        let len = (next() % 200) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        if len >= 142 && next() % 2 == 0 {
            bytes.truncate(142);
            bytes[..HEADER_LEN].copy_from_slice(&header(2, 130));
            bytes[12] = 2;
        }
        if let Ok((_, unconfirmed)) = Handshake::new(&[3; 126]).m3(&bytes) {
            assert!(unconfirmed.confirm(&bytes).is_err());
        }
    }
}
