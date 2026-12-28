use super::channel::Channel;
use super::events::Event;
use super::info::Info;
use super::keys::ChannelKeys;
use super::legacy;
use super::pairing::{message, Identity, Peer, SetupChallenge, SetupKey, Verify};
use super::setup::{AudioPorts, SessionResponse};
use super::video::AccessUnit;
use crate::system::random::Seeded;
use crate::tvpipe::util::vectors;
use crate::wire::plist::Plist;
use crate::wire::tlv::tag;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn mutate(&mut self, seed: &[u8]) -> Vec<u8> {
        let mut v = seed.to_vec();
        for _ in 0..1 + self.below(6) {
            let i = self.below(v.len() + 1);
            match self.below(4) {
                0 if i < v.len() => v[i] ^= 1 << self.below(8),
                1 if i < v.len() => v[i] = [0, 1, 0xff, 0x7f, 2][self.below(5)],
                2 => v.truncate(i),
                _ => v.insert(i, self.next() as u8),
            }
        }
        v
    }
}

#[test]
fn pairing_messages() {
    let m2 = message(2)
        .with(tag::SALT, [1; 16])
        .with(tag::PUBLIC_KEY, [0x55; 384]);
    let m6 = message(6).with(tag::ENCRYPTED_DATA, [9; 150]);
    let v2 = message(2)
        .with(tag::PUBLIC_KEY, [4; 32])
        .with(tag::ENCRYPTED_DATA, [5; 120]);
    let [m2, m6, v2] = [m2, m6, v2].map(|m| m.to_bytes());
    let mut random = Seeded(0);
    let identity = Identity::new(&mut random).unwrap();
    let peer = Peer {
        id: b"id".to_vec(),
        key: [1; 32],
    };
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..1000 {
        let _ = SetupChallenge::parse(&rng.mutate(&m2));
        let _ = SetupKey([7; 64]).receiver(&rng.mutate(&m6));
        let (verify, _) = Verify::start(&mut random).unwrap();
        let _ = verify.answer(&rng.mutate(&v2), &identity, &peer);
        let (verify, _) = legacy::Verify::start(&identity, &mut random).unwrap();
        let _ = verify.answer(&rng.mutate(&[4; 96]), &identity, &peer.key);
    }
}

#[test]
fn rejects_invalid_srp_keys() {
    for key in [vec![0; 384], vec![0xff; 384], vec![0xff; 400]] {
        let m2 = message(2)
            .with(tag::SALT, [1; 16])
            .with(tag::PUBLIC_KEY, key);
        let challenge = SetupChallenge::parse(&m2.to_bytes()).unwrap();
        assert!(challenge.answer("1234", &mut Seeded(0)).is_err());
    }
}

#[test]
fn receiver_messages() {
    let session = vectors::load("airplay-mirror/appletv-session.txt");
    let bodies: Vec<Vec<u8>> = session
        .iter()
        .flat_map(|b| ["response_bplist", "body_bplist"].map(|k| b.get(k).map(|_| b.hex(k))))
        .flatten()
        .collect();
    assert!(!bodies.is_empty());
    let mut rng = Rng(42);
    for _ in 0..1000 {
        for body in &bodies {
            let body = rng.mutate(body);
            let _ = Info::from_bytes(&body);
            let _ = Event::from_command(&body);
            if let Ok(p) = Plist::from_bytes(&body) {
                let _ = (SessionResponse::parse(&p), AudioPorts::parse(&p));
            }
        }
    }
}

#[test]
fn streams() {
    let keys = ChannelKeys::control(b"k");
    let wire = Channel::new(&keys.swapped()).encrypt(&[7; 60]);
    let unit = [
        0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 1, 0, 0, 1, 0x65, 9, 9,
    ];
    let mut rng = Rng(7);
    for _ in 0..2000 {
        let mut channel = Channel::new(&keys);
        let pieces = 1 + rng.below(50);
        for chunk in rng.mutate(&wire).chunks(pieces) {
            if channel.decrypt(chunk).is_err() {
                break;
            }
        }
        let _ = AccessUnit::parse(&rng.mutate(&unit));
    }
}
