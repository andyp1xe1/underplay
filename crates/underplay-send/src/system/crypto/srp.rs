// SRP-6a (RFC 5054) with SHA-512, as used by HAP pair-setup.
//
// Integers are hashed without leading zeros, except N and g in k, and A and B in u,
// which are padded to 384 bytes.
//
// Adapted from tvpipe `crypto/srp.rs` (Apache-2.0).

use crypto_bigint::modular::{FixedMontyForm, FixedMontyParams};
use crypto_bigint::{Odd, U3072, U512};

use super::{constant_time_eq, sha512, Error, Hash, Result};
use crate::system::random::Random;

const USERNAME: &[u8] = b"Pair-Setup";
const LEN: usize = 384;
const G: u8 = 5;
// RFC 5054, appendix A, 3072-bit group.
const N: Odd<U3072> = Odd::<U3072>::from_be_hex(concat!(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74",
    "020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437",
    "4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED",
    "EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05",
    "98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB",
    "9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3B",
    "E39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF695581718",
    "3995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33",
    "A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7",
    "ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864",
    "D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E2",
    "08E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF",
));

// HAP implementations differ in how they hash values with leading zero bytes, so
// keys that produce one are discarded.
const MAX_ATTEMPTS: usize = 64;

type Number = FixedMontyForm<{ U3072::LIMBS }>;

pub(crate) struct SrpClient {
    pub(crate) public: [u8; LEN],
    pub(crate) proof: Hash,
    server_proof: Hash,
    secret: Hash,
}

impl SrpClient {
    pub(crate) fn new(
        password: &str,
        salt: &[u8],
        peer_public: &[u8],
        random: &mut dyn Random,
    ) -> Result<SrpClient> {
        for _ in 0..MAX_ATTEMPTS {
            let (p, full_length) =
                SrpClient::with_private(USERNAME, password, salt, peer_public, &random.bytes()?)?;
            if full_length {
                return Ok(p);
            }
        }
        Err(Error("srp: no suitable private key"))
    }

    fn with_private(
        user: &[u8],
        password: &str,
        salt: &[u8],
        peer_public: &[u8],
        a: &Hash,
    ) -> Result<(SrpClient, bool)> {
        let group = Group::new();
        let b_pub = group.public(peer_public)?;
        let a = u512(a);
        let a_pub = bytes(&group.g.pow(&a));
        let u = u512(&sha512(&[&a_pub, &bytes(&b_pub)]));
        let x = private_exponent(user, password, salt);
        let base = b_pub - group.k * group.g.pow(&x);
        let s = bytes(&(base.pow(&a) * base.pow(&u).pow(&x)));

        let secret = sha512(&[strip_zeros(&s)]);
        let proof = client_proof(user, salt, &a_pub, &bytes(&b_pub), &secret);
        let p = SrpClient {
            server_proof: sha512(&[strip_zeros(&a_pub), &proof, &secret]),
            public: a_pub,
            proof,
            secret,
        };
        Ok((p, a_pub[0] != 0 && s[0] != 0))
    }

    pub(crate) fn verify(self, server_proof: &[u8]) -> Option<Hash> {
        constant_time_eq(server_proof, &self.server_proof).then_some(self.secret)
    }
}

struct Group {
    params: FixedMontyParams<{ U3072::LIMBS }>,
    g: Number,
    k: Number,
}

impl Group {
    fn new() -> Group {
        let params = FixedMontyParams::new_vartime(N);
        let g = U3072::from_u8(G);
        let k = sha512(&[&N.to_be_bytes(), &g.to_be_bytes()]);
        Group {
            g: Number::new(&g, &params),
            k: Number::new(&u512(&k).resize(), &params),
            params,
        }
    }

    fn public(&self, theirs: &[u8]) -> Result<Number> {
        let theirs = strip_zeros(theirs);
        if theirs.is_empty() || theirs.len() > LEN {
            return Err(Error("srp: public key out of range"));
        }
        let mut padded = [0; LEN];
        padded[LEN - theirs.len()..].copy_from_slice(theirs);
        let n = U3072::from_be_slice(&padded);
        if n >= *N {
            return Err(Error("srp: public key out of range"));
        }
        Ok(Number::new(&n, &self.params))
    }
}

fn u512(b: &Hash) -> U512 {
    U512::from_be_slice(b)
}

fn bytes(n: &Number) -> [u8; LEN] {
    let mut out = [0; LEN];
    out.copy_from_slice(n.retrieve().to_be_bytes().as_ref());
    out
}

fn strip_zeros(b: &[u8]) -> &[u8] {
    &b[b.iter().take_while(|&&b| b == 0).count()..]
}

fn private_exponent(user: &[u8], password: &str, salt: &[u8]) -> U512 {
    u512(&sha512(&[
        salt,
        &sha512(&[user, b":", password.as_bytes()]),
    ]))
}

