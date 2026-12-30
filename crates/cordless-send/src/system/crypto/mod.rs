pub(crate) mod srp;

use std::sync::Arc;

use aes::cipher::{KeyIvInit, StreamCipher};
use ring::signature::KeyPair;
use ring::{aead, digest, hkdf, hmac, signature};
use x25519_dalek::{x25519, X25519_BASEPOINT_BYTES};

use super::random::Random;

pub(crate) type Key = [u8; 32];
pub(crate) type Hash = [u8; 64];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Error(pub &'static str);

pub(crate) type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

pub(crate) fn sha512(parts: &[&[u8]]) -> Hash {
    let mut h = digest::Context::new(&digest::SHA512);
    parts.iter().for_each(|p| h.update(p));
    let mut out = [0; 64];
    out.copy_from_slice(h.finish().as_ref());
    out
}

pub(crate) fn hkdf_sha512(ikm: &[u8], salt: &[u8], info: &[u8]) -> Key {
    let mut out = [0; 32];
    hkdf::Salt::new(hkdf::HKDF_SHA512, salt)
        .extract(ikm)
        .expand(&[info], hkdf::HKDF_SHA256)
        .and_then(|k| k.fill(&mut out))
        .expect("32 bytes is within the HKDF limit");
    out
}

pub(crate) fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
    let mut out = [0; 20];
    out.copy_from_slice(hmac::sign(&key, message).as_ref());
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let differences = a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y));
    a.len() == b.len() && std::hint::black_box(differences) == 0
}

pub(crate) struct ChaCha20Poly1305(aead::LessSafeKey);

impl ChaCha20Poly1305 {
    pub(crate) const TAG: usize = 16;

    pub(crate) fn new(key: &Key) -> ChaCha20Poly1305 {
        let key = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key).expect("key is 32 bytes");
        ChaCha20Poly1305(aead::LessSafeKey::new(key))
    }

    pub(crate) fn seal(&self, nonce: Nonce, aad: &[u8], data: &mut Vec<u8>) {
        self.0
            .seal_in_place_append_tag(nonce.0, aead::Aad::from(aad), data)
            .expect("data is below the ChaCha20 length limit");
    }

    pub(crate) fn open<'a>(
        &self,
        nonce: Nonce,
        aad: &[u8],
        ciphertext: &'a mut [u8],
    ) -> Result<&'a mut [u8]> {
        self.0
            .open_in_place(nonce.0, aead::Aad::from(aad), ciphertext)
            .map_err(|_| Error("chacha20-poly1305: authentication failed"))
    }
}

// HAP nonces: 4 zero bytes, then a little-endian counter or an 8-byte label.
const NONCE_PREFIX: usize = 4;

pub(crate) struct Nonce(aead::Nonce);

impl Nonce {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn count(n: u64) -> Nonce {
        Nonce::label(&n.to_le_bytes())
    }

    pub(crate) fn label(name: &[u8; 8]) -> Nonce {
        let mut n = [0; aead::NONCE_LEN];
        n[NONCE_PREFIX..].copy_from_slice(name);
        Nonce(aead::Nonce::assume_unique_for_key(n))
    }
}

#[derive(Clone)]
pub(crate) struct Ed25519KeyPair {
    seed: Key,
    pair: Arc<signature::Ed25519KeyPair>,
}

impl Ed25519KeyPair {
    pub(crate) fn new(random: &mut dyn Random) -> Result<Ed25519KeyPair> {
        Ed25519KeyPair::from_seed(&random.bytes::<32>()?)
    }

    pub(crate) fn from_seed(seed: &[u8]) -> Result<Ed25519KeyPair> {
        let bad = Error("ed25519: seed must be 32 bytes");
        Ok(Ed25519KeyPair {
            seed: seed.try_into().map_err(|_| bad)?,
            pair: Arc::new(signature::Ed25519KeyPair::from_seed_unchecked(seed).map_err(|_| bad)?),
        })
    }

    pub(crate) fn seed(&self) -> &Key {
        &self.seed
    }

    pub(crate) fn public_key(&self) -> Key {
        let mut out = [0; 32];
        out.copy_from_slice(self.pair.public_key().as_ref());
        out
    }

    pub(crate) fn sign(&self, data: &[u8]) -> [u8; 64] {
        let mut out = [0; 64];
        out.copy_from_slice(self.pair.sign(data).as_ref());
        out
    }
}

