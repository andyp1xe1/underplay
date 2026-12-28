// HomeKit Accessory Protocol: pair-setup 5.6, pair-verify 5.7.

use crate::system::crypto::srp::SrpClient;
use crate::system::crypto::{
    self, ed25519_verify, hkdf_sha512, ChaCha20Poly1305, Ed25519KeyPair, Hash, Key, Nonce,
    X25519KeyPair,
};
use crate::system::random::Random;
use crate::wire::tlv::{tag, Tlv};
use crate::wire::Malformed;

pub(crate) const TRANSIENT_CODE: &str = "3939";
pub(crate) const TRANSIENT_FLAG: u8 = 0x10;
const PAIR_SETUP: u8 = 0;

const AUTHENTICATION: u8 = 2;
const BACK_OFF: u8 = 3;
const MAX_PEERS: u8 = 4;
const MAX_TRIES: u8 = 5;
const UNAVAILABLE: u8 = 6;
const BUSY: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Rejected(u8),
    Untrusted(&'static str),
    Invalid(&'static str),
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match *self {
            Error::Untrusted(reason) | Error::Invalid(reason) => reason,
            Error::Rejected(AUTHENTICATION) => "receiver rejected the code or pairing",
            Error::Rejected(BACK_OFF | MAX_TRIES) => "too many pairing attempts, try again later",
            Error::Rejected(MAX_PEERS) => "receiver cannot store more pairings",
            Error::Rejected(UNAVAILABLE) => "receiver does not accept pairing now",
            Error::Rejected(BUSY) => "receiver is busy with another pairing",
            Error::Rejected(code) => return write!(f, "pairing failed with error {code}"),
        };
        f.write_str(reason)
    }
}

impl From<Malformed> for Error {
    fn from(e: Malformed) -> Error {
        Error::Invalid(e.0)
    }
}

impl From<crypto::Error> for Error {
    fn from(e: crypto::Error) -> Error {
        Error::Invalid(e.0)
    }
}

#[derive(Clone)]
pub(crate) struct Identity {
    pub(crate) id: String,
    pub(crate) key: Ed25519KeyPair,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({})", self.id)
    }
}

impl Identity {
    pub(crate) fn new(random: &mut dyn Random) -> Result<Identity> {
        Ok(Identity {
            id: uuid(random)?.to_uppercase(),
            key: Ed25519KeyPair::new(random)?,
        })
    }
}

