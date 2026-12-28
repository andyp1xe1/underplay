use crate::system::crypto;
use crate::tvpipe::error::Error;

impl From<crypto::Error> for Error {
    fn from(e: crypto::Error) -> Error {
        Error::crypto(e.0)
    }
}

pub mod ring {
    use super::crypto::{self, ChaCha20Poly1305 as C20P1305, Nonce};
    use crate::tvpipe::error::Result;

    pub const ED25519_PUBLIC_KEY_LEN: usize = 32;
    pub const CHACHA_KEY_LEN: usize = 32;
    pub const CHACHA_TAG_LEN: usize = C20P1305::TAG;

    pub fn random_array<const N: usize>() -> Result<[u8; N]> {
        Ok(crypto::random()?)
    }

    pub fn hkdf_sha512_array(salt: &[u8], ikm: &[u8], info: &[u8]) -> Result<[u8; 32]> {
        Ok(crypto::hkdf_sha512(ikm, salt, info))
    }

    pub fn ed25519_verify(public_key: &[u8], msg: &[u8], sig: &[u8]) -> Result<()> {
        Ok(crypto::ed25519_verify(public_key, msg, sig)?)
    }

    #[derive(Default)]
    pub struct Sha512(Vec<u8>);

    impl Sha512 {
        pub fn new() -> Sha512 {
            Sha512::default()
        }
        pub fn update(&mut self, data: &[u8]) -> &mut Self {
            self.0.extend_from_slice(data);
            self
        }
        pub fn finish(self) -> [u8; 64] {
            crypto::sha512(&[&self.0])
        }
    }

    pub struct Ed25519KeyPair(crypto::Ed25519KeyPair);

    impl Ed25519KeyPair {
        pub fn generate() -> Result<Ed25519KeyPair> {
            Ok(Ed25519KeyPair(crypto::Ed25519KeyPair::new()?))
        }
        pub fn from_seed(seed: &[u8; 32]) -> Result<Ed25519KeyPair> {
            Ed25519KeyPair::from_seed_slice(seed)
        }
        pub fn from_seed_slice(seed: &[u8]) -> Result<Ed25519KeyPair> {
            Ok(Ed25519KeyPair(crypto::Ed25519KeyPair::from_seed(seed)?))
        }
        pub fn seed(&self) -> &[u8; 32] {
            self.0.seed()
        }
        pub fn public_key(&self) -> [u8; 32] {
            self.0.public_key()
        }
        pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
            self.0.sign(msg)
        }
    }

    impl std::fmt::Debug for Ed25519KeyPair {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Ed25519KeyPair")
        }
    }

    pub struct X25519Ephemeral(crypto::X25519KeyPair);

    impl X25519Ephemeral {
        pub fn generate() -> Result<X25519Ephemeral> {
            Ok(X25519Ephemeral(crypto::X25519KeyPair::new()?))
        }
        pub fn public_key(&self) -> [u8; 32] {
            self.0.public
        }
        pub fn agree(self, peer_public: &[u8]) -> Result<[u8; 32]> {
            Ok(self.0.agree(peer_public)?)
        }
    }
    pub fn nonce_counter(counter: u64) -> [u8; 8] {
        counter.to_le_bytes()
    }

    pub fn nonce_label(label: &[u8]) -> Result<[u8; 8]> {
        label
            .try_into()
            .map_err(|_| crypto::Error("a nonce label has 8 bytes").into())
    }

    pub struct ChaCha20Poly1305(C20P1305);

    impl ChaCha20Poly1305 {
        pub fn new(key: &[u8; 32]) -> ChaCha20Poly1305 {
            ChaCha20Poly1305(C20P1305::new(key))
        }
        pub fn seal_in_place(&self, n: &[u8; 8], aad: &[u8], buf: &mut Vec<u8>) -> Result<()> {
            self.0.seal(Nonce::label(n), aad, buf);
            Ok(())
        }
        pub fn seal(&self, n: &[u8; 8], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
            let mut buf = plaintext.to_vec();
            self.0.seal(Nonce::label(n), aad, &mut buf);
            buf
        }
        pub fn open_in_place<'a>(
            &self,
            n: &[u8; 8],
            aad: &[u8],
            buf: &'a mut [u8],
        ) -> Result<&'a mut [u8]> {
            Ok(self.0.open(Nonce::label(n), aad, buf)?)
        }
        pub fn open(&self, n: &[u8; 8], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
            Ok(self.open_in_place(n, aad, &mut sealed.to_vec())?.to_vec())
        }
    }
}