pub(crate) fn ed25519_verify(public_key: &[u8], data: &[u8], signature: &[u8]) -> Result<()> {
    signature::UnparsedPublicKey::new(&signature::ED25519, public_key)
        .verify(data, signature)
        .map_err(|_| Error("ed25519: invalid signature"))
}

pub(crate) struct X25519KeyPair {
    private: Key,
    pub(crate) public: Key,
}

impl X25519KeyPair {
    pub(crate) fn new(random: &mut dyn Random) -> Result<X25519KeyPair> {
        let private = random.bytes()?;
        Ok(X25519KeyPair {
            private,
            public: x25519(private, X25519_BASEPOINT_BYTES),
        })
    }

    pub(crate) fn agree(self, peer_public: &Key) -> Result<Key> {
        let secret = x25519(self.private, *peer_public);
        if constant_time_eq(&secret, &[0; 32]) {
            return Err(Error("x25519: invalid peer key"));
        }
        Ok(secret)
    }
}

pub(crate) struct AesCtr(ctr::Ctr128BE<aes::Aes128>);

impl AesCtr {
    pub(crate) fn new(key: &[u8; 16], start: &[u8; 16]) -> AesCtr {
        AesCtr(KeyIvInit::new(key.into(), start.into()))
    }

    pub(crate) fn apply(&mut self, data: &mut [u8]) {
        self.0.apply_keystream(data);
    }
}

pub(crate) fn aes_cbc_encrypt(key: &[u8; 16], start: &[u8; 16], data: &mut [u8]) {
    use aes::cipher::BlockModeEncrypt;
    let (blocks, _) = aes::cipher::Array::slice_as_chunks_mut(data);
    cbc::Encryptor::<aes::Aes128>::new(key.into(), start.into()).encrypt_blocks(blocks);
}

