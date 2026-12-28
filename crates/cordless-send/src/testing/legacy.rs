use crate::airplay::keys::legacy_verify;
use crate::system::crypto::{ed25519_verify, AesCtr, Ed25519KeyPair, X25519KeyPair};
use crate::system::random::SystemRandom;

type Pending = ([u8; 32], [u8; 32], [u8; 32], AesCtr);

pub(crate) struct RawReceiver {
    pub(crate) key: Ed25519KeyPair,
    controller: Option<[u8; 32]>,
    verify: Option<Pending>,
    pub(crate) verified: Option<Vec<u8>>,
}

impl RawReceiver {
    pub(crate) fn new(seed: [u8; 32]) -> RawReceiver {
        RawReceiver {
            key: Ed25519KeyPair::from_seed(&seed).unwrap(),
            controller: None,
            verify: None,
            verified: None,
        }
    }

    pub(crate) fn setup(&mut self, body: &[u8]) -> Option<Vec<u8>> {
        self.controller = Some(body.try_into().ok()?);
        Some(self.key.public_key().to_vec())
    }

    pub(crate) fn verify(&mut self, body: &[u8]) -> Option<Vec<u8>> {
        match body.first()? {
            1 if body.len() == 68 => {
                let theirs: [u8; 32] = body[4..36].try_into().ok()?;
                let ctl: [u8; 32] = body[36..68].try_into().ok()?;
                if self.controller.is_some_and(|c| c != ctl) {
                    return None;
                }
                self.controller = Some(ctl);
                let eph = X25519KeyPair::new(&mut SystemRandom).ok()?;
                let ours = eph.public;
                let s = eph.agree(&theirs).ok()?;
                let (k, iv) = legacy_verify(&s);
                let mut ctr = AesCtr::new(&k, &iv);
                let mut sig = self.key.sign(&[&ours[..], &theirs[..]].concat()).to_vec();
                ctr.apply(&mut sig);
                self.verify = Some((s, ours, theirs, ctr));
                Some([&ours[..], &sig].concat())
            }
            0 if body.len() == 68 => {
                let (s, ours, theirs, mut ctr) = self.verify.take()?;
                let mut sig = body[4..].to_vec();
                ctr.apply(&mut sig);
                ed25519_verify(&self.controller?, &[&theirs[..], &ours[..]].concat(), &sig).ok()?;
                self.verified = Some(s.to_vec());
                Some(Vec::new())
            }
            _ => None,
        }
    }
}
