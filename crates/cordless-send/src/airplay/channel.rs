use super::keys::ChannelKeys;
use crate::system::crypto::{ChaCha20Poly1305, Nonce, Result};

// HAP 5.2.2: u16 little-endian length, ciphertext, tag. The length is the AAD.
const LENGTH: usize = 2;
const MAX_FRAME: usize = 1024;

pub(crate) struct Channel {
    write: ChaCha20Poly1305,
    read: ChaCha20Poly1305,
    sent: u64,
    received: u64,
    partial: Vec<u8>,
}

impl Channel {
    pub(crate) fn new(keys: &ChannelKeys) -> Channel {
        Channel {
            write: ChaCha20Poly1305::new(&keys.write),
            read: ChaCha20Poly1305::new(&keys.read),
            sent: 0,
            received: 0,
            partial: Vec::new(),
        }
    }

    pub(crate) fn encrypt(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + data.len() / 32 + 64);
        for chunk in data.chunks(MAX_FRAME) {
            let len = (chunk.len() as u16).to_le_bytes();
            let mut frame = chunk.to_vec();
            self.write.seal(Nonce::count(self.sent), &len, &mut frame);
            self.sent += 1;
            out.extend(len);
            out.extend(frame);
        }
        out
    }

    pub(crate) fn decrypt(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        self.partial.extend_from_slice(data);
        let mut out = Vec::new();
        let mut used = 0;
        while let Some(&[a, b]) = self.partial[used..].first_chunk::<LENGTH>() {
            let end = LENGTH + u16::from_le_bytes([a, b]) as usize + ChaCha20Poly1305::TAG;
            let Some(frame) = self.partial[used..].get_mut(LENGTH..end) else {
                break;
            };
            let nonce = Nonce::count(self.received);
            out.extend_from_slice(self.read.open(nonce, &[a, b], frame)?);
            self.received += 1;
            used += end;
        }
        self.partial.drain(..used);
        Ok(out)
    }

    pub(crate) fn has_partial_frame(&self) -> bool {
        !self.partial.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::util::{hex, vectors};

    fn pair() -> (Channel, Channel) {
        let keys = ChannelKeys::control(b"shared secret");
        (Channel::new(&keys), Channel::new(&keys.swapped()))
    }

    #[test]
    fn control_channel_vectors() {
        for b in vectors::load("airplay/secure.txt") {
            let name = b.name();
            let keys = ChannelKeys::control(&b.hex("shared"));
            assert_eq!(keys.write[..], b.hex("write_key"), "{name}");
            assert_eq!(keys.read[..], b.hex("read_key"), "{name}");
            let writes: Vec<Vec<u8>> = (0..)
                .map_while(|i| b.get(&format!("pt{i}")).map(str::to_owned))
                .map(|p| hex::decode(&p).unwrap())
                .collect();
            let mut sender = Channel::new(&keys);
            let wire: Vec<u8> = writes.iter().flat_map(|w| sender.encrypt(w)).collect();
            assert_eq!(wire, b.hex("wire"), "{name}");
            let plain = Channel::new(&keys.swapped()).decrypt(&wire).unwrap();
            assert_eq!(plain, writes.concat(), "{name}");
        }
    }

    #[test]
    fn frames_may_arrive_in_pieces() {
        let (mut sender, mut receiver) = pair();
        let data: Vec<u8> = (0..5000u32).map(|i| i as u8).collect();
        let wire = sender.encrypt(&data);
        assert_eq!(wire.len(), 5000 + 5 * 18);
        let plain: Vec<u8> = wire
            .chunks(3)
            .flat_map(|c| receiver.decrypt(c).unwrap())
            .collect();
        assert_eq!(plain, data);
        assert!(!receiver.has_partial_frame());
        receiver.decrypt(&sender.encrypt(b"x")[..5]).unwrap();
        assert!(receiver.has_partial_frame());
    }

    #[test]
    fn rejects_modified_and_reordered_frames() {
        let (mut sender, mut receiver) = pair();
        let (a, b) = (sender.encrypt(b"hello"), sender.encrypt(b"world"));
        assert!(receiver.decrypt(&b).is_err());
        let (_, mut receiver) = pair();
        assert_eq!(receiver.decrypt(&a).unwrap(), b"hello");
        let mut modified = b.clone();
        modified[3] ^= 1;
        assert!(receiver.decrypt(&modified).is_err());
        assert!(pair().0.decrypt(&a).is_err());
    }
}