pub(crate) fn uuid(random: &mut dyn Random) -> Result<String> {
    let mut b: [u8; 16] = random.bytes()?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let parts = [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ];
    Ok(parts.join("-"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Peer {
    pub(crate) id: Vec<u8>,
    pub(crate) key: Key,
}

pub(crate) const SETUP_ENCRYPT: &str = "Pair-Setup-Encrypt";
pub(crate) const SETUP_SENDER_SIGN: &str = "Pair-Setup-Controller-Sign";
pub(crate) const SETUP_RECEIVER_SIGN: &str = "Pair-Setup-Accessory-Sign";
pub(crate) const VERIFY_ENCRYPT: &str = "Pair-Verify-Encrypt";

pub(crate) fn derive(secret: &[u8], label: &str) -> Key {
    let (salt, info) = (format!("{label}-Salt"), format!("{label}-Info"));
    hkdf_sha512(secret, salt.as_bytes(), info.as_bytes())
}

pub(crate) fn seal(key: &Key, nonce: &[u8; 8], content: &Tlv) -> Vec<u8> {
    let mut out = content.to_bytes();
    ChaCha20Poly1305::new(key).seal(Nonce::label(nonce), &[], &mut out);
    out
}

pub(crate) fn open(key: &Key, nonce: &[u8; 8], sealed: &[u8]) -> Result<Tlv> {
    let mut data = sealed.to_vec();
    let plain = ChaCha20Poly1305::new(key).open(Nonce::label(nonce), &[], &mut data)?;
    Ok(Tlv::from_bytes(plain)?)
}

pub(crate) fn message(state: u8) -> Tlv {
    Tlv::new().with(tag::STATE, [state])
}

fn response(body: &[u8], state: u8) -> Result<Tlv> {
    let tlv = Tlv::from_bytes(body)?;
    if let Some(error) = tlv.get(tag::ERROR) {
        return Err(Error::Rejected(error.first().copied().unwrap_or_default()));
    }
    if tlv.get(tag::STATE) != Some(&[state]) {
        return Err(Error::Invalid("pairing: unexpected state"));
    }
    Ok(tlv)
}

pub(crate) fn required(tlv: &Tlv, tag: u8) -> Result<&[u8]> {
    tlv.get(tag).ok_or(Error::Invalid("pairing: missing item"))
}

fn public_key(tlv: &Tlv) -> Result<Key> {
    let key = required(tlv, tag::PUBLIC_KEY)?;
    let wrong_size = |_| Error::Invalid("pairing: public key is not 32 bytes");
    key.try_into().map_err(wrong_size)
}

fn check_signature(key: &Key, signed: &[u8], tlv: &Tlv) -> Result<()> {
    ed25519_verify(key, signed, required(tlv, tag::SIGNATURE)?)
        .map_err(|_| Error::Untrusted("receiver signature does not match its pairing"))
}

pub(crate) fn setup_request(transient: bool) -> Vec<u8> {
    let m1 = Tlv::new()
        .with(tag::METHOD, [PAIR_SETUP])
        .with(tag::STATE, [1]);
    if transient {
        m1.with(tag::FLAGS, [TRANSIENT_FLAG]).to_bytes()
    } else {
        m1.to_bytes()
    }
}

pub(crate) struct SetupChallenge(Tlv);

impl SetupChallenge {
    pub(crate) fn parse(m2: &[u8]) -> Result<SetupChallenge> {
        Ok(SetupChallenge(response(m2, 2)?))
    }

    pub(crate) fn answer(
        &self,
        code: &str,
        random: &mut dyn Random,
    ) -> Result<(SetupProof, Vec<u8>)> {
        let salt = required(&self.0, tag::SALT)?;
        let srp = SrpClient::new(code, salt, required(&self.0, tag::PUBLIC_KEY)?, random)?;
        let m3 = message(3)
            .with(tag::PUBLIC_KEY, srp.public)
            .with(tag::PROOF, srp.proof);
        Ok((SetupProof(srp), m3.to_bytes()))
    }
}

pub(crate) struct SetupProof(SrpClient);

impl SetupProof {
    pub(crate) fn check(self, m4: &[u8]) -> Result<SetupKey> {
        let m4 = response(m4, 4)?;
        let key = self.0.verify(required(&m4, tag::PROOF)?);
        key.map(SetupKey)
            .ok_or(Error::Untrusted("receiver does not know the code"))
    }
}

pub(crate) struct SetupKey(pub(crate) Hash);

impl SetupKey {
    pub(crate) fn exchange_request(&self, identity: &Identity) -> Vec<u8> {
        message(5)
            .with(tag::ENCRYPTED_DATA, self.identity(identity))
            .to_bytes()
    }

    fn identity(&self, identity: &Identity) -> Vec<u8> {
        let (id, key) = (identity.id.as_bytes(), identity.key.public_key());
        let signed = [&derive(&self.0, SETUP_SENDER_SIGN)[..], id, &key].concat();
        let content = Tlv::new()
            .with(tag::IDENTIFIER, id)
            .with(tag::PUBLIC_KEY, key)
            .with(tag::SIGNATURE, identity.key.sign(&signed));
        seal(&derive(&self.0, SETUP_ENCRYPT), b"PS-Msg05", &content)
    }

    pub(crate) fn receiver(&self, m6: &[u8]) -> Result<Peer> {
        self.open_receiver(required(&response(m6, 6)?, tag::ENCRYPTED_DATA)?)
    }

    fn open_receiver(&self, sealed: &[u8]) -> Result<Peer> {
        let content = open(&derive(&self.0, SETUP_ENCRYPT), b"PS-Msg06", sealed)?;
        let id = required(&content, tag::IDENTIFIER)?.to_vec();
        let key = public_key(&content)?;
        let signed = [&derive(&self.0, SETUP_RECEIVER_SIGN)[..], &id, &key].concat();
        check_signature(&key, &signed, &content)?;
        Ok(Peer { id, key })
    }
}

pub(crate) struct Verify(X25519KeyPair);

impl Verify {
    pub(crate) fn start(random: &mut dyn Random) -> Result<(Verify, Vec<u8>)> {
        let pair = X25519KeyPair::new(random)?;
        let m1 = message(1).with(tag::PUBLIC_KEY, pair.public);
        Ok((Verify(pair), m1.to_bytes()))
    }

    pub(crate) fn answer(
        self,
        m2: &[u8],
        identity: &Identity,
        receiver: &Peer,
    ) -> Result<(Key, Vec<u8>)> {
        let m2 = response(m2, 2)?;
        let theirs = public_key(&m2)?;
        let sealed = required(&m2, tag::ENCRYPTED_DATA)?;
        let ours = self.0.public;
        let secret = self.0.agree(&theirs)?;
        let proof = verify_proof(&secret, [&ours, &theirs], sealed, identity, receiver)?;
        let m3 = message(3).with(tag::ENCRYPTED_DATA, proof);
        Ok((secret, m3.to_bytes()))
    }

    pub(crate) fn finish(m4: &[u8]) -> Result<()> {
        response(m4, 4).map(drop)
    }
}

fn verify_proof(
    secret: &[u8],
    [ours, theirs]: [&Key; 2],
    sealed: &[u8],
    identity: &Identity,
    receiver: &Peer,
) -> Result<Vec<u8>> {
    let key = derive(secret, VERIFY_ENCRYPT);
    let content = open(&key, b"PV-Msg02", sealed)?;
    if required(&content, tag::IDENTIFIER)? != receiver.id {
        return Err(Error::Untrusted("receiver ID does not match its pairing"));
    }
    let signed = [&theirs[..], &receiver.id, ours].concat();
    check_signature(&receiver.key, &signed, &content)?;
    let signed = [&ours[..], identity.id.as_bytes(), theirs].concat();
    let proof = Tlv::new()
        .with(tag::IDENTIFIER, identity.id.as_bytes())
        .with(tag::SIGNATURE, identity.key.sign(&signed));
    Ok(seal(&key, b"PV-Msg03", &proof))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airplay::keys::ChannelKeys;
    use crate::system::random::Seeded;
    use crate::testing::vectors::{self, Block};

    fn identity(b: &Block, who: &str) -> Identity {
        Identity {
            id: String::from_utf8(b.hex(&format!("{who}_id"))).unwrap(),
            key: Ed25519KeyPair::from_seed(&b.hex(&format!("{who}_seed"))).unwrap(),
        }
    }

    fn peer(b: &Block) -> Peer {
        let i = identity(b, "accessory");
        Peer {
            key: i.key.public_key(),
            id: i.id.into(),
        }
    }

    #[test]
    fn setup_vectors() {
        let b = &vectors::load("airplay/pairing.txt")[0];
        let key = SetupKey(b.hex("K").try_into().unwrap());
        let sender = identity(b, "controller");
        assert_eq!(key.identity(&sender), b.hex("m5_encrypted"));
        let sealed = b.hex("m6_encrypted");
        assert_eq!(key.open_receiver(&sealed), Ok(peer(b)));
        let channel = ChannelKeys::control(&key.0);
        assert_eq!(channel.write[..], b.hex("transient_write_key"));
        assert_eq!(channel.read[..], b.hex("transient_read_key"));
        let mut modified = sealed.clone();
        modified[10] ^= 1;
        assert!(key.open_receiver(&modified).is_err());
        assert!(SetupKey([0; 64]).open_receiver(&sealed).is_err());
    }

    #[test]
    fn verify_vectors() {
        let b = &vectors::load("airplay/pairing.txt")[1];
        let (sender, receiver) = (identity(b, "controller"), peer(b));
        let secret = b.hex("shared");
        let key = |name: &str| -> Key { b.hex(name).try_into().unwrap() };
        let (ours, theirs) = (key("controller_ephemeral"), key("accessory_ephemeral"));
        let proof = |receiver: &Peer| {
            let sealed = b.hex("m2_encrypted");
            verify_proof(&secret, [&ours, &theirs], &sealed, &sender, receiver)
        };
        assert_eq!(proof(&receiver), Ok(b.hex("m3_encrypted")));
        let channel = ChannelKeys::control(&secret);
        assert_eq!(channel.write[..], b.hex("control_write_key"));
        assert_eq!(channel.read[..], b.hex("control_read_key"));
        let other_id = Peer {
            id: b"other".to_vec(),
            ..receiver.clone()
        };
        let other_key = Peer {
            key: sender.key.public_key(),
            ..receiver
        };
        for untrusted in [other_id, other_key] {
            assert!(matches!(proof(&untrusted), Err(Error::Untrusted(_))));
        }
    }

    #[test]
    fn requests_and_errors() {
        assert_eq!(setup_request(false), [0, 1, 0, 6, 1, 1]);
        assert_eq!(setup_request(true), [0, 1, 0, 6, 1, 1, 0x13, 1, 0x10]);
        let parse = |m2: &[u8]| SetupChallenge::parse(m2).err();
        assert_eq!(parse(&[6, 1, 2, 7, 1, 6]), Some(Error::Rejected(6)));
        for invalid in [&[6, 1, 4][..], &[6, 5, 1], &[]] {
            assert!(matches!(parse(invalid), Some(Error::Invalid(_))));
        }
    }

    #[test]
    fn uuids_are_version_4() {
        let id = Identity::new(&mut Seeded(0)).unwrap().id;
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert!("89AB".contains(&id[19..20]), "{id}");
    }
}