pub mod aes {
    use crate::tvpipe::error::{Error, Result};

    pub const BLOCK_LEN: usize = 16;

    pub struct Aes(pub [u8; 16]);

    impl Aes {
        pub fn new(key: &[u8]) -> Result<Aes> {
            key.try_into()
                .map(Aes)
                .map_err(|_| Error::crypto("aes: the key must have 16 bytes"))
        }
    }
}

pub mod modes {
    use super::aes::Aes;
    use super::crypto::{self, AesCtr};
    use crate::tvpipe::error::Result;

    pub struct Ctr(AesCtr);

    impl Ctr {
        pub fn with_key(key: &[u8], iv: &[u8; 16]) -> Result<Ctr> {
            Ok(Ctr(AesCtr::new(&Aes::new(key)?.0, iv)))
        }
        pub fn apply(&mut self, data: &mut [u8]) {
            self.0.apply(data);
        }
    }

    pub fn cbc_encrypt(aes: &Aes, iv: &mut [u8; 16], data: &mut [u8]) -> Result<()> {
        crypto::aes_cbc_encrypt(&aes.0, iv, data);
        Ok(())
    }

    #[cfg(test)]
    pub fn cbc_decrypt(aes: &Aes, iv: &mut [u8; 16], data: &mut [u8]) -> Result<()> {
        crypto::aes_cbc_decrypt(&aes.0, iv, data);
        Ok(())
    }
}

pub mod srp {
    #[cfg(test)]
    use super::crypto::srp;
    use super::crypto::srp::SrpClient as Client;
    use crate::tvpipe::error::{Error, Result};

    pub const HASH_LEN: usize = 64;
    pub const HAP_USERNAME: &[u8] = b"Pair-Setup";

    fn text(password: &[u8]) -> Result<&str> {
        std::str::from_utf8(password).map_err(|_| Error::auth("the PIN is not text"))
    }

    pub struct SrpClient(Client);

    impl SrpClient {
        pub fn new(_: &[u8], password: &[u8], salt: &[u8], b: &[u8]) -> Result<SrpClient> {
            Ok(SrpClient(Client::new(text(password)?, salt, b)?))
        }
        pub fn public_key(&self) -> &[u8] {
            &self.0.public
        }
        pub fn proof(&self) -> &[u8; HASH_LEN] {
            &self.0.proof
        }
        pub fn verify(self, server_proof: &[u8]) -> Result<[u8; HASH_LEN]> {
            self.0
                .verify(server_proof)
                .ok_or_else(|| Error::auth("srp: server proof mismatch (wrong PIN?)"))
        }
    }

    #[cfg(test)]
    pub struct SrpServer(srp::SrpServer);

    #[cfg(test)]
    impl SrpServer {
        pub fn new(_: &[u8], password: &[u8]) -> Result<SrpServer> {
            Ok(SrpServer(srp::SrpServer::new(text(password)?)))
        }
        pub fn salt(&self) -> &[u8] {
            &self.0.salt
        }
        pub fn public_key(&self) -> &[u8] {
            &self.0.public
        }
        pub fn verify(&self, a: &[u8], m1: &[u8]) -> Result<([u8; HASH_LEN], [u8; HASH_LEN])> {
            self.0
                .verify(a, m1)?
                .ok_or_else(|| Error::auth("srp: client proof mismatch"))
        }
    }
}