fn client_proof(user: &[u8], salt: &[u8], a: &[u8], b: &[u8], secret: &Hash) -> Hash {
    let (n, g) = (sha512(&[&N.to_be_bytes()]), sha512(&[&[G]]));
    let both: Hash = std::array::from_fn(|i| n[i] ^ g[i]);
    sha512(&[
        &both,
        &sha512(&[user]),
        salt,
        strip_zeros(a),
        strip_zeros(b),
        secret,
    ])
}

#[cfg(any(test, feature = "fake"))]
pub(crate) struct SrpServer {
    password: String,
    pub(crate) salt: Vec<u8>,
    b: U512,
    pub(crate) public: [u8; LEN],
    user: Vec<u8>,
}

#[cfg(any(test, feature = "fake"))]
#[allow(clippy::unwrap_used)]
impl SrpServer {
    pub(crate) fn new(password: &str, random: &mut dyn Random) -> SrpServer {
        SrpServer::with_private(
            USERNAME,
            password,
            &random.bytes::<16>().unwrap(),
            &random.bytes().unwrap(),
        )
    }

    fn with_private(user: &[u8], password: &str, salt: &[u8], b: &Hash) -> SrpServer {
        let group = Group::new();
        let v = group.g.pow(&private_exponent(user, password, salt));
        SrpServer {
            password: password.into(),
            salt: salt.into(),
            b: u512(b),
            public: bytes(&(group.k * v + group.g.pow(&u512(b)))),
            user: user.into(),
        }
    }

    pub(crate) fn verify(
        &self,
        peer_public: &[u8],
        server_proof: &[u8],
    ) -> Result<Option<(Hash, Hash)>> {
        let group = Group::new();
        let a = group.public(peer_public)?;
        let u = u512(&sha512(&[&bytes(&a), &self.public]));
        let v = group
            .g
            .pow(&private_exponent(&self.user, &self.password, &self.salt));
        let secret = sha512(&[strip_zeros(&bytes(&(a * v.pow(&u)).pow(&self.b)))]);
        let expected = client_proof(&self.user, &self.salt, &bytes(&a), &self.public, &secret);
        Ok(constant_time_eq(server_proof, &expected).then(|| {
            (
                sha512(&[strip_zeros(&bytes(&a)), &expected, &secret]),
                secret,
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::random::Seeded;
    use crate::testing::vectors;

    #[test]
    fn vectors() {
        let exchanges = vectors::load("crypto/srp.txt");
        assert!(exchanges.len() >= 7);
        for e in exchanges {
            let (user, password, salt) =
                (e.str("user").as_bytes(), e.str("password"), e.hex("salt"));
            let private = |name| -> Hash {
                let n = e.hex(name);
                let mut out = [0; 64];
                out[64 - n.len()..].copy_from_slice(&n);
                out
            };
            let (ours, _) =
                SrpClient::with_private(user, password, &salt, &e.hex("B"), &private("a")).unwrap();
            assert_eq!(ours.public.to_vec(), e.hex("A"), "{}", e.name());
            assert_eq!(ours.proof.to_vec(), e.hex("M1"), "{}", e.name());
            assert_eq!(
                ours.verify(&e.hex("M2")).unwrap().to_vec(),
                e.hex("K"),
                "{}",
                e.name()
            );

            let theirs = SrpServer::with_private(user, password, &salt, &private("b"));
            assert_eq!(theirs.public.to_vec(), e.hex("B"), "{}", e.name());
            let (proof, secret) = theirs.verify(&e.hex("A"), &e.hex("M1")).unwrap().unwrap();
            assert_eq!((proof.to_vec(), secret.to_vec()), (e.hex("M2"), e.hex("K")));
        }
    }

    #[test]
    fn round_trip_and_wrong_password() {
        let server = SrpServer::new("1234", &mut Seeded(0));
        let right = SrpClient::new("1234", &server.salt, &server.public, &mut Seeded(9)).unwrap();
        assert_ne!(right.public[0], 0);
        let (proof, secret) = server.verify(&right.public, &right.proof).unwrap().unwrap();
        assert_eq!(right.verify(&proof), Some(secret));

        let wrong = SrpClient::new("4321", &server.salt, &server.public, &mut Seeded(9)).unwrap();
        assert!(server
            .verify(&wrong.public, &wrong.proof)
            .unwrap()
            .is_none());
        assert_eq!(wrong.verify(&proof), None);
        assert!(server.verify(&[0; LEN], &[0; 64]).is_err());
    }

    #[test]
    fn invalid_public_keys() {
        for bad in [
            &[0; LEN][..],
            &N.to_be_bytes(),
            &[0xff; LEN],
            &[1; 600],
            &[],
        ] {
            assert!(SrpClient::new("1234", &[1; 16], bad, &mut Seeded(9)).is_err());
        }
    }
}
