// Pairing of receivers without HAP. Messages are raw bytes, with signatures
// encrypted by one AES-CTR keystream.

use super::keys::legacy_verify;
use super::pairing::{Error, Identity, Result};
use crate::system::crypto::{ed25519_verify, AesCtr, Key, X25519KeyPair};
use crate::system::random::Random;

const VERIFY_START: [u8; 4] = [1, 0, 0, 0];
const VERIFY_FINISH: [u8; 4] = [0; 4];
const SIGNATURE: usize = 64;

pub(crate) fn setup_request(identity: &Identity) -> Vec<u8> {
    identity.key.public_key().to_vec()
}

pub(crate) fn receiver_key(response: &[u8]) -> Result<Key> {
    let wrong_size = |_| Error::Invalid("legacy pairing: public key is not 32 bytes");
    response.try_into().map_err(wrong_size)
}

pub(crate) struct Verify(X25519KeyPair);

impl Verify {
    pub(crate) fn start(identity: &Identity, random: &mut dyn Random) -> Result<(Verify, Vec<u8>)> {
        let pair = X25519KeyPair::new(random)?;
        let request = [&VERIFY_START[..], &pair.public, &identity.key.public_key()].concat();
        Ok((Verify(pair), request))
    }

    pub(crate) fn answer(
        self,
        response: &[u8],
        identity: &Identity,
        receiver: &Key,
    ) -> Result<(Key, Vec<u8>)> {
        let (theirs, signature) = response
            .split_first_chunk::<32>()
            .filter(|(_, signature)| signature.len() == SIGNATURE)
            .ok_or(Error::Invalid("legacy pairing: invalid response size"))?;
        let ours = self.0.public;
        let secret = self.0.agree(theirs)?;
        let (key, iv) = legacy_verify(&secret);
        let mut stream = AesCtr::new(&key, &iv);
        let mut signature = signature.to_vec();
        stream.apply(&mut signature);
        ed25519_verify(receiver, &[&theirs[..], &ours].concat(), &signature)
            .map_err(|_| Error::Untrusted("receiver signature does not match its pairing"))?;
        let mut proof = identity.key.sign(&[&ours[..], theirs].concat());
        stream.apply(&mut proof);
        Ok((secret, [&VERIFY_FINISH[..], &proof].concat()))
    }
}