#[cfg(test)]
pub(crate) fn aes_cbc_decrypt(key: &[u8; 16], start: &[u8; 16], data: &mut [u8]) {
    use aes::cipher::BlockModeDecrypt;
    let (blocks, _) = aes::cipher::Array::slice_as_chunks_mut(data);
    cbc::Decryptor::<aes::Aes128>::new(key.into(), start.into()).decrypt_blocks(blocks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::random::Seeded;
    use crate::testing::vectors;

    #[test]
    fn sha512_vectors() {
        for b in vectors::load("crypto/sha.txt") {
            if b.str("alg") == "sha512" {
                let m = b.hex("msg");
                let (x, y) = m.split_at(m.len() / 3);
                assert_eq!(sha512(&[x, y]).to_vec(), b.hex("md"), "{}", b.name());
            }
        }
    }

    #[test]
    fn hkdf_sha512_vectors() {
        let mut tried = 0;
        for b in vectors::load("crypto/hkdf.txt") {
            if b.str("alg") == "sha512" && b.parse::<usize>("len") >= 32 {
                let key = hkdf_sha512(&b.hex("ikm"), &b.hex("salt"), &b.hex("info"));
                assert_eq!(key[..], b.hex("okm")[..32], "{}", b.name());
                tried += 1;
            }
        }
        assert!(tried > 0);
    }

    #[test]
    fn chacha20_poly1305_authenticates() {
        let (key, data) = ([7; 32], b"hello".to_vec());
        let s = ChaCha20Poly1305::new(&key);
        let mut ciphertext = data.clone();
        s.seal(Nonce::count(3), b"aad", &mut ciphertext);
        assert_eq!(ciphertext.len(), data.len() + ChaCha20Poly1305::TAG);
        let open = |n, aad: &[u8], mut ciphertext: Vec<u8>| {
            s.open(n, aad, &mut ciphertext).map(|m| m.to_vec())
        };
        assert_eq!(
            open(Nonce::count(3), b"aad", ciphertext.clone()).unwrap(),
            data
        );
        assert!(open(Nonce::count(4), b"aad", ciphertext.clone()).is_err());
        assert!(open(Nonce::count(3), b"other", ciphertext.clone()).is_err());
        assert!(open(Nonce::count(3), b"aad", ciphertext[..15].to_vec()).is_err());
        ciphertext[2] ^= 1;
        assert!(open(Nonce::count(3), b"aad", ciphertext).is_err());
    }

    #[test]
    fn chacha20_poly1305_vectors() {
        let mut tried = 0;
        for b in vectors::load("crypto/chacha20poly1305.txt") {
            let nonce = aead::Nonce::assume_unique_for_key(b.hex("nonce").try_into().unwrap());
            let mut data = b.hex("pt");
            ChaCha20Poly1305::new(&b.hex("key").try_into().unwrap()).seal(
                Nonce(nonce),
                &b.hex("aad"),
                &mut data,
            );
            assert_eq!(data, [b.hex("ct"), b.hex("tag")].concat(), "{}", b.name());
            tried += 1;
        }
        assert!(tried > 0);
        assert_eq!(
            Nonce::count(1).0.as_ref(),
            &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(Nonce::label(b"PS-Msg05").0.as_ref(), b"\0\0\0\0PS-Msg05");
    }

    #[test]
    fn ed25519_vectors() {
        for b in vectors::load("crypto/ed25519.txt") {
            let i = Ed25519KeyPair::from_seed(&b.hex("seed")).unwrap();
            let (data, signature) = (b.hex("msg"), b.hex("sig"));
            assert_eq!(i.public_key().to_vec(), b.hex("pk"), "{}", b.name());
            assert_eq!(i.sign(&data).to_vec(), signature, "{}", b.name());
            ed25519_verify(&i.public_key(), &data, &signature).unwrap();
            assert!(ed25519_verify(&i.public_key(), b"other", &signature).is_err());
            assert!(ed25519_verify(&i.public_key()[..31], &data, &signature).is_err());
            assert!(ed25519_verify(&i.public_key(), &data, &signature[..63]).is_err());
        }
        let i = Ed25519KeyPair::new(&mut Seeded(0)).unwrap();
        assert_eq!(
            Ed25519KeyPair::from_seed(i.seed()).unwrap().public_key(),
            i.public_key()
        );
        assert!(Ed25519KeyPair::from_seed(&[0; 31]).is_err());
    }

    #[test]
    fn x25519_vectors() {
        struct Fixed(Vec<u8>);
        impl Random for Fixed {
            fn fill(&mut self, out: &mut [u8]) -> Result<()> {
                out.copy_from_slice(&self.0);
                Ok(())
            }
        }
        for b in vectors::load("crypto/x25519.txt") {
            let pair = |who: &str| {
                let p = X25519KeyPair::new(&mut Fixed(b.hex(&format!("{who}_private")))).unwrap();
                assert_eq!(p.public[..], b.hex(&format!("{who}_public")));
                p
            };
            let (alice, bob) = (pair("alice"), pair("bob"));
            let (to_alice, to_bob) = (bob.public, alice.public);
            assert_eq!(alice.agree(&to_alice).unwrap()[..], b.hex("shared"));
            assert_eq!(bob.agree(&to_bob).unwrap()[..], b.hex("shared"));
            assert!(pair("alice").agree(&[0; 32]).is_err());
        }
    }

    #[test]
    fn aes_vectors() {
        let mut tried = 0;
        for b in vectors::load("crypto/modes_sp800_38a.txt") {
            let Ok(key) = <[u8; 16]>::try_from(b.hex("key")) else {
                continue;
            };
            let start = b.hex("iv").try_into().unwrap();
            let (plain, secret) = (b.hex("pt"), b.hex("ct"));
            let mut data = plain.clone();
            if b.str("mode") == "ctr" {
                let mut s = AesCtr::new(&key, &start);
                let (x, y) = data.split_at_mut(21);
                s.apply(x);
                s.apply(y);
                assert_eq!(data, secret, "{}", b.name());
            } else {
                data.extend([1, 2, 3]);
                aes_cbc_encrypt(&key, &start, &mut data);
                assert_eq!(data, [&secret[..], &[1, 2, 3]].concat(), "{}", b.name());
                aes_cbc_decrypt(&key, &start, &mut data);
                assert_eq!(data[..plain.len()], plain);
            }
            tried += 1;
        }
        assert!(tried >= 2);
    }

    #[test]
    fn constant_time_comparison() {
        assert!(
            constant_time_eq(b"abc", b"abc")
                && !constant_time_eq(b"abc", b"abd")
                && !constant_time_eq(b"abc", b"ab")
        );
    }
}
