use crate::system::crypto::{hkdf_sha512, sha512, Key};

pub(crate) type AesKey = [u8; 16];

fn aes_key(parts: &[&[u8]]) -> AesKey {
    let mut out = [0; 16];
    out.copy_from_slice(&sha512(parts)[..16]);
    out
}

pub(crate) fn stream_key(fairplay_key: &AesKey, pair_secret: &[u8]) -> AesKey {
    if pair_secret.is_empty() {
        return *fairplay_key;
    }
    aes_key(&[fairplay_key, pair_secret])
}

pub(crate) fn legacy_video(stream_key: &AesKey, stream_id: u64) -> (AesKey, AesKey) {
    let id = stream_id.to_string();
    (
        aes_key(&[b"AirPlayStreamKey", id.as_bytes(), stream_key]),
        aes_key(&[b"AirPlayStreamIV", id.as_bytes(), stream_key]),
    )
}

pub(crate) fn legacy_verify(pair_secret: &[u8]) -> (AesKey, AesKey) {
    (
        aes_key(&[b"Pair-Verify-AES-Key", pair_secret]),
        aes_key(&[b"Pair-Verify-AES-IV", pair_secret]),
    )
}

fn data_stream_salt(id: u64) -> String {
    format!("DataStream-Salt{id}")
}

pub(crate) fn video(pair_secret: &[u8], stream_id: u64) -> Key {
    hkdf_sha512(
        pair_secret,
        data_stream_salt(stream_id).as_bytes(),
        b"DataStream-Output-Encryption-Key",
    )
}

// These labels are named from the receiver's side.
const EVENTS_WRITE: &[u8] = b"Events-Read-Encryption-Key";
const EVENTS_READ: &[u8] = b"Events-Write-Encryption-Key";

#[derive(Clone)]
pub(crate) struct ChannelKeys {
    pub(crate) write: Key,
    pub(crate) read: Key,
}

impl ChannelKeys {
    pub(crate) fn control(pair_secret: &[u8]) -> ChannelKeys {
        let key = |info: &[u8]| hkdf_sha512(pair_secret, b"Control-Salt", info);
        ChannelKeys {
            write: key(b"Control-Write-Encryption-Key"),
            read: key(b"Control-Read-Encryption-Key"),
        }
    }

    pub(crate) fn events(pair_secret: &[u8]) -> ChannelKeys {
        let key = |info: &[u8]| hkdf_sha512(pair_secret, b"Events-Salt", info);
        ChannelKeys {
            write: key(EVENTS_WRITE),
            read: key(EVENTS_READ),
        }
    }

    pub(crate) fn media_data(pair_secret: &[u8], seed: u64) -> ChannelKeys {
        let salt = data_stream_salt(seed);
        let key = |info: &[u8]| hkdf_sha512(pair_secret, salt.as_bytes(), info);
        ChannelKeys {
            write: key(b"DataStream-Output-Encryption-Key"),
            read: key(b"DataStream-Input-Encryption-Key"),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub(crate) fn swapped(&self) -> ChannelKeys {
        ChannelKeys {
            write: self.read,
            read: self.write,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    fn aes(v: Vec<u8>) -> AesKey {
        v.try_into().unwrap()
    }

    #[test]
    fn stream_key_vectors() {
        for b in vectors::load("airplay-mirror/stream_keys.txt") {
            let k = stream_key(&aes(b.hex("key")), &b.hex("secret"));
            assert_eq!(k[..], b.hex("master"), "{}", b.name());
            let (key, iv) = legacy_video(&k, b.parse("stream_connection_id"));
            assert_eq!(key[..], b.hex("stream_key"), "{}", b.name());
            assert_eq!(iv[..], b.hex("stream_iv"), "{}", b.name());
        }
        assert_eq!(stream_key(&[7; 16], &[]), [7; 16]);
    }

    #[test]
    fn key_vectors() {
        let blocks = vectors::load("airplay-mirror/keys.txt");
        assert_eq!(blocks.len(), 7);
        for b in blocks {
            let name = b.name();
            let secret = || b.hex("pair_verify_secret");
            if name.starts_with("stream master key") {
                let k = stream_key(&aes(b.hex("fairplay_key")), &secret());
                assert_eq!(k[..], b.hex("master_key"), "{name}");
            } else if name.starts_with("video AES-CTR") {
                let (key, iv) = legacy_video(&aes(b.hex("shk")), b.parse("stream_connection_id"));
                assert_eq!(key[..], b.hex("key"), "{name}");
                assert_eq!(iv[..], b.hex("iv"), "{name}");
            } else if name.starts_with("video ChaCha20") {
                let k = video(&secret(), b.parse("stream_connection_id"));
                assert_eq!(k[..], b.hex("key"), "{name}");
            } else {
                let keys = if name == "event channel keys" {
                    ChannelKeys::events(&secret())
                } else {
                    ChannelKeys::media_data(&secret(), b.parse("seed_decimal"))
                };
                assert_eq!(keys.read[..], b.hex("sender_read_key"), "{name}");
                assert_eq!(keys.write[..], b.hex("sender_write_key"), "{name}");
            }
        }
    }

    #[test]
    fn legacy_verify_vector() {
        let b = vectors::load("airplay-mirror/channels.txt")
            .into_iter()
            .find(|b| b.name().starts_with("legacy raw pair-verify"))
            .unwrap();
        let (key, iv) = legacy_verify(&b.hex("pair_verify_secret"));
        assert_eq!(key[..], b.hex("key"));
        assert_eq!(iv[..], b.hex("iv"));
    }
}
